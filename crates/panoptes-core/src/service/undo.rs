//! Single-turn undo as the app uses it: what removing one turn would do to
//! every worktree of its lane, the write that does it, and the restore that
//! takes the undo back.
//!
//! A turn's checkpoint is a pair of trees per worktree, and removing it is the
//! undo engine's three-way merge, so later turns, other sessions and the
//! user's own edits survive. Every worktree is planned before any is written;
//! the store lock is never held across Git; and the event log keeps counts,
//! never paths or contents.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use panoptes_harness::SessionStatus;
use serde::Serialize;
use serde_json::json;
use tokio::task::spawn_blocking;

use super::error::{err, only_in_a_lane};
use super::key::panoptes_id;
use super::status::now_ms;
use super::turns::{TurnCounts, turn_range};
use super::{ErrorKind, Service, ServiceError, ServiceResult};
use crate::changes::TreeRange;
use crate::features::Feature;
use crate::git::trees::changed_paths;
use crate::lanes::turn::write_tree_snapshot;
use crate::store::turns::Turn;
use crate::store::undos::{NewUndo, TurnUndo, UndoKind, UndoState};
use crate::store::{Lane, LaneState, Project};
use crate::undo::{Applied, RevertPlan, apply_plan, plan_revert};

/// What removing one turn would do in one worktree. Counts and paths stay
/// `None`/empty with a reason when the snapshots cannot prove them: missing
/// evidence is shown as missing, never as a turn that changed nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoWorktreePreview {
    pub project_id: i64,
    pub project_name: String,
    /// Files the turn changed here, and the lines it added and removed.
    pub files: Option<u64>,
    pub added: Option<u64>,
    pub removed: Option<u64>,
    /// Later turns of this worktree whose changes touch the turn's own paths.
    pub later_turns: Vec<u32>,
    /// An edit the user made after the turn, still in what the undo leaves.
    pub human_edits_kept: bool,
    /// The paths the merge cannot agree on. Nothing is written when any is
    /// named, and no other worktree is written either.
    pub conflicts: Vec<String>,
    /// Why this worktree cannot be undone, when it cannot.
    pub unavailable: Option<String>,
}

/// What removing one turn would do, worktree by worktree.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoPreview {
    pub lane_id: i64,
    pub turn: u32,
    pub worktrees: Vec<UndoWorktreePreview>,
}

impl UndoPreview {
    /// Every worktree can be undone cleanly, so the offer can be made.
    pub fn available(&self) -> bool {
        self.worktrees
            .iter()
            .all(|worktree| worktree.unavailable.is_none() && worktree.conflicts.is_empty())
    }
}

/// What one worktree's undo wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoWorktreeChange {
    pub project_id: i64,
    pub project_name: String,
    pub files: u64,
    /// The paths it wrote, for what the window says afterwards. They stay in
    /// the answer the app gets: the event log keeps counts and never paths.
    pub paths: Vec<String>,
}

/// What removing a turn did, and the record a restore starts from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UndoOutcome {
    pub lane_id: i64,
    pub turn: u32,
    /// The undo record of the turn's first worktree. A restore takes the whole
    /// group it belongs to, so one id covers a lane of several repositories.
    pub undo_id: i64,
    pub worktrees: Vec<UndoWorktreeChange>,
}

/// One worktree of a turn, with where it lives and which trees the turn
/// changed there. Gathered from the store so no store lock is held while Git
/// runs.
struct WorktreeSubject {
    project_id: i64,
    project_name: String,
    repo: PathBuf,
    path: PathBuf,
    /// The turn's snapshot range, or why it cannot be compared.
    range: Result<TreeRange, String>,
    /// Later turns of this worktree whose snapshots can be compared with the
    /// turn's paths.
    later: Vec<(u32, TreeRange)>,
}

/// The turn an undo names, read ahead of the Git work.
struct UndoSubject {
    lane: Lane,
    turn: Turn,
    projects: HashMap<i64, Project>,
    worktrees: Vec<WorktreeSubject>,
}

