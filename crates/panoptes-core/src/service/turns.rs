//! Turn checkpoint lifecycle and its read side. The service owns prompt and
//! event boundaries; Git snapshots and durable rows stay outside the harness
//! adapters.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Context as _;
use panoptes_harness::{HarnessEvent, PromptMode, PromptOutcome, Role, SessionStatus};
use serde::Serialize;
use tokio::task::spawn_blocking;

use super::error::err;
use super::key::panoptes_id;
use super::store::SharedStore;
use super::{Service, ServiceResult};
use crate::changes::{self, DiffOptions, TreeRange};
use crate::lanes::turn::{
    remove_orphan_turn_refs, remove_orphan_undo_refs, remove_turn_ref, turn_tree,
    write_tree_snapshot, write_turn_snapshot,
};
use crate::store::turns::{
    Boundary, SettleResult, SnapshotResult, Turn, TurnOutcome, TurnWorktree,
};
use crate::store::undos::{TurnUndo, UndoKind, UndoState};
use crate::store::{Lane, LaneState, Project, Store};

/// Per-process state for lane turns. Every method drops the state lock before
/// awaiting Git or SQLite work.
#[derive(Clone)]
pub(super) struct TurnCoordinator {
    store: SharedStore,
    state: Arc<Mutex<HashMap<String, SessionTurns>>>,
}

#[derive(Clone)]
struct PreparedTurn {
    turn: Turn,
    lane: Lane,
    worktrees: Vec<PreparedWorktree>,
    /// The prompt as it was typed. The store keeps only a short label, and a
    /// label is not an identity: two follow-ups can open with the same words.
    /// `None` for a turn restored from the store after a restart.
    text: Option<String>,
}

#[derive(Clone)]
struct PreparedWorktree {
    project_id: i64,
    repo: PathBuf,
    path: PathBuf,
    checkpoint_ref: Option<String>,
    before_ref: String,
    after_ref: String,
    previous_ref: Option<String>,
    previous_tree: Option<String>,
    before_tree: Option<String>,
    after_tree: Option<String>,
    boundary: Boundary,
    human_edits_before: bool,
    after_error: Option<String>,
}

#[derive(Default)]
struct SessionTurns {
    generation: Option<u64>,
    lane_id: Option<i64>,
    session_id: Option<i64>,
    /// The turn whose run is going on now.
    active: Option<PreparedTurn>,
    /// Turns whose prompt returned Started while another turn was still
    /// active. Ordered, because a harness that accepted a second prompt
    /// before the first settled runs them in that order.
    waiting: VecDeque<PreparedTurn>,
    /// A prompt whose response has not been returned yet.
    candidate: Option<PreparedTurn>,
    /// Prompts the harness has queued, in its order.
    queued: VecDeque<PreparedTurn>,
}

impl SessionTurns {
    fn matches(&self, generation: u64) -> bool {
        self.generation == Some(generation)
    }

    /// The turn a message belongs to: the running one, then one that has
    /// started, then the prompt in flight, then the one waiting its turn.
    fn current(&self) -> Option<&PreparedTurn> {
        self.active
            .as_ref()
            .or_else(|| self.waiting.front())
            .or(self.candidate.as_ref())
            .or_else(|| self.queued.front())
    }

    /// Every turn this generation still holds, running ones first.
    fn drain(
        &mut self,
    ) -> (
        Vec<PreparedTurn>, /* started */
        Vec<PreparedTurn>, /* never ran */
    ) {
        let mut started = Vec::new();
        started.extend(self.active.take());
        started.extend(self.waiting.drain(..));
        let mut never_ran = Vec::new();
        never_ran.extend(self.candidate.take());
        never_ran.extend(self.queued.drain(..));
        (started, never_ran)
    }
}

impl TurnCoordinator {
    pub(super) fn new(store: SharedStore) -> Self {
        Self {
            store,
            state: Arc::default(),
        }
    }

    /// A new process generation replaces any state a late event from its
    /// predecessor might try to settle. Turns the predecessor still held are
    /// finished here, with the worktree as it is now: waiting for startup
    /// reconciliation would credit their edits to whoever comes next.
    pub(super) async fn session_started(
        &self,
        key: &str,
        generation: u64,
        lane_id: Option<i64>,
        session_id: Option<i64>,
        writable: bool,
    ) {
        // Read through the store's own thread: SQLite never runs on the async
        // runtime, and a snapshot may be holding the same lock.
        let active_lane = match lane_id {
            Some(id) => self
                .store
                .call(move |store| {
                    Ok(store
                        .lane(id)
                        .ok()
                        .filter(|lane| lane.state == LaneState::Active))
                })
                .await
                .unwrap_or(None),
            None => None,
        };
        let writable = writable && active_lane.is_some() && session_id.is_some();
        let previous = {
            let mut all = self.state.lock().unwrap();
            all.remove(key)
        };
        if let Some(previous) = previous {
            self.finish_dropped(previous).await;
        }
        if writable {
            let mut all = self.state.lock().unwrap();
            all.insert(
                key.to_string(),
                SessionTurns {
                    generation: Some(generation),
                    lane_id,
                    session_id,
                    ..Default::default()
                },
            );
        }
    }

    /// Finishes the turns a replaced or closed session left behind: the ones
    /// that started are settled from the worktree as it is now, and the ones
    /// that never ran leave nothing to settle.
    async fn finish_dropped(&self, mut state: SessionTurns) {
        let (started, never_ran) = state.drain();
        for prepared in started {
            let _ = self
                .write_after(prepared, TurnOutcome::Stopped, false)
                .await;
        }
        for prepared in never_ran {
            self.discard(prepared).await;
        }
    }

    /// A session's process went away without a new one replacing it.
    pub(super) async fn session_closed(&self, key: &str) {
        let previous = self.state.lock().unwrap().remove(key);
        if let Some(previous) = previous {
            self.finish_dropped(previous).await;
        }
    }

    /// Reserves a turn and writes a provisional before snapshot before the
    /// harness receives the prompt. A steer modifies a running turn and does
    /// not invent a new one.
    pub(super) async fn prepare_prompt(
        &self,
        key: &str,
        generation: u64,
        prompt: &str,
        mode: PromptMode,
    ) -> anyhow::Result<Option<u32>> {
        if mode == PromptMode::Steer {
            return Ok(None);
        }
        let (lane_id, session_id) = {
            let all = self.state.lock().unwrap();
            let Some(state) = all.get(key).filter(|state| state.matches(generation)) else {
                return Ok(None);
            };
            match (state.lane_id, state.session_id) {
                (Some(lane), Some(session)) => (lane, session),
                _ => return Ok(None),
            }
        };
        let mut prepared = self
            .create_prepared(
                lane_id,
                session_id,
                None,
                prompt,
                mode == PromptMode::FollowUp,
                Boundary::Unavailable,
            )
            .await?;
        prepared.text = Some(prompt.to_string());
        let turn = prepared.turn.turn;
        let prepared = {
            let mut all = self.state.lock().unwrap();
            match all.get_mut(key).filter(|state| state.matches(generation)) {
                Some(state) => {
                    state.candidate = Some(prepared);
                    None
                }
                None => Some(prepared),
            }
        };
        if let Some(prepared) = prepared {
            self.discard(prepared).await;
        }
        Ok(Some(turn))
    }

    /// Resolves the prompt response. An immediate run upgrades its exact
    /// pre-prompt boundary; a queued run waits for its actual `RunStarted`.
    pub(super) async fn prompt_result(
        &self,
        key: &str,
        generation: u64,
        turn: u32,
        outcome: &Result<PromptOutcome, anyhow::Error>,
    ) {
        let candidate = {
            let mut all = self.state.lock().unwrap();
            all.get_mut(key)
                .filter(|state| state.matches(generation))
                .and_then(|state| {
                    (state
                        .candidate
                        .as_ref()
                        .is_some_and(|p| p.turn.turn == turn))
                    .then(|| state.candidate.take())
                    .flatten()
                })
        };
        let Some(prepared) = candidate else {
            return;
        };
        match outcome {
            Ok(PromptOutcome::Started) => {
                let _ = self.mark_boundary(&prepared, Boundary::Exact).await;
                let _ = self.set_queued(&prepared, false).await;
                let mut all = self.state.lock().unwrap();
                if let Some(state) = all.get_mut(key).filter(|s| s.matches(generation)) {
                    // A run that has not settled yet keeps its turn: the new
                    // one waits behind it rather than replacing it, which
                    // would leave the first turn unsettled and the late
                    // RunSettled settling the wrong one.
                    if state.active.is_none() {
                        state.active = Some(prepared);
                    } else {
                        state.waiting.push_back(prepared);
                    }
                }
            }
            Ok(PromptOutcome::Queued) => {
                let _ = self.set_queued(&prepared, true).await;
                let mut all = self.state.lock().unwrap();
                if let Some(state) = all.get_mut(key).filter(|s| s.matches(generation)) {
                    state.queued.push_back(prepared);
                }
            }
            Ok(PromptOutcome::Handled) | Err(_) => self.discard(prepared).await,
        }
    }

    /// Applies turn-relevant harness events after the status tracker has
    /// folded them, but before the UI sees them.
    pub(super) async fn handle_event(
        &self,
        key: &str,
        generation: u64,
        event: &HarnessEvent,
        status: SessionStatus,
    ) {
        match event {
            HarnessEvent::RunStarted => self.run_started(key, generation).await,
            HarnessEvent::RunSettled { aborted } => {
                let outcome = if *aborted {
                    TurnOutcome::Stopped
                } else if status == SessionStatus::Failed {
                    TurnOutcome::Failed
                } else {
                    TurnOutcome::Done
                };
                self.settle(key, generation, outcome).await;
            }
            HarnessEvent::Exited { .. } => {
                self.settle(key, generation, TurnOutcome::Failed).await;
            }
            HarnessEvent::QueueChanged { queued } => {
                self.queue_changed(key, generation, queued).await
            }
            HarnessEvent::MessageStarted { message_id, role } if *role == Role::User => {
                self.note_message(key, generation, message_id).await;
            }
            HarnessEvent::MessageCompleted { message } if message.role == Role::User => {
                self.note_message(key, generation, &message.id).await;
            }
            _ => {}
        }
    }