/// One worktree of an undo, ready to plan outside the async runtime.
struct PlanJob {
    turn: u32,
    project_id: i64,
    project_name: String,
    repo: PathBuf,
    path: PathBuf,
    /// The `(before, after)` pairs one plan merges, newest turn last.
    turns: Vec<(String, String)>,
}

/// A planned worktree: the plan, plus what the write needs to record.
struct Planned {
    turn: u32,
    project_id: i64,
    project_name: String,
    repo: PathBuf,
    path: PathBuf,
    turns: Vec<(String, String)>,
    plan: RevertPlan,
}

/// What one worktree's undo wrote.
struct Written {
    project_id: i64,
    project_name: String,
    repo: PathBuf,
    /// The tree the worktree held before the undo: what a restore merges back.
    pre_tree: String,
    /// The tree the undo left on disk.
    result_tree: String,
    paths: Vec<String>,
}

/// An undo that wrote some worktrees and then could not go on. The writes
/// cannot be taken back by themselves, so they are recorded for a restore.
struct PartialWrite {
    written: Vec<Written>,
    error: anyhow::Error,
}

impl Service {
    /// What removing `turn` would do to the lane `session_key` belongs to.
    ///
    /// Nothing is written. A turn that has not settled is refused; a worktree
    /// whose snapshots are missing, or that the merge cannot agree on, is
    /// named in its own entry instead.
    pub async fn preview_undo(&self, session_key: &str, turn: u32) -> ServiceResult<UndoPreview> {
        self.require_turn_undo().await?;
        let subject = self.undo_subject(session_key, turn).await?;
        self.refuse_live_run(subject.lane.id).await?;
        let worktrees = self.preview_worktrees(&subject).await?;
        Ok(UndoPreview {
            lane_id: subject.lane.id,
            turn,
            worktrees,
        })
    }

    /// Removes `turn`'s changes from every worktree of its lane, keeping later
    /// turns, other sessions' changes and the user's own edits, and records
    /// what it removed so the undo itself can be restored.
    ///
    /// Every worktree is planned first: a conflict or a missing snapshot in
    /// any of them refuses the whole undo with nothing written.
    pub async fn undo_turn(&self, session_key: &str, turn: u32) -> ServiceResult<UndoOutcome> {
        self.require_turn_undo().await?;
        let subject = self.undo_subject(session_key, turn).await?;
        self.refuse_live_run(subject.lane.id).await?;
        // An archive, restore or delete of this lane would move its worktrees
        // out from under the undo; one holds the lane for the whole write.
        let _lane = self.registry.lane_lifecycle(subject.lane.id).await;
        let lane = subject.lane.clone();
        let lane_id = lane.id;
        let jobs = subject.plan_jobs().map_err(refused)?;
        let planned = plan_all(jobs, PlanKind::Undo).await?;
        let conflicted: Vec<String> = planned
            .iter()
            .flat_map(|planned| planned.plan.conflicts.iter().cloned())
            .collect();
        if !conflicted.is_empty() {
            self.log.record(
                "undoConflicted",
                json!({"lane": lane_id, "turn": turn, "files": conflicted.len()}),
            );
            return Err(ServiceError::new(
                ErrorKind::Rejected,
                format!(
                    "Turn {turn} cannot be undone cleanly: later work changed {}",
                    conflicted.join(", ")
                ),
            ));
        }
        let written = match write_all(planned).await {
            Ok(written) => written,
            Err(partial) => {
                // What was already written is real, so its restore point is
                // kept even though the undo is reported as unfinished.
                let kept = if partial.written.is_empty() {
                    String::new()
                } else {
                    match self.record_undo(&lane, turn, &partial.written).await {
                        Ok(rows) => {
                            format!(" The {} worktrees it wrote can be restored.", rows.len())
                        }
                        Err(error) => format!(" Its restore point could not be kept: {error}"),
                    }
                };
                return Err(ServiceError::new(
                    ErrorKind::Other,
                    format!("The undo stopped: {:#}.{kept}", partial.error),
                ));
            }
        };
        let rows = self.record_undo(&lane, turn, &written).await?;
        let files = written
            .iter()
            .map(|worktree| worktree.paths.len())
            .sum::<usize>();
        self.log.record(
            "turnUndone",
            json!({
                "lane": lane_id,
                "turn": turn,
                "worktrees": written.len(),
                "files": files,
            }),
        );
        Ok(UndoOutcome {
            lane_id,
            turn,
            undo_id: rows
                .first()
                .context("An undo records at least one worktree")
                .map_err(err)?
                .id,
            worktrees: written
                .into_iter()
                .map(|worktree| UndoWorktreeChange {
                    project_id: worktree.project_id,
                    project_name: worktree.project_name,
                    files: worktree.paths.len() as u64,
                    paths: worktree.paths,
                })
                .collect(),
        })
    }

    /// Puts back what the undo `id` removed, as part of the group it was
    /// recorded with, keeping everything written after the undo. A record can
    /// be restored once: the tree it was merged into has moved on afterwards.
    pub async fn restore_undo(&self, id: i64) -> ServiceResult<()> {
        self.require_turn_undo().await?;
        let (row, rows, lane, projects) = self
            .store
            .call(move |store| {
                let row = store.undo(id)?;
                let lane = store.lane(row.lane_id)?;
                let group = row.group_id.clone();
                let rows: Vec<TurnUndo> = store
                    .lane_undos(row.lane_id)?
                    .into_iter()
                    .filter(|other| other.group_id == group)
                    .collect();
                let mut projects = HashMap::new();
                for other in &rows {
                    projects
                        .entry(other.project_id)
                        .or_insert(store.project(other.project_id)?);
                }
                Ok((row, rows, lane, projects))
            })
            .await
            .map_err(err)?;
        if lane.state != LaneState::Active {
            return Err(ServiceError::new(
                ErrorKind::Rejected,
                "That lane is archived; restore it before restoring its undo",
            ));
        }
        if let Some(restored) = rows.iter().find(|other| other.state == UndoState::Restored) {
            return Err(ServiceError::new(
                ErrorKind::Rejected,
                format!(
                    "The undo of turn {} has already been restored",
                    restored.turn
                ),
            ));
        }
        self.refuse_live_run(lane.id).await?;
        let _lane = self.registry.lane_lifecycle(lane.id).await;
        let mut jobs = Vec::with_capacity(rows.len());
        for other in &rows {
            let project = projects
                .get(&other.project_id)
                .with_context(|| {
                    format!(
                        "The undo of turn {} names project {} which is gone",
                        other.turn, other.project_id
                    )
                })
                .map_err(err)?;
            let lane_worktree = lane
                .worktrees
                .iter()
                .find(|worktree| worktree.project_id == other.project_id)
                .with_context(|| {
                    format!(
                        "Lane {} has no worktree for project {}",
                        lane.id, other.project_id
                    )
                })
                .map_err(err)?;
            jobs.push(PlanJob {
                turn: other.turn,
                project_id: other.project_id,
                project_name: project.settings.name.clone(),
                repo: PathBuf::from(&project.repo),
                path: PathBuf::from(&lane_worktree.path),
                // Restoring merges the pre-undo tree back over the tree the
                // undo left, so it is the same merge the engine plans for a
                // turn whose `(before, after)` pair is exactly that pair.
                turns: vec![(other.pre_tree.clone(), other.result_tree.clone())],
            });
        }
        let planned = plan_all(jobs, PlanKind::Restore).await?;
        let conflicted: Vec<String> = planned
            .iter()
            .flat_map(|planned| planned.plan.conflicts.iter().cloned())
            .collect();
        if !conflicted.is_empty() {
            return Err(ServiceError::new(
                ErrorKind::Rejected,
                format!(
                    "The undo of turn {} cannot be restored cleanly: later work changed {}",
                    row.turn,
                    conflicted.join(", ")
                ),
            ));
        }
        write_all(planned).await.map_err(|partial| {
            ServiceError::new(
                ErrorKind::Other,
                format!("The restore stopped: {:#}", partial.error),
            )
        })?;
        let ids: Vec<i64> = rows.iter().map(|other| other.id).collect();
        self.store
            .call(move |store| {
                for id in ids {
                    store.mark_undo_restored(id)?;
                }
                Ok(())
            })
            .await
            .map_err(err)?;
        self.log
            .record("undoRestored", json!({"lane": lane.id, "id": id}));
        Ok(())
    }