    /// Startup adoption of interrupted rows and cleanup of generated orphans.
    /// One turn that cannot be restored is given up on rather than left to
    /// fail again at every launch, and the rest still run.
    pub(super) async fn reconcile(&self) -> anyhow::Result<()> {
        let mut problems = Vec::new();
        let unfinished = self.store.call(|store| store.unfinished_turns()).await?;
        for turn in unfinished {
            let (lane_id, number) = (turn.lane_id, turn.turn);
            let store = self.store.clone();
            let prepared = spawn_blocking(move || {
                let store = store.lock();
                hydrate(&store, turn)
            })
            .await
            .unwrap_or_else(|error| Err(error.into()));
            let restored = match prepared {
                Ok(prepared) => self.reconcile_one(prepared).await,
                Err(error) => Err(error),
            };
            if let Err(error) = restored {
                let reason = format!("{error:#}");
                if let Err(error) = self
                    .store
                    .call(move |store| store.abandon_turn(lane_id, number, &reason))
                    .await
                {
                    problems.push(format!(
                        "Turn {number} of lane {lane_id} could not be settled: {error}"
                    ));
                }
            }
        }
        let mut owned: HashSet<String> = self
            .store
            .call(|store| store.owned_turn_refs())
            .await?
            .into_iter()
            .collect();
        // Undo pre-tree refs sit under their own prefix of the same lane, so
        // one owned set serves both walkers and neither can keep the other's.
        owned.extend(self.store.call(|store| store.owned_undo_refs()).await?);
        let lanes = self.store.call(|store| store.lanes()).await?;
        let store = self.store.clone();
        let errors = spawn_blocking(move || {
            let store = store.lock();
            let mut seen = HashSet::new();
            let mut errors = Vec::new();
            for lane in lanes {
                for worktree in &lane.worktrees {
                    let repo = match store.project(worktree.project_id) {
                        Ok(project) => PathBuf::from(&project.repo),
                        Err(error) => {
                            errors.push(format!("Could not read a turn's project: {error:#}"));
                            continue;
                        }
                    };
                    // Generated refs live under the lane's own prefix, so each
                    // lane in a repository needs its own pass. Keying on the
                    // repository alone skipped every lane after the first.
                    if !seen.insert((repo.clone(), lane.name.clone())) {
                        continue;
                    }
                    if let Err(error) = remove_orphan_turn_refs(&repo, &lane, &owned) {
                        errors.push(format!(
                            "Could not clean up turn refs in {}: {error:#}",
                            repo.display()
                        ));
                    }
                    if let Err(error) = remove_orphan_undo_refs(&repo, &lane, &owned) {
                        errors.push(format!(
                            "Could not clean up undo refs in {}: {error:#}",
                            repo.display()
                        ));
                    }
                }
            }
            errors
        })
        .await
        .unwrap_or_else(|_| vec!["Turn ref cleanup stopped unexpectedly".to_string()]);
        problems.extend(errors);
        if !problems.is_empty() {
            anyhow::bail!(problems.join("; "));
        }
        Ok(())
    }

    async fn create_prepared(
        &self,
        lane_id: i64,
        session_id: i64,
        message_id: Option<&str>,
        prompt: &str,
        queued: bool,
        boundary: Boundary,
    ) -> anyhow::Result<PreparedTurn> {
        let message_id = message_id.map(str::to_string);
        let prompt = prompt.to_string();
        let store = self.store.clone();
        spawn_blocking(move || {
            let store = store.lock();
            let turn =
                store.create_turn(lane_id, session_id, message_id.as_deref(), &prompt, queued)?;
            match prepare_turn(&store, turn.clone(), boundary) {
                Ok(prepared) => Ok(prepared),
                Err(error) => {
                    // The row is committed already, so a preparation that
                    // fails must take it back: leaving it would consume a turn
                    // number and be settled as Stopped at the next launch,
                    // with an after snapshot taken long after the fact.
                    let _ = discard_generated_turn(&store, &turn);
                    Err(error)
                }
            }
        })
        .await?
    }