    /// Refuses unless single-turn undo is switched on, before anything is read
    /// or written: a flag that is off changes nothing.
    async fn require_turn_undo(&self) -> ServiceResult<()> {
        if self.flag_enabled(Feature::TurnUndo).await? {
            return Ok(());
        }
        Err(ServiceError::new(
            ErrorKind::Rejected,
            "Single-turn undo is turned off",
        ))
    }

    /// Refuses while the lane's run is going: an undo would race the agent's
    /// own writes, so the offer is made between runs only. The status is the
    /// one the service already works out; nothing here waits for, or blocks,
    /// the agent.
    async fn refuse_live_run(&self, lane_id: i64) -> ServiceResult<()> {
        let message = match self.registry.lane_status(lane_id).await {
            Some(SessionStatus::Running) => "This lane's session is running",
            Some(SessionStatus::Waiting) => "This lane's session is waiting for you",
            _ => return Ok(()),
        };
        Err(ServiceError::new(
            ErrorKind::Rejected,
            format!("{message}; undo a turn once the run settles"),
        ))
    }

    /// The turn, its lane and every worktree's snapshots, read under one store
    /// call and then put down.
    async fn undo_subject(&self, session_key: &str, turn: u32) -> ServiceResult<UndoSubject> {
        let Some(session_id) = panoptes_id(session_key) else {
            return Err(only_in_a_lane("undone"));
        };
        let (lane, turns, row, projects) = self
            .store
            .call(move |store| {
                let session = store.session(session_id)?;
                let lane = store.lane(session.lane_id)?;
                let turns = store.lane_turns(lane.id)?;
                let row = turns
                    .iter()
                    .find(|other| other.turn == turn)
                    .cloned()
                    .with_context(|| format!("Turn {turn} does not exist"))?;
                let mut projects = HashMap::new();
                for worktree in &row.worktrees {
                    projects.insert(worktree.project_id, store.project(worktree.project_id)?);
                }
                Ok((lane, turns, row, projects))
            })
            .await
            .map_err(err)?;
        if lane.state != LaneState::Active {
            return Err(ServiceError::new(
                ErrorKind::Rejected,
                "That lane is archived; restore it before undoing a turn",
            ));
        }
        if row.outcome.is_none() {
            return Err(ServiceError::new(
                ErrorKind::Rejected,
                format!("Turn {turn} has not settled yet"),
            ));
        }
        let mut worktrees = Vec::with_capacity(row.worktrees.len());
        for worktree in &row.worktrees {
            let project = projects
                .get(&worktree.project_id)
                .with_context(|| {
                    format!(
                        "Turn {turn} names project {} which is gone",
                        worktree.project_id
                    )
                })
                .map_err(err)?;
            let lane_worktree = lane
                .worktrees
                .iter()
                .find(|other| other.project_id == worktree.project_id)
                .with_context(|| {
                    format!(
                        "Lane {} has no worktree for project {}",
                        lane.id, worktree.project_id
                    )
                })
                .map_err(err)?;
            let path = PathBuf::from(&lane_worktree.path);
            let range = turn_range(worktree).and_then(|range| {
                if path.is_dir() {
                    Ok(range)
                } else {
                    Err(format!(
                        "The worktree for {} is gone from disk",
                        project.settings.name
                    ))
                }
            });
            worktrees.push(WorktreeSubject {
                project_id: worktree.project_id,
                project_name: project.settings.name.clone(),
                repo: PathBuf::from(&project.repo),
                path,
                range,
                later: later_ranges(turn, worktree.project_id, &turns),
            });
        }
        Ok(UndoSubject {
            lane,
            turn: row,
            projects,
            worktrees,
        })
    }

    /// The per-worktree previews, from the cache where it can and from Git
    /// where it cannot, all of it outside the async runtime.
    async fn preview_worktrees(
        &self,
        subject: &UndoSubject,
    ) -> ServiceResult<Vec<UndoWorktreePreview>> {
        let lane_id = subject.lane.id;
        let counts = self
            .count_turns(
                lane_id,
                std::slice::from_ref(&subject.turn),
                &subject.projects,
            )
            .await?;
        let jobs: Vec<PreviewJob> = subject
            .worktrees
            .iter()
            .map(|worktree| PreviewJob {
                project_id: worktree.project_id,
                project_name: worktree.project_name.clone(),
                repo: worktree.repo.clone(),
                path: worktree.path.clone(),
                range: worktree.range.clone(),
                later: worktree.later.clone(),
                counts: counts
                    .get(&(subject.turn.turn, worktree.project_id))
                    .copied(),
            })
            .collect();
        let known: HashMap<PathKey, Vec<String>> = {
            let cache = self.turn_paths.lock().unwrap();
            jobs.iter()
                .flat_map(|job| {
                    job.later
                        .iter()
                        .map(move |(later, _)| (lane_id, *later, job.project_id))
                })
                .filter_map(|key| cache.get(&key).map(|paths| (key, paths.clone())))
                .collect()
        };
        let (previews, learned) = spawn_blocking(move || {
            let mut learned = Vec::new();
            let previews = jobs
                .iter()
                .map(|job| preview_worktree(lane_id, job, &known, &mut learned))
                .collect::<anyhow::Result<Vec<_>>>()?;
            Ok::<_, anyhow::Error>((previews, learned))
        })
        .await
        .context("The undo preview stopped")
        .and_then(|result| result)
        .map_err(err)?;
        {
            let mut cache = self.turn_paths.lock().unwrap();
            for (key, paths) in learned {
                cache.insert(key, paths);
            }
        }
        Ok(previews)
    }

    /// Records one undo, one row per worktree, and then the refs that keep its
    /// pre-trees. Rows come first, as U2 records them: an undo interrupted
    /// between the two leaves records startup can account for instead of trees
    /// nothing explains.
    async fn record_undo(
        &self,
        lane: &Lane,
        turn: u32,
        written: &[Written],
    ) -> ServiceResult<Vec<TurnUndo>> {
        let lane_id = lane.id;
        let group = format!("undo:{lane_id}:{turn}:{}", now_ms());
        let rows = {
            let group = group.clone();
            let writes: Vec<(i64, String, String)> = written
                .iter()
                .map(|worktree| {
                    (
                        worktree.project_id,
                        worktree.pre_tree.clone(),
                        worktree.result_tree.clone(),
                    )
                })
                .collect();
            self.store
                .call(move |store| {
                    let new: Vec<NewUndo<'_>> = writes
                        .iter()
                        .map(|(project_id, pre_tree, result_tree)| NewUndo {
                            group_id: &group,
                            lane_id,
                            turn,
                            project_id: *project_id,
                            kind: UndoKind::Undo,
                            why: None,
                            pre_tree,
                            result_tree,
                        })
                        .collect();
                    store.insert_undos(&new)
                })
                .await
                .map_err(err)?
        };
        let refs: Vec<(PathBuf, String, String)> = rows
            .iter()
            .filter_map(|row| {
                written
                    .iter()
                    .find(|worktree| worktree.project_id == row.project_id)
                    .map(|worktree| {
                        (
                            worktree.repo.clone(),
                            row.pre_ref.clone(),
                            row.pre_tree.clone(),
                        )
                    })
            })
            .collect();
        let keep_lane = lane.clone();
        spawn_blocking(move || {
            for (repo, reference, tree) in &refs {
                write_tree_snapshot(repo, &keep_lane, reference, tree, None)?;
            }
            Ok::<(), anyhow::Error>(())
        })
        .await
        .context("The undo record's refs stopped")
        .and_then(|result| result)
        .map_err(err)?;
        Ok(rows)
    }
}

impl UndoSubject {
    /// The worktrees the undo writes, or the first reason it cannot touch all
    /// of them. Planned before anything is written, so a turn is undone in
    /// every repository or in none.
    fn plan_jobs(&self) -> anyhow::Result<Vec<PlanJob>> {
        self.worktrees
            .iter()
            .map(|worktree| {
                let range = worktree
                    .range
                    .clone()
                    .map_err(|reason| anyhow::anyhow!("{reason}"))?;
                Ok(PlanJob {
                    turn: self.turn.turn,
                    project_id: worktree.project_id,
                    project_name: worktree.project_name.clone(),
                    repo: worktree.repo.clone(),
                    path: worktree.path.clone(),
                    turns: vec![(range.from, range.to)],
                })
            })
            .collect()
    }
}