    async fn refresh_before(&self, prepared: &PreparedTurn) {
        let prepared = prepared.clone();
        let store = self.store.clone();
        let _ = spawn_blocking(move || {
            let store = store.lock();
            let (lane_id, turn) = (prepared.turn.lane_id, prepared.turn.turn);
            for worktree in &prepared.worktrees {
                // The parent and the comparison base are read again here: when
                // this prompt was queued the turn ahead of it had no after
                // tree, so the values from `hydrate` were the turn before's.
                // Its agent edits would then count as the human's, and the
                // snapshot would be parented to the wrong ref.
                let previous = store.previous_after(lane_id, turn, worktree.project_id)?;
                let (previous_ref, previous_tree) = match previous {
                    Some((reference, tree)) => (Some(reference), Some(tree)),
                    None => (None, None),
                };
                match write_turn_snapshot(
                    &worktree.path,
                    &worktree.repo,
                    &prepared.lane,
                    &worktree.before_ref,
                    previous_ref.as_deref(),
                ) {
                    Ok(tree) => {
                        let human = previous_tree
                            .as_deref()
                            .is_some_and(|previous| previous != tree);
                        store.set_turn_before(
                            lane_id,
                            turn,
                            &SnapshotResult {
                                project_id: worktree.project_id,
                                tree,
                                human_edits_before: human,
                            },
                            Boundary::Observed,
                            None,
                        )?;
                    }
                    Err(error) => store.fail_turn_before(
                        lane_id,
                        turn,
                        worktree.project_id,
                        &format!("{error:#}"),
                    )?,
                }
            }
            Ok::<(), anyhow::Error>(())
        })
        .await;
    }

    async fn run_started(&self, key: &str, generation: u64) {
        // A run that starts now belongs either to a turn whose prompt already
        // answered Started while an earlier turn was still active, or to a
        // prompt the harness queued. Neither holds a usable boundary yet: the
        // worktree was snapshotted before the turn ahead of them finished, and
        // the run they belong to starts now. A prompt whose answer has not
        // arrived is not touched here: it already holds its exact pre-prompt
        // boundary, and re-snapshotting could catch the agent mid-edit.
        let pending = {
            let mut all = self.state.lock().unwrap();
            let Some(state) = all.get_mut(key).filter(|state| state.matches(generation)) else {
                return;
            };
            if state.active.is_some() {
                return;
            }
            state
                .waiting
                .pop_front()
                .or_else(|| state.queued.pop_front())
        };
        // A turn begins at Service::prompt. A harness-only RunStarted with no
        // prompt does not invent one, and never blocks event forwarding.
        let Some(pending) = pending else {
            return;
        };
        // `refresh_before` re-reads the previous after snapshot, so the new
        // boundary is parented to the turn this one follows and its agent's
        // edits are not mistaken for the user's.
        self.refresh_before(&pending).await;
        let prepared = pending;
        let mut all = self.state.lock().unwrap();
        if let Some(state) = all.get_mut(key).filter(|state| state.matches(generation)) {
            state.active = Some(prepared);
        }
    }

    async fn settle(&self, key: &str, generation: u64, outcome: TurnOutcome) {
        let prepared = {
            let mut all = self.state.lock().unwrap();
            let Some(state) = all.get_mut(key).filter(|state| state.matches(generation)) else {
                return;
            };
            // Only turns that ran: a queued follow-up that never started must
            // not be given this run's after snapshot.
            state.active.take().or_else(|| state.waiting.pop_front())
        };
        if let Some(prepared) = prepared {
            let _ = self.write_after(prepared, outcome, false).await;
        }
    }

    async fn write_after(
        &self,
        prepared: PreparedTurn,
        outcome: TurnOutcome,
        recovered: bool,
    ) -> anyhow::Result<()> {
        let store = self.store.clone();
        spawn_blocking(move || {
            let store = store.lock();
            let (lane_id, turn) = (prepared.turn.lane_id, prepared.turn.turn);
            for worktree in &prepared.worktrees {
                if worktree.after_tree.is_some() || worktree.after_error.is_some() {
                    continue;
                }
                match after_snapshot(&prepared.lane, worktree, recovered) {
                    Ok(Some(result)) => store.set_turn_after(lane_id, turn, &result, None)?,
                    Ok(None) => store.fail_turn_after(
                        lane_id,
                        turn,
                        worktree.project_id,
                        "No worktree or archive checkpoint is available",
                    )?,
                    Err(error) => store.fail_turn_after(
                        lane_id,
                        turn,
                        worktree.project_id,
                        &format!("{error:#}"),
                    )?,
                }
            }
            store.settle_turn(lane_id, turn, outcome)?;
            Ok::<(), anyhow::Error>(())
        })
        .await??;
        Ok(())
    }

    async fn reconcile_one(&self, prepared: PreparedTurn) -> anyhow::Result<()> {
        let store = self.store.clone();
        spawn_blocking(move || {
            let store = store.lock();
            let (lane_id, turn) = (prepared.turn.lane_id, prepared.turn.turn);
            for worktree in &prepared.worktrees {
                match &worktree.before_tree {
                    Some(tree) if worktree.boundary == Boundary::Unavailable => {
                        store.set_turn_before(
                            lane_id,
                            turn,
                            &SnapshotResult {
                                project_id: worktree.project_id,
                                tree: tree.clone(),
                                human_edits_before: worktree.human_edits_before,
                            },
                            Boundary::Observed,
                            None,
                        )?;
                    }
                    Some(_) => {}
                    None => match turn_tree(&worktree.repo, &worktree.before_ref) {
                        Ok(Some(tree)) => {
                            let human = worktree
                                .previous_tree
                                .as_deref()
                                .is_some_and(|previous| previous != tree);
                            store.set_turn_before(
                                lane_id,
                                turn,
                                &SnapshotResult {
                                    project_id: worktree.project_id,
                                    tree,
                                    human_edits_before: human,
                                },
                                Boundary::Observed,
                                None,
                            )?;
                        }
                        Ok(None) => store.fail_turn_before(
                            lane_id,
                            turn,
                            worktree.project_id,
                            "The before snapshot is missing",
                        )?,
                        Err(error) => store.fail_turn_before(
                            lane_id,
                            turn,
                            worktree.project_id,
                            &format!("{error:#}"),
                        )?,
                    },
                }
                if worktree.after_tree.is_some() || worktree.after_error.is_some() {
                    continue;
                }
                match after_snapshot(&prepared.lane, worktree, true) {
                    Ok(Some(result)) => store.set_turn_after(lane_id, turn, &result, None)?,
                    Ok(None) => store.fail_turn_after(
                        lane_id,
                        turn,
                        worktree.project_id,
                        "No worktree or archive checkpoint is available",
                    )?,
                    Err(error) => store.fail_turn_after(
                        lane_id,
                        turn,
                        worktree.project_id,
                        &format!("{error:#}"),
                    )?,
                }
            }
            store.settle_turn(lane_id, turn, TurnOutcome::Stopped)?;
            Ok::<(), anyhow::Error>(())
        })
        .await??;
        Ok(())
    }

    async fn queue_changed(
        &self,
        key: &str,
        generation: u64,
        queued: &[panoptes_harness::QueuedPrompt],
    ) {
        let updates = {
            let mut all = self.state.lock().unwrap();
            let Some(state) = all.get_mut(key).filter(|state| state.matches(generation)) else {
                return;
            };
            let mut entries: Vec<&mut PreparedTurn> = state.queued.iter_mut().collect();
            if let Some(candidate) = state
                .candidate
                .as_mut()
                .filter(|prepared| prepared.turn.queued)
            {
                entries.push(candidate);
            }
            let mut updates = Vec::new();
            for prompt in queued
                .iter()
                .filter(|prompt| prompt.mode != PromptMode::Steer)
            {
                // The whole prompt identifies a queued turn; its first line is
                // only a label, and two follow-ups can share one. Turns
                // restored from the store have nothing but the label, so they
                // fall back to it.
                //
                // The queue lists every prompt still waiting, so prompts
                // matched on an earlier change come round again. One whose id
                // a turn already holds is done; matching it by text would
                // hand its id to the next turn with the same words.
                if entries
                    .iter()
                    .any(|prepared| prepared.turn.message_id.as_deref() == Some(prompt.id.as_str()))
                {
                    continue;
                }
                let unmatched = |prepared: &&mut PreparedTurn| prepared.turn.message_id.is_none();
                let by_text = entries.iter().position(|prepared| {
                    unmatched(prepared) && prepared.text.as_deref() == Some(prompt.text.as_str())
                });
                let label = first_line(&prompt.text);
                let index = by_text.or_else(|| {
                    entries.iter().position(|prepared| {
                        unmatched(prepared)
                            && prepared.text.is_none()
                            && prepared.turn.prompt == label
                    })
                });
                if let Some(prepared) = index.and_then(|index| entries.get_mut(index)) {
                    prepared.turn.message_id = Some(prompt.id.clone());
                    updates.push((prepared.turn.lane_id, prepared.turn.turn, prompt.id.clone()));
                }
            }
            updates
        };
        for (lane_id, turn, message_id) in updates {
            let _ = self
                .store
                .call(move |store| store.set_turn_message_id(lane_id, turn, &message_id))
                .await;
        }
    }

    async fn note_message(&self, key: &str, generation: u64, message_id: &str) {
        let update = {
            let all = self.state.lock().unwrap();
            let Some(state) = all.get(key).filter(|state| state.matches(generation)) else {
                return;
            };
            state
                .current()
                .map(|prepared| (prepared.turn.lane_id, prepared.turn.turn))
        };
        if let Some((lane_id, turn)) = update {
            let message_id = message_id.to_string();
            let _ = self
                .store
                .call(move |store| store.set_turn_message_id(lane_id, turn, &message_id))
                .await;
        }
    }

    async fn mark_boundary(
        &self,
        prepared: &PreparedTurn,
        boundary: Boundary,
    ) -> anyhow::Result<()> {
        let (lane_id, turn) = (prepared.turn.lane_id, prepared.turn.turn);
        self.store
            .call(move |store| store.mark_turn_boundary(lane_id, turn, boundary))
            .await
    }

    async fn set_queued(&self, prepared: &PreparedTurn, queued: bool) -> anyhow::Result<()> {
        let (lane_id, turn) = (prepared.turn.lane_id, prepared.turn.turn);
        self.store
            .call(move |store| store.set_turn_queued(lane_id, turn, queued))
            .await
    }