/// The later turns of one worktree whose snapshots can be compared with the
/// turn's own paths.
fn later_ranges(turn: u32, project_id: i64, turns: &[Turn]) -> Vec<(u32, TreeRange)> {
    turns
        .iter()
        .filter(|other| other.turn > turn)
        .filter_map(|other| {
            other
                .worktrees
                .iter()
                .find(|worktree| worktree.project_id == project_id)
                .and_then(|worktree| turn_range(worktree).ok())
                .map(|range| (other.turn, range))
        })
        .collect()
}

/// One worktree of a preview, computed outside the async runtime.
struct PreviewJob {
    project_id: i64,
    project_name: String,
    repo: PathBuf,
    path: PathBuf,
    range: Result<TreeRange, String>,
    later: Vec<(u32, TreeRange)>,
    counts: Option<TurnCounts>,
}

/// The paths a turn's worktree changed, remembered like its counts: a written
/// snapshot never changes, so one answer serves every later preview.
type PathKey = (i64, u32, i64);

/// What removing the turn would do in one worktree. A snapshot that is missing
/// or a plan the engine refuses is a value the preview names; a Git call that
/// fails is an error, because the preview would otherwise guess.
fn preview_worktree(
    lane_id: i64,
    job: &PreviewJob,
    known: &HashMap<PathKey, Vec<String>>,
    learned: &mut Vec<(PathKey, Vec<String>)>,
) -> anyhow::Result<UndoWorktreePreview> {
    let mut preview = UndoWorktreePreview {
        project_id: job.project_id,
        project_name: job.project_name.clone(),
        files: None,
        added: None,
        removed: None,
        later_turns: Vec::new(),
        human_edits_kept: false,
        conflicts: Vec::new(),
        unavailable: None,
    };
    let range = match &job.range {
        Ok(range) => range.clone(),
        Err(reason) => {
            preview.unavailable = Some(reason.clone());
            return Ok(preview);
        }
    };
    if let Some(counts) = job.counts {
        preview.files = Some(counts.files);
        preview.added = Some(counts.added);
        preview.removed = Some(counts.removed);
    }
    let pair = vec![(range.from.clone(), range.to.clone())];
    let plan = match plan_revert(&job.repo, &job.path, &pair) {
        Ok(plan) => plan,
        Err(error) => {
            preview.unavailable = Some(format!("{error:#}"));
            return Ok(preview);
        }
    };
    let own: HashSet<String> = changed_paths(&job.repo, &range.from, &range.to)?
        .into_iter()
        .map(|change| change.path)
        .collect();
    let mut later_paths: HashSet<String> = HashSet::new();
    for (later_turn, later_range) in &job.later {
        let key = (lane_id, *later_turn, job.project_id);
        let paths = match known.get(&key) {
            Some(paths) => paths.clone(),
            None => {
                let paths: Vec<String> =
                    changed_paths(&job.repo, &later_range.from, &later_range.to)?
                        .into_iter()
                        .map(|change| change.path)
                        .collect();
                learned.push((key, paths.clone()));
                paths
            }
        };
        if paths.iter().any(|path| own.contains(path)) {
            preview.later_turns.push(*later_turn);
        }
        later_paths.extend(paths);
    }
    preview.conflicts = plan.conflicts.clone();
    // The user's own edits are what moved since the turn's after snapshot and
    // belongs to no later turn. The undo keeps them unless it writes one of
    // their paths, which is what the merge reports as a conflict.
    let written: HashSet<&str> = plan
        .changes
        .iter()
        .map(|change| change.path.as_str())
        .collect();
    let user_paths: Vec<String> = changed_paths(&job.repo, &range.to, &plan.current_tree)?
        .into_iter()
        .map(|change| change.path)
        .filter(|path| !later_paths.contains(path))
        .collect();
    preview.human_edits_kept = !user_paths.is_empty()
        && user_paths
            .iter()
            .all(|path| !written.contains(path.as_str()));
    Ok(preview)
}