    async fn discard(&self, prepared: PreparedTurn) {
        let store = self.store.clone();
        let _ = spawn_blocking(move || {
            let store = store.lock();
            discard_generated_turn(&store, &prepared.turn)
        })
        .await;
    }
}

impl Service {
    /// Reconciles interrupted turn checkpoints at startup. Failure is
    /// reported to the app's caller; it does not replace the existing store.
    pub async fn reconcile_turns(&self) -> anyhow::Result<()> {
        self.turns.reconcile().await
    }
}

/// Takes the pre-prompt snapshot of every worktree of a turn it just created.
fn prepare_turn(store: &Store, turn: Turn, boundary: Boundary) -> anyhow::Result<PreparedTurn> {
    let prepared = hydrate(store, turn)?;
    for worktree in &prepared.worktrees {
        match write_turn_snapshot(
            &worktree.path,
            &worktree.repo,
            &prepared.lane,
            &worktree.before_ref,
            worktree.previous_ref.as_deref(),
        ) {
            Ok(tree) => {
                let human = worktree
                    .previous_tree
                    .as_deref()
                    .is_some_and(|previous| previous != tree);
                store.set_turn_before(
                    prepared.turn.lane_id,
                    prepared.turn.turn,
                    &SnapshotResult {
                        project_id: worktree.project_id,
                        tree,
                        human_edits_before: human,
                    },
                    boundary,
                    None,
                )?;
            }
            Err(error) => store.fail_turn_before(
                prepared.turn.lane_id,
                prepared.turn.turn,
                worktree.project_id,
                &format!("{error:#}"),
            )?,
        }
    }
    Ok(prepared)
}

/// Drops a turn that never became a run: its rows, and any refs already
/// written for it. Errors are ignored; there is nothing left to fix.
fn discard_generated_turn(store: &Store, turn: &Turn) -> anyhow::Result<()> {
    for worktree in &turn.worktrees {
        if let Ok(project) = store.project(worktree.project_id) {
            let repo = PathBuf::from(&project.repo);
            let _ = remove_turn_ref(&repo, &worktree.before_ref);
            let _ = remove_turn_ref(&repo, &worktree.after_ref);
        }
    }
    store.discard_turn(turn.lane_id, turn.turn)
}

fn hydrate(store: &Store, turn: Turn) -> anyhow::Result<PreparedTurn> {
    let lane = store.lane(turn.lane_id)?;
    let mut worktrees = Vec::with_capacity(turn.worktrees.len());
    for row in &turn.worktrees {
        let project = store.project(row.project_id)?;
        let lane_worktree = lane
            .worktrees
            .iter()
            .find(|worktree| worktree.project_id == row.project_id)
            .with_context(|| format!("Lane {} lost worktree {}", lane.id, row.project_id))?;
        let previous = store.previous_after(lane.id, turn.turn, row.project_id)?;
        let (previous_ref, previous_tree) = match previous {
            Some((reference, tree)) => (Some(reference), Some(tree)),
            None => (None, None),
        };
        worktrees.push(PreparedWorktree {
            project_id: row.project_id,
            repo: PathBuf::from(&project.repo),
            path: PathBuf::from(&lane_worktree.path),
            checkpoint_ref: lane_worktree.checkpoint_ref.clone(),
            before_ref: row.before_ref.clone(),
            after_ref: row.after_ref.clone(),
            previous_ref,
            previous_tree,
            before_tree: row.before_tree.clone(),
            after_tree: row.after_tree.clone(),
            boundary: row.boundary,
            human_edits_before: row.human_edits_before,
            after_error: row.after_error.clone(),
        });
    }
    Ok(PreparedTurn {
        turn,
        lane,
        worktrees,
        text: None,
    })
}

/// Adopts an existing generated after ref, snapshots a live worktree, or
/// falls back to an archive checkpoint. No user state is changed.
fn after_snapshot(
    lane: &Lane,
    worktree: &PreparedWorktree,
    recovered: bool,
) -> anyhow::Result<Option<SettleResult>> {
    if let Some(tree) = turn_tree(&worktree.repo, &worktree.after_ref)? {
        return Ok(Some(SettleResult {
            project_id: worktree.project_id,
            tree,
            recovered: true,
        }));
    }
    if worktree.path.is_dir() {
        let tree = write_turn_snapshot(
            &worktree.path,
            &worktree.repo,
            lane,
            &worktree.after_ref,
            Some(&worktree.before_ref),
        )?;
        return Ok(Some(SettleResult {
            project_id: worktree.project_id,
            tree,
            recovered,
        }));
    }
    if let Some(checkpoint) = &worktree.checkpoint_ref
        && let Some(tree) = turn_tree(&worktree.repo, checkpoint)?
    {
        write_tree_snapshot(
            &worktree.repo,
            lane,
            &worktree.after_ref,
            &tree,
            Some(&worktree.before_ref),
        )?;
        return Ok(Some(SettleResult {
            project_id: worktree.project_id,
            tree,
            recovered: true,
        }));
    }
    Ok(None)
}

fn first_line(text: &str) -> String {
    let line = text.trim().lines().next().unwrap_or_default().trim();
    if line.is_empty() {
        "Run".to_string()
    } else {
        line.to_string()
    }
}

/// One turn as the transcript and the undo preview read it: the prompt that
/// opened it, how it ended, and what each worktree's snapshots hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnSummary {
    pub lane_id: i64,
    pub turn: u32,
    /// The prompt message the turn opened, so a transcript message can name
    /// its checkpoint.
    pub message_id: Option<String>,
    /// The short prompt label Panoptes kept, never the prompt itself.
    pub prompt_label: String,
    pub outcome: Option<TurnOutcome>,
    pub started_at: i64,
    pub settled_at: Option<i64>,
    pub worktrees: Vec<TurnWorktreeSummary>,
    /// The turn's newest undo record, when one was made. It reads from the
    /// store, so a window that reloads shows the same undone turn as the one
    /// that undid it.
    pub undo: Option<TurnUndoSummary>,
}

/// A turn's newest undo record: what a restore takes back, and whether the
/// work is still out. A turn undone more than once reports the record in
/// force, never the history of the earlier ones.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnUndoSummary {
    /// The group's first record, which is what a restore is given.
    pub id: i64,
    pub group_id: String,
    pub kind: UndoKind,
    /// The short reason a rewind gave; undo records carry none.
    pub why: Option<String>,
    pub state: UndoState,
}

/// What one turn changed in one worktree. The counts stay `None` unless the
/// snapshots prove them: missing evidence is shown as missing, never as
/// nothing changed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TurnWorktreeSummary {
    pub project_id: i64,
    pub project_name: String,
    pub boundary: Boundary,
    pub human_edits_before: bool,
    pub files_changed: Option<u64>,
    pub added: Option<u64>,
    pub removed: Option<u64>,
    /// Both snapshots are there, trusted and readable as a diff.
    pub available: bool,
}

/// A count already computed for one worktree of one turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct TurnCounts {
    pub(super) files: u64,
    pub(super) added: u64,
    pub(super) removed: u64,
}

/// One worktree diff still to compute outside the async runtime.
struct CountJob {
    turn: u32,
    project_id: i64,
    repo: PathBuf,
    range: TreeRange,
}

impl Service {
    /// The turns of the lane a session belongs to, oldest first. A
    /// conversation with no lane has no turns at all: it answers with an
    /// empty list rather than an error, so any open session can be asked.
    ///
    /// The line counts come from the diff of each worktree's before and after
    /// trees. They are computed the first time a turn is asked for and kept
    /// for the life of the process, because a written snapshot never changes.
    pub async fn turns(&self, session_key: &str) -> ServiceResult<Vec<TurnSummary>> {
        let Some(session_id) = panoptes_id(session_key) else {
            return Ok(Vec::new());
        };
        let (lane_id, turns, projects, undos) = self
            .store
            .call(move |store| {
                let session = store.session(session_id)?;
                let turns = store.lane_turns(session.lane_id)?;
                let undos = store.lane_undos(session.lane_id)?;
                let mut projects = HashMap::new();
                for worktree in turns.iter().flat_map(|turn| &turn.worktrees) {
                    if let std::collections::hash_map::Entry::Vacant(entry) =
                        projects.entry(worktree.project_id)
                    {
                        entry.insert(store.project(worktree.project_id)?);
                    }
                }
                Ok((session.lane_id, turns, projects, undos))
            })
            .await
            .map_err(err)?;
        let counts = self.count_turns(lane_id, &turns, &projects).await?;
        summaries(lane_id, turns, &projects, &counts, &undos).map_err(err)
    }

    /// The counts of every worktree whose snapshots prove a diff, from the
    /// cache where it can and from Git where it cannot. Everything else is
    /// left out, so the caller reports it as unavailable.
    pub(super) async fn count_turns(
        &self,
        lane_id: i64,
        turns: &[Turn],
        projects: &HashMap<i64, Project>,
    ) -> ServiceResult<HashMap<(u32, i64), TurnCounts>> {
        let mut counts = HashMap::new();
        let mut jobs = Vec::new();
        for turn in turns {
            for worktree in &turn.worktrees {
                let Some(range) = snapshot_range(worktree) else {
                    continue;
                };
                let key = (lane_id, turn.turn, worktree.project_id);
                let known = self.turn_counts.lock().unwrap().get(&key).copied();
                if let Some(known) = known {
                    counts.insert((turn.turn, worktree.project_id), known);
                    continue;
                }
                // The project row cannot be gone while a worktree row points
                // at it, so a missing one is a store fault worth reporting.
                let project = projects.get(&worktree.project_id).with_context(|| {
                    format!(
                        "Turn {} names project {} which is gone",
                        turn.turn, worktree.project_id
                    )
                })?;
                jobs.push(CountJob {
                    turn: turn.turn,
                    project_id: worktree.project_id,
                    repo: PathBuf::from(&project.repo),
                    range,
                });
            }
        }
        if jobs.is_empty() {
            return Ok(counts);
        }
        let computed = spawn_blocking(move || {
            let mut computed = Vec::with_capacity(jobs.len());
            for job in jobs {
                let result =
                    changes::diff(&job.repo, &job.range, DiffOptions::default()).map(|changes| {
                        TurnCounts {
                            files: changes.totals.files as u64,
                            added: changes.totals.added,
                            removed: changes.totals.removed,
                        }
                    });
                computed.push(((job.turn, job.project_id), result));
            }
            computed
        })
        .await
        .context("The turn diff stopped")
        .map_err(err)?;
        let mut cache = self.turn_counts.lock().unwrap();
        for (key, result) in computed {
            // A diff Git could not read is not a count: the next ask tries
            // again instead of remembering a failure as evidence.
            if let Ok(known) = result {
                cache.insert((lane_id, key.0, key.1), known);
                counts.insert(key, known);
            }
        }
        Ok(counts)
    }
}