/// Which trees a plan merges, so a missing one is named for what it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PlanKind {
    /// The turn's own `(before, after)` trees; nothing is missing by design.
    Undo,
    /// A recorded undo's `(pre_undo, result)` trees, where the pre-undo tree
    /// only exists while the record's ref keeps it.
    Restore,
}

/// Plans every worktree's write, outside the async runtime and the store lock.
async fn plan_all(jobs: Vec<PlanJob>, kind: PlanKind) -> ServiceResult<Vec<Planned>> {
    spawn_blocking(move || {
        jobs.into_iter()
            .map(|job| {
                if kind == PlanKind::Restore {
                    for (restore_point, _) in &job.turns {
                        if !tree_exists(&job.repo, restore_point)? {
                            bail!(
                                "The restore point of the undo of turn {} is missing from {}",
                                job.turn,
                                job.project_name
                            );
                        }
                    }
                }
                let plan = plan_revert(&job.repo, &job.path, &job.turns)?;
                Ok(Planned {
                    turn: job.turn,
                    project_id: job.project_id,
                    project_name: job.project_name,
                    repo: job.repo,
                    path: job.path,
                    turns: job.turns,
                    plan,
                })
            })
            .collect::<anyhow::Result<Vec<_>>>()
    })
    .await
    .context("The undo plan stopped")
    .and_then(|result| result)
    .map_err(refused)
}

/// Writes every planned worktree. A worktree that moved on between the plan
/// and the write is planned once more, as the engine's contract says; a second
/// stale answer means something kept writing, and the writes stop there.
async fn write_all(planned: Vec<Planned>) -> Result<Vec<Written>, PartialWrite> {
    spawn_blocking(move || {
        let mut written = Vec::with_capacity(planned.len());
        for planned in planned {
            match write_one(&planned) {
                Ok(worktree) => written.push(worktree),
                Err(error) => return Err(PartialWrite { written, error }),
            }
        }
        Ok(written)
    })
    .await
    .unwrap_or_else(|error| {
        Err(PartialWrite {
            written: Vec::new(),
            error: error.into(),
        })
    })
}

/// One worktree's write, with the one re-plan a stale plan is allowed.
fn write_one(planned: &Planned) -> anyhow::Result<Written> {
    let plan = match apply_plan(&planned.path, &planned.plan) {
        Ok(Applied::Wrote { tree }) => {
            return Ok(written(planned, &planned.plan, tree));
        }
        Ok(Applied::Stale { .. }) => plan_revert(&planned.repo, &planned.path, &planned.turns)?,
        Err(error) => return Err(error),
    };
    if !plan.is_clean() {
        bail!(
            "The worktree moved on while the undo of turn {} was written and now conflicts on {}",
            planned.turn,
            plan.conflicts.join(", ")
        );
    }
    match apply_plan(&planned.path, &plan)? {
        Applied::Wrote { tree } => Ok(written(planned, &plan, tree)),
        Applied::Stale { .. } => bail!(
            "The worktree kept changing while the undo of turn {} was written",
            planned.turn
        ),
    }
}

fn written(planned: &Planned, plan: &RevertPlan, result_tree: String) -> Written {
    Written {
        project_id: planned.project_id,
        project_name: planned.project_name.clone(),
        repo: planned.repo.clone(),
        // The plan's snapshot is the worktree as it was when the undo was
        // planned; after a re-plan it is the newer one, which is what a
        // restore has to merge back from.
        pre_tree: plan.current_tree.clone(),
        result_tree,
        paths: plan
            .changes
            .iter()
            .map(|change| change.path.clone())
            .collect(),
    }
}

/// A refusal the user can act on: a plan the engine will not write, with the
/// reason it gave.
fn refused(error: anyhow::Error) -> ServiceError {
    ServiceError::new(ErrorKind::Rejected, format!("{error:#}"))
}

/// Whether a tree object is still in the repository, which a restore point
/// written before the row has to be.
fn tree_exists(repo: &Path, tree: &str) -> anyhow::Result<bool> {
    let output = crate::git::git(repo, &["cat-file", "-e", tree])?;
    Ok(output.status.success())
}