/// The trees a worktree's turn changed, when the row has both and no error
/// says they cannot be trusted. The reason a turn cannot be compared is kept
/// for the undo preview, which shows missing evidence as missing.
pub(super) fn turn_range(worktree: &TurnWorktree) -> Result<TreeRange, String> {
    if worktree.boundary == Boundary::Unavailable {
        return Err("The turn's starting point was never recorded".to_string());
    }
    if let Some(error) = &worktree.error {
        return Err(format!("The turn's before snapshot failed: {error}"));
    }
    if let Some(error) = &worktree.after_error {
        return Err(format!("The turn's after snapshot failed: {error}"));
    }
    let from = worktree
        .before_tree
        .clone()
        .ok_or_else(|| "The turn's before snapshot is missing".to_string())?;
    let to = worktree
        .after_tree
        .clone()
        .ok_or_else(|| "The turn's after snapshot is missing".to_string())?;
    Ok(TreeRange { from, to })
}

/// The trees a worktree's turn changed, when the row has both and no error
/// says they cannot be trusted.
fn snapshot_range(worktree: &TurnWorktree) -> Option<TreeRange> {
    turn_range(worktree).ok()
}

fn summaries(
    lane_id: i64,
    turns: Vec<Turn>,
    projects: &HashMap<i64, Project>,
    counts: &HashMap<(u32, i64), TurnCounts>,
    undos: &[TurnUndo],
) -> anyhow::Result<Vec<TurnSummary>> {
    let latest = latest_undos(undos);
    turns
        .into_iter()
        .map(|turn| {
            let number = turn.turn;
            Ok(TurnSummary {
                lane_id,
                turn: number,
                message_id: turn.message_id,
                prompt_label: turn.prompt,
                outcome: turn.outcome,
                started_at: turn.started_at,
                settled_at: turn.settled_at,
                worktrees: worktree_summaries(number, turn.worktrees, projects, counts)?,
                undo: latest.get(&number).cloned(),
            })
        })
        .collect()
}

/// Each turn's newest undo record, as its group stands.
///
/// A group is written and restored as one act, so any of its rows reports the
/// same state, and its lowest id is the record a restore names. Records come
/// oldest first, so walking them backwards finds the one in force first.
fn latest_undos(undos: &[TurnUndo]) -> HashMap<u32, TurnUndoSummary> {
    let mut first: HashMap<&str, i64> = HashMap::new();
    for row in undos {
        first
            .entry(row.group_id.as_str())
            .and_modify(|id| *id = (*id).min(row.id))
            .or_insert(row.id);
    }
    let mut latest: HashMap<u32, TurnUndoSummary> = HashMap::new();
    for row in undos.iter().rev() {
        latest.entry(row.turn).or_insert_with(|| TurnUndoSummary {
            id: first.get(row.group_id.as_str()).copied().unwrap_or(row.id),
            group_id: row.group_id.clone(),
            kind: row.kind,
            why: row.why.clone(),
            state: row.state,
        });
    }
    latest
}

fn worktree_summaries(
    turn: u32,
    worktrees: Vec<TurnWorktree>,
    projects: &HashMap<i64, Project>,
    counts: &HashMap<(u32, i64), TurnCounts>,
) -> anyhow::Result<Vec<TurnWorktreeSummary>> {
    worktrees
        .into_iter()
        .map(|worktree| {
            let project = projects.get(&worktree.project_id).with_context(|| {
                format!(
                    "Turn {turn} names project {} which is gone",
                    worktree.project_id
                )
            })?;
            let known = counts.get(&(turn, worktree.project_id)).copied();
            Ok(TurnWorktreeSummary {
                project_id: worktree.project_id,
                project_name: project.settings.name.clone(),
                boundary: worktree.boundary,
                human_edits_before: worktree.human_edits_before,
                files_changed: known.map(|known| known.files),
                added: known.map(|known| known.added),
                removed: known.map(|known| known.removed),
                available: known.is_some(),
            })
        })
        .collect()
}
