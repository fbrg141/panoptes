//! The undo offer and its dock: which prompt turns can have their work
//! removed, what removing one would do, what the dock says while it waits and
//! after it did, and what ⌘Z and "Tell the agent" make of what it did.
//!
//! Every claim here is one the service can back. Counts that no snapshot
//! proves stay unknown rather than zero, and "your edits" appears only for a
//! preview that proves the user's own work is not written by the removal.

use panoptes_core::service::{TurnSummary, UndoOutcome, UndoPreview, UndoWorktreeChange};
use panoptes_core::store::UndoState;
use panoptes_harness::SessionStatus;

use super::format::plural;
use super::sidebar::MenuEntry;

/// The action a prompt turn carries for its checkpoint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnUndo {
    /// "Undo turn", on hover and in the turn's menu.
    Offer { turn: u32 },
    /// The turn's work is out: the turn dims and says "undone". A record can
    /// put it back unless the lane's run is going, which is why the restore
    /// handle is optional.
    Undone { turn: u32, restore: Option<i64> },
}

/// What a prompt turn offers, given the flag, the lane's status and what the
/// lane's turns read.
///
/// Nothing is offered with the flag off, while the lane's run is going, for a
/// turn that has not settled, for a checkpoint whose snapshots are missing
/// and for a turn that changed no file: an offer there would be a promise the
/// undo cannot keep. An undone turn stays dimmed while a run goes, because
/// that is a fact the store proved, but its restore waits for the run to end.
pub fn turn_undo(
    flag: bool,
    status: SessionStatus,
    summary: Option<&TurnSummary>,
) -> Option<TurnUndo> {
    if !flag {
        return None;
    }
    let summary = summary?;
    let busy = matches!(status, SessionStatus::Running | SessionStatus::Waiting);
    if let Some(undo) = &summary.undo
        && undo.state == UndoState::Applied
    {
        return Some(TurnUndo::Undone {
            turn: summary.turn,
            restore: (!busy).then_some(undo.id),
        });
    }
    if busy
        || summary.outcome.is_none()
        || !summary.worktrees.iter().all(|worktree| worktree.available)
    {
        return None;
    }
    // A turn that changed nothing has nothing to remove, and a merge with no
    // change would only report a removal that never was.
    if summary
        .worktrees
        .iter()
        .all(|worktree| worktree.files_changed == Some(0))
    {
        return None;
    }
    Some(TurnUndo::Offer { turn: summary.turn })
}

/// The turn's context menu: the same actions its hover row shows, so a turn
/// whose footer is scrolled away still offers them.
pub fn turn_menu(action: Option<&TurnUndo>) -> Vec<MenuEntry> {
    match action {
        Some(TurnUndo::Offer { turn }) => vec![MenuEntry::item(
            "undo-turn",
            format!("Undo turn {turn}"),
            Some("rotate-ccw"),
        )],
        Some(TurnUndo::Undone {
            turn,
            restore: Some(_),
        }) => vec![MenuEntry::item(
            "restore-turn",
            format!("Restore turn {turn}"),
            Some("rotate-ccw"),
        )],
        // A restore that waits for the run, or no checkpoint at all: a menu
        // that only repeats a disabled row teaches nothing.
        _ => Vec::new(),
    }
}

/// One worktree's part of an offer, as the preview proved it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoWorktreeOffer {
    pub project: String,
    /// Files, added and removed lines; `None` where no snapshot proves them.
    pub files: Option<u64>,
    pub added: Option<u64>,
    pub removed: Option<u64>,
    /// Later turns of this worktree whose changes touch the turn's own paths.
    pub later_turns: Vec<u32>,
    /// An edit the user made after the turn stays in what the removal leaves.
    pub keeps_user_edits: bool,
    /// Paths the merge cannot agree on; nothing is written when one is named.
    pub conflicts: Vec<String>,
    /// Why this worktree cannot be removed, when it cannot.
    pub unavailable: Option<String>,
}

/// What removing one turn would do, and whether it can be done at all.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoOffer {
    pub turn: u32,
    pub worktrees: Vec<UndoWorktreeOffer>,
    /// Why the removal cannot be made, when it cannot. A blocked offer still
    /// names what it would have removed, so the user sees the file that
    /// stands in the way instead of a button that does nothing.
    pub blocked: Option<String>,
}

impl UndoOffer {
    /// The offer a preview supports. Missing evidence or a named conflict
    /// blocks it; the undo has no partial apply to fall back on.
    pub fn from_preview(preview: &UndoPreview) -> Self {
        let worktrees: Vec<UndoWorktreeOffer> = preview
            .worktrees
            .iter()
            .map(|worktree| UndoWorktreeOffer {
                project: worktree.project_name.clone(),
                files: worktree.files,
                added: worktree.added,
                removed: worktree.removed,
                later_turns: worktree.later_turns.clone(),
                keeps_user_edits: worktree.human_edits_kept,
                conflicts: worktree.conflicts.clone(),
                unavailable: worktree.unavailable.clone(),
            })
            .collect();
        let blocked = worktrees
            .iter()
            .find_map(|worktree| worktree.unavailable.clone())
            .or_else(|| {
                let conflicts: Vec<&str> = worktrees
                    .iter()
                    .flat_map(|worktree| worktree.conflicts.iter().map(String::as_str))
                    .collect();
                (!conflicts.is_empty()).then(|| format!("conflicts {}", conflicts.join(", ")))
            });
        Self {
            turn: preview.turn,
            worktrees,
            blocked,
        }
    }

    /// The one line the dock shows: the title, what goes, what stays and how
    /// cleanly it goes.
    pub fn label(&self) -> String {
        let mut parts = vec![format!("Remove turn {}", self.turn), self.reverts()];
        parts.extend(self.keeps());
        parts.push(self.cleanliness());
        parts.join(" · ")
    }

    /// What the removal takes out, worktree by worktree.
    pub fn reverts(&self) -> String {
        let parts: Vec<String> = self
            .worktrees
            .iter()
            .map(UndoWorktreeOffer::revert_clause)
            .collect();
        format!("reverts {}", parts.join(", "))
    }

    /// What stays: the later turns whose files the removal touches, and the
    /// user's own edits only when the preview proves they survive. A preview
    /// that cannot say leaves the clause out; it never claims what it cannot
    /// show.
    pub fn keeps(&self) -> Vec<String> {
        let mut later: Vec<u32> = self
            .worktrees
            .iter()
            .flat_map(|worktree| worktree.later_turns.iter().copied())
            .collect();
        later.sort_unstable();
        later.dedup();
        let keeps_turns = !later.is_empty();
        let keeps_edits = self
            .worktrees
            .iter()
            .any(|worktree| worktree.keeps_user_edits);
        let turns = turn_ranges(&later);
        match (keeps_turns, keeps_edits) {
            // One clause reads better than two: "keeps t5 to t12, your edits".
            (true, true) => vec![format!("keeps {turns}, your edits")],
            (true, false) => vec![format!("keeps {turns}")],
            (false, true) => vec!["keeps your edits".to_string()],
            (false, false) => Vec::new(),
        }
    }

    /// Whether the removal runs cleanly, and the files to fix when it does not.
    pub fn cleanliness(&self) -> String {
        match &self.blocked {
            Some(reason) => reason.clone(),
            None => "conflicts none".to_string(),
        }
    }

    pub fn can_remove(&self) -> bool {
        self.blocked.is_none()
    }

    /// What the dock's one action says: "Remove", or the reason it cannot.
    pub fn confirm_label(&self) -> &'static str {
        if self.can_remove() {
            "Remove"
        } else {
            "Can't undo cleanly"
        }
    }
}

impl UndoWorktreeOffer {
    /// "1 file in web +61 −40", or the changes with no count when no snapshot
    /// proves one.
    fn revert_clause(&self) -> String {
        let changes = match (self.added, self.removed) {
            (Some(added), Some(removed)) => format!(" +{added} −{removed}"),
            _ => String::new(),
        };
        match self.files {
            Some(0) => format!("nothing in {}", self.project),
            Some(files) => format!(
                "{} in {}{changes}",
                plural(files as usize, "file", "files"),
                self.project
            ),
            None => format!("changes in {} (counts unavailable){changes}", self.project),
        }
    }
}

/// "t5", "t5 to t12", "t5, t7 to t9": the turns a removal leaves in place, in
/// ascending order and without repeats.
pub fn turn_ranges(turns: &[u32]) -> String {
    let mut spans: Vec<(u32, u32)> = Vec::new();
    for turn in turns {
        match spans.last_mut() {
            Some((_, end)) if *end + 1 >= *turn => *end = (*end).max(*turn),
            _ => spans.push((*turn, *turn)),
        }
    }
    spans
        .into_iter()
        .map(|(start, end)| {
            if start == end {
                format!("t{start}")
            } else {
                format!("t{start} to t{end}")
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// What an undo just did. The paths stay here, in the app, for the note the
/// dock offers; the event log records counts and never a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoRemoval {
    pub turn: u32,
    pub undo_id: i64,
    pub worktrees: Vec<UndoWorktreeChange>,
}

impl UndoRemoval {
    pub fn from_outcome(outcome: UndoOutcome) -> Self {
        Self {
            turn: outcome.turn,
            undo_id: outcome.undo_id,
            worktrees: outcome.worktrees,
        }
    }
}

/// How many paths the note names before it counts the rest. A note is something
/// the user edits and sends, not a file list.
const NOTE_PATHS: usize = 3;

/// The note "Tell the agent" puts in the message field: what the removal wrote
/// back, in the words the user would use. It is text in the field, for the user
/// to edit and send; nothing here sends it, and the event log never sees it.
pub fn removal_note(removal: &UndoRemoval) -> String {
    let paths = removal_paths(removal);
    let turn = removal.turn;
    if paths.is_empty() {
        return format!("I removed turn {turn}'s changes.");
    }
    format!(
        "I removed turn {turn}'s changes to {}.",
        named_paths(&paths)
    )
}

/// Every path the removal wrote, named with its repository: two projects can
/// hold a file of the same name, and the agent reads the note without the
/// window's context.
fn removal_paths(removal: &UndoRemoval) -> Vec<String> {
    removal
        .worktrees
        .iter()
        .flat_map(|worktree| {
            worktree.paths.iter().map(|path| {
                if worktree.project_name.is_empty() {
                    path.clone()
                } else {
                    format!("{}/{path}", worktree.project_name)
                }
            })
        })
        .collect()
}

/// The first few paths, then how many the note leaves out.
fn named_paths(paths: &[String]) -> String {
    let shown = &paths[..paths.len().min(NOTE_PATHS)];
    let left = paths.len() - shown.len();
    let named = shown.join(", ");
    if left == 0 {
        named
    } else {
        format!("{named} and {}", plural(left, "more file", "more files"))
    }
}

/// Which undo a ⌘Z takes back: the id of the newest record of the session's
/// lane that is still applied, which is the record a restore names. The turns
/// carry their undo records as the store holds them, so a window that reloads
/// targets the same undo it would have before.
///
/// A restored record is never the target: once the newest undo is back, ⌘Z has
/// nothing to take back. It does not walk down the session's earlier undos.
pub fn undo_target(turns: &[TurnSummary]) -> Option<i64> {
    let newest = turns
        .iter()
        .filter_map(|turn| turn.undo.as_ref())
        .max_by_key(|undo| undo.id)?;
    (newest.state == UndoState::Applied).then_some(newest.id)
}

/// What ⌘Z does in the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RestoreKey {
    /// Take back the newest undo.
    Restore,
    /// The draft field's own edit history owns the key.
    PassOn,
}

/// What ⌘Z depends on. Named fields rather than two positional arguments, so
/// no caller can pass the focus where an emptiness goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestoreInput {
    /// The draft field has the focus.
    pub field_focused: bool,
    /// The draft holds neither text nor attachments.
    pub empty: bool,
}

/// ⌘Z is the app's while there is no draft to undo: the field is not focused,
/// or it is empty. A field holding a draft keeps its own edit history, which is
/// what ⌘Z means while writing.
pub fn restore_key(input: RestoreInput) -> RestoreKey {
    if input.field_focused && !input.empty {
        RestoreKey::PassOn
    } else {
        RestoreKey::Restore
    }
}

/// The dock above the composer. It is not a modal: the transcript and the
/// field stay usable while it waits, and Escape closes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UndoDock {
    /// The preview is on its way.
    Reading { turn: u32 },
    /// What removing the turn would do, waiting for Enter or Remove.
    Offer(UndoOffer),
    /// The removal is being written. Enter does nothing while it is.
    Removing { turn: u32 },
    /// The removal did not happen, and why.
    Refused { turn: u32, message: String },
    /// The turn's work is out. The turn says so itself now, and the dock keeps
    /// the record ⌘Z and [Restore] take until the next prompt is sent.
    Removed(UndoRemoval),
}

impl UndoDock {
    /// The one line the dock shows.
    pub fn label(&self) -> String {
        match self {
            Self::Reading { turn } => format!("Remove turn {turn} · reading what it changed"),
            Self::Removing { turn } => format!("Remove turn {turn} · removing its changes"),
            Self::Offer(offer) => offer.label(),
            Self::Refused { turn, message } => format!("Turn {turn} is still there · {message}"),
            // The two ways to answer a removal are named where it is reported,
            // so the dock teaches them without a menu.
            Self::Removed(removal) => format!(
                "Turn {} removed · \u{2318}Z restore · Tell the agent",
                removal.turn
            ),
        }
    }

    /// The offer waiting for a yes, when there is one.
    pub fn offer(&self) -> Option<&UndoOffer> {
        match self {
            Self::Offer(offer) => Some(offer),
            _ => None,
        }
    }

    /// Whether Enter would remove the turn.
    pub fn can_remove(&self) -> bool {
        self.offer().is_some_and(UndoOffer::can_remove)
    }

    /// Whether Escape can close it. A removal already being written cannot be
    /// called back, so its dock stays until the answer arrives; and the dock of
    /// a finished removal stays until the next prompt is actually sent, which
    /// is when the message it speaks about existed.
    pub fn cancelable(&self) -> bool {
        !matches!(self, Self::Removing { .. } | Self::Removed(_))
    }
}

#[cfg(test)]
mod tests {
    use panoptes_core::service::{
        TurnSummary, TurnUndoSummary, TurnWorktreeSummary, UndoPreview, UndoWorktreeChange,
        UndoWorktreePreview,
    };
    use panoptes_core::store::{Boundary, TurnOutcome, UndoKind};
    use proptest::prelude::*;

    use super::*;

    fn worktree(
        files: Option<u64>,
        added: Option<u64>,
        removed: Option<u64>,
    ) -> UndoWorktreePreview {
        UndoWorktreePreview {
            project_id: 1,
            project_name: "web".into(),
            files,
            added,
            removed,
            later_turns: Vec::new(),
            human_edits_kept: false,
            conflicts: Vec::new(),
            unavailable: None,
        }
    }

    fn preview(turn: u32, worktrees: Vec<UndoWorktreePreview>) -> UndoPreview {
        UndoPreview {
            lane_id: 7,
            turn,
            worktrees,
        }
    }

    fn summary(turn: u32, files: Option<u64>, undo: Option<TurnUndoSummary>) -> TurnSummary {
        TurnSummary {
            lane_id: 7,
            turn,
            message_id: Some(format!("u{turn}")),
            prompt_label: "do the thing".into(),
            outcome: Some(TurnOutcome::Done),
            started_at: 0,
            settled_at: Some(1),
            worktrees: vec![TurnWorktreeSummary {
                project_id: 1,
                project_name: "web".into(),
                boundary: Boundary::Exact,
                human_edits_before: false,
                files_changed: files,
                added: files,
                removed: Some(0),
                available: files.is_some(),
            }],
            undo,
        }
    }

    fn applied(id: i64) -> TurnUndoSummary {
        TurnUndoSummary {
            id,
            group_id: format!("undo:7:1:{id}"),
            kind: UndoKind::Undo,
            why: None,
            state: UndoState::Applied,
        }
    }

    #[test]
    fn a_settled_turn_with_a_checkpoint_offers_its_removal() {
        assert_eq!(
            turn_undo(true, SessionStatus::Done, Some(&summary(4, Some(2), None))),
            Some(TurnUndo::Offer { turn: 4 })
        );
        // A session that never ran is as free as one that finished.
        assert_eq!(
            turn_undo(true, SessionStatus::Idle, Some(&summary(4, Some(2), None))),
            Some(TurnUndo::Offer { turn: 4 })
        );
    }

    #[test]
    fn nothing_is_offered_with_the_flag_off() {
        assert_eq!(
            turn_undo(false, SessionStatus::Done, Some(&summary(4, Some(2), None))),
            None
        );
        assert_eq!(
            turn_undo(
                false,
                SessionStatus::Done,
                Some(&summary(4, Some(2), Some(applied(1))))
            ),
            None
        );
    }

    #[test]
    fn nothing_is_offered_while_the_lane_runs_or_waits() {
        for status in [SessionStatus::Running, SessionStatus::Waiting] {
            assert_eq!(
                turn_undo(true, status, Some(&summary(4, Some(2), None))),
                None,
                "{status:?}"
            );
        }
    }

    #[test]
    fn nothing_is_offered_for_an_unsettled_or_unavailable_turn() {
        let mut unsettled = summary(4, Some(2), None);
        unsettled.outcome = None;
        assert_eq!(turn_undo(true, SessionStatus::Done, Some(&unsettled)), None);

        // Missing evidence is not an empty diff: no snapshot, no offer.
        assert_eq!(
            turn_undo(true, SessionStatus::Done, Some(&summary(4, None, None))),
            None
        );
        // A turn that changed nothing has nothing to remove.
        assert_eq!(
            turn_undo(true, SessionStatus::Done, Some(&summary(4, Some(0), None))),
            None
        );
        assert_eq!(turn_undo(true, SessionStatus::Done, None), None);
    }

    #[test]
    fn an_undone_turn_dims_and_offers_its_restore_unless_a_run_is_going() {
        let undone = summary(4, Some(2), Some(applied(9)));
        assert_eq!(
            turn_undo(true, SessionStatus::Done, Some(&undone)),
            Some(TurnUndo::Undone {
                turn: 4,
                restore: Some(9)
            })
        );
        // The fact survives a run; the restore waits for it to end.
        assert_eq!(
            turn_undo(true, SessionStatus::Running, Some(&undone)),
            Some(TurnUndo::Undone {
                turn: 4,
                restore: None
            })
        );
        // A restored record leaves the turn offered again.
        let restored = summary(
            4,
            Some(2),
            Some(TurnUndoSummary {
                state: UndoState::Restored,
                ..applied(9)
            }),
        );
        assert_eq!(
            turn_undo(true, SessionStatus::Done, Some(&restored)),
            Some(TurnUndo::Offer { turn: 4 })
        );
    }

    #[test]
    fn the_turns_menu_offers_the_same_action_as_its_hover_row() {
        let offer = turn_menu(Some(&TurnUndo::Offer { turn: 4 }));
        assert_eq!(offer.len(), 1);
        assert!(matches!(
            &offer[0],
            MenuEntry::Item { id: "undo-turn", label, .. } if label == "Undo turn 4"
        ));
        let restore = turn_menu(Some(&TurnUndo::Undone {
            turn: 4,
            restore: Some(9),
        }));
        assert!(matches!(
            &restore[0],
            MenuEntry::Item { id: "restore-turn", label, .. } if label == "Restore turn 4"
        ));
        // A restore that waits for the run is no menu action yet.
        assert!(
            turn_menu(Some(&TurnUndo::Undone {
                turn: 4,
                restore: None
            }))
            .is_empty()
        );
        assert!(turn_menu(None).is_empty());
    }

    #[test]
    fn one_file_reads_as_one_file_and_many_as_many() {
        let one = UndoOffer::from_preview(&preview(4, vec![worktree(Some(1), Some(61), Some(40))]));
        assert_eq!(one.reverts(), "reverts 1 file in web +61 −40".to_string());
        assert_eq!(
            one.label(),
            "Remove turn 4 · reverts 1 file in web +61 −40 · conflicts none"
        );
        let many =
            UndoOffer::from_preview(&preview(4, vec![worktree(Some(12), Some(61), Some(40))]));
        assert_eq!(many.reverts(), "reverts 12 files in web +61 −40");
    }

    #[test]
    fn a_turn_across_two_repositories_names_both() {
        let offer = UndoOffer::from_preview(&preview(
            4,
            vec![
                worktree(Some(1), Some(61), Some(40)),
                UndoWorktreePreview {
                    project_id: 2,
                    project_name: "api".into(),
                    human_edits_kept: true,
                    later_turns: vec![5, 6],
                    ..worktree(Some(3), Some(3), Some(1))
                },
            ],
        ));
        assert_eq!(
            offer.reverts(),
            "reverts 1 file in web +61 −40, 3 files in api +3 −1"
        );
        assert_eq!(
            offer.keeps(),
            vec!["keeps t5 to t6, your edits".to_string()]
        );
        assert!(offer.can_remove());
        assert_eq!(offer.confirm_label(), "Remove");
    }

    #[test]
    fn missing_counts_are_named_as_missing_and_never_as_nothing() {
        let offer = UndoOffer::from_preview(&preview(4, vec![worktree(None, None, None)]));
        assert_eq!(
            offer.reverts(),
            "reverts changes in web (counts unavailable)"
        );
    }

    #[test]
    fn later_turns_read_as_ranges_and_the_users_edits_only_when_proven() {
        let mut quiet = worktree(Some(2), Some(4), Some(0));
        quiet.later_turns = vec![5, 6, 7, 9];
        let offer = UndoOffer::from_preview(&preview(4, vec![quiet]));
        assert_eq!(offer.keeps(), vec!["keeps t5 to t7, t9".to_string()]);

        // No edit is proven to survive, so the clause is not made.
        let offer = UndoOffer::from_preview(&preview(4, vec![worktree(Some(2), Some(4), Some(0))]));
        assert!(offer.keeps().is_empty());

        let mut edits = worktree(Some(2), Some(4), Some(0));
        edits.human_edits_kept = true;
        let offer = UndoOffer::from_preview(&preview(4, vec![edits]));
        assert_eq!(offer.keeps(), vec!["keeps your edits".to_string()]);
        assert_eq!(
            offer.label(),
            "Remove turn 4 · reverts 2 files in web +4 −0 · keeps your edits · conflicts none"
        );
    }

    #[test]
    fn a_conflict_blocks_the_removal_and_names_the_files() {
        let mut conflicting = worktree(Some(1), Some(2), Some(0));
        conflicting.conflicts = vec!["web/src/login.tsx".into(), "web/src/api.ts".into()];
        let offer = UndoOffer::from_preview(&preview(4, vec![conflicting]));
        assert!(!offer.can_remove());
        assert_eq!(offer.confirm_label(), "Can't undo cleanly");
        assert_eq!(
            offer.cleanliness(),
            "conflicts web/src/login.tsx, web/src/api.ts"
        );
    }

    #[test]
    fn a_missing_snapshot_blocks_the_removal_with_its_reason() {
        let mut gone = worktree(None, None, None);
        gone.unavailable = Some("The turn's after snapshot is missing".into());
        let offer = UndoOffer::from_preview(&preview(4, vec![gone]));
        assert!(!offer.can_remove());
        assert_eq!(
            offer.cleanliness(),
            "The turn's after snapshot is missing".to_string()
        );
    }

    #[test]
    fn the_dock_says_what_it_is_doing_and_keeps_the_record_of_what_it_did() {
        let reading = UndoDock::Reading { turn: 4 };
        assert_eq!(reading.label(), "Remove turn 4 · reading what it changed");
        assert!(!reading.can_remove());

        // A second Enter while the removal is written changes nothing.
        let removing = UndoDock::Removing { turn: 4 };
        assert_eq!(removing.label(), "Remove turn 4 · removing its changes");
        assert!(!removing.can_remove());
        assert!(!removing.cancelable());
        assert!(reading.cancelable());

        let offer = UndoOffer::from_preview(&preview(4, vec![worktree(Some(1), Some(2), Some(0))]));
        let dock = UndoDock::Offer(offer);
        assert!(dock.can_remove());
        assert_eq!(dock.offer().map(|offer| offer.turn), Some(4));

        let refused = UndoDock::Refused {
            turn: 4,
            message: "This lane's session is running".into(),
        };
        assert_eq!(
            refused.label(),
            "Turn 4 is still there · This lane's session is running"
        );

        let removed = UndoDock::Removed(removal(4, 11, vec![("web", "src/login.tsx")]));
        assert_eq!(
            removed.label(),
            "Turn 4 removed · \u{2318}Z restore · Tell the agent"
        );
        // The dock of a finished removal waits for the next prompt, which is
        // the one it would have been told about.
        assert!(!removed.cancelable());
    }

    /// A removal that wrote the given paths, worktree by worktree.
    fn removal(turn: u32, undo_id: i64, paths: Vec<(&str, &str)>) -> UndoRemoval {
        let mut worktrees: Vec<UndoWorktreeChange> = Vec::new();
        for (project, path) in paths {
            match worktrees
                .iter_mut()
                .find(|worktree| worktree.project_name == project)
            {
                Some(worktree) => worktree.paths.push(path.into()),
                None => worktrees.push(UndoWorktreeChange {
                    project_id: worktrees.len() as i64 + 1,
                    project_name: project.into(),
                    files: 1,
                    paths: vec![path.into()],
                }),
            }
        }
        for worktree in &mut worktrees {
            worktree.files = worktree.paths.len() as u64;
        }
        UndoRemoval {
            turn,
            undo_id,
            worktrees,
        }
    }

    #[test]
    fn the_note_names_what_the_removal_took_out() {
        assert_eq!(
            removal_note(&removal(4, 11, vec![("web", "src/login.tsx")])),
            "I removed turn 4's changes to web/src/login.tsx."
        );
        // Two repositories stay apart, so a file of the same name is not
        // mistaken for one path.
        assert_eq!(
            removal_note(&removal(
                7,
                12,
                vec![("web", "src/a.ts"), ("api", "src/a.ts")]
            )),
            "I removed turn 7's changes to web/src/a.ts, api/src/a.ts."
        );
        // A note is not a file list: it names three paths and counts the rest.
        assert_eq!(
            removal_note(&removal(
                4,
                11,
                vec![
                    ("web", "a.ts"),
                    ("web", "b.ts"),
                    ("web", "c.ts"),
                    ("web", "d.ts"),
                    ("web", "e.ts"),
                ]
            )),
            "I removed turn 4's changes to web/a.ts, web/b.ts, web/c.ts and 2 more files."
        );
        assert_eq!(
            removal_note(&removal(
                4,
                11,
                vec![
                    ("web", "a.ts"),
                    ("web", "b.ts"),
                    ("web", "c.ts"),
                    ("web", "d.ts")
                ]
            )),
            "I removed turn 4's changes to web/a.ts, web/b.ts, web/c.ts and 1 more file."
        );
        // A removal that wrote no path is still a turn to report.
        assert_eq!(
            removal_note(&removal(4, 11, Vec::new())),
            "I removed turn 4's changes."
        );
    }

    /// A turn summary carrying `undo`, or none.
    fn with_undo(turn: u32, undo: Option<(i64, UndoState)>) -> TurnSummary {
        let mut summary = summary(turn, Some(1), None);
        summary.undo = undo.map(|(id, state)| TurnUndoSummary {
            state,
            ..applied(id)
        });
        summary
    }

    #[test]
    fn the_key_restores_the_newest_undo_still_applied() {
        // A lane with no undo record has nothing to take back.
        assert_eq!(undo_target(&[with_undo(1, None), with_undo(2, None)]), None);

        let undone = [
            with_undo(1, None),
            with_undo(2, Some((11, UndoState::Applied))),
            with_undo(3, Some((12, UndoState::Applied))),
        ];
        assert_eq!(undo_target(&undone), Some(12), "the newest undo");

        // The newest record restored leaves nothing to take back: the key does
        // not walk down to the older undo.
        let restored = [
            with_undo(2, Some((11, UndoState::Applied))),
            with_undo(3, Some((12, UndoState::Restored))),
        ];
        assert_eq!(undo_target(&restored), None);

        // A turn undone twice reports the record in force, so the key targets
        // the group that is out now, never the one already put back.
        let again = [with_undo(2, Some((13, UndoState::Applied)))];
        assert_eq!(undo_target(&again), Some(13));
    }

    #[test]
    fn the_key_is_the_apps_only_while_there_is_no_draft_to_undo() {
        let key = |field_focused, empty| {
            restore_key(RestoreInput {
                field_focused,
                empty,
            })
        };
        // A draft being written keeps its own edit history.
        assert_eq!(key(true, false), RestoreKey::PassOn);
        // An empty field has no typing to undo.
        assert_eq!(key(true, true), RestoreKey::Restore);
        // A field that does not have the focus is not what ⌘Z is about.
        assert_eq!(key(false, false), RestoreKey::Restore);
        assert_eq!(key(false, true), RestoreKey::Restore);
    }

    proptest! {
        #![proptest_config(proptest::test_runner::Config::with_cases(64))]

        /// Any preview the service can answer gets an offer whose claims match
        /// it: the clause set follows the evidence, and a blocked offer is
        /// exactly one with an unavailable worktree or a named conflict.
        #[test]
        fn an_offer_claims_only_what_the_preview_proves(
            files in proptest::option::of(0u64..400),
            added in proptest::option::of(0u64..900),
            removed in proptest::option::of(0u64..900),
            edits in any::<bool>(),
            later in prop::collection::vec(1u32..30, 0..8),
            conflicts in prop::collection::vec("web/[a-z]{1,6}\\.ts", 0..3),
            unavailable in proptest::option::of("[A-Za-z ]{1,20}"),
        ) {
            let mut worktree = worktree(files, added, removed);
            worktree.human_edits_kept = edits;
            worktree.later_turns = later.clone();
            worktree.conflicts = conflicts.clone();
            worktree.unavailable = unavailable.clone();
            let offer = UndoOffer::from_preview(&preview(4, vec![worktree]));

            prop_assert_eq!(offer.can_remove(), unavailable.is_none() && conflicts.is_empty());
            // "Your edits" only when the preview proved some survive.
            prop_assert_eq!(
                offer.keeps().iter().any(|clause| clause.contains("your edits")),
                edits
            );
            // What blocks the removal is named: the missing evidence first,
            // as the service refuses on it before any merge, and the
            // conflicting files otherwise.
            match &unavailable {
                Some(reason) => prop_assert_eq!(offer.cleanliness(), reason.clone()),
                None => {
                    for path in &conflicts {
                        prop_assert!(offer.cleanliness().contains(path.as_str()));
                    }
                }
            }
            // A count no snapshot proves is said to be unavailable, never zero.
            if files.is_none() {
                prop_assert!(offer.reverts().contains("counts unavailable"));
            }
        }

        /// The ranges a removal leaves behind name exactly the turns the
        /// preview listed, once each and in order.
        #[test]
        fn the_ranges_name_exactly_the_turns_kept(turns in prop::collection::vec(1u32..60, 0..12)) {
            let mut sorted = turns.clone();
            sorted.sort_unstable();
            sorted.dedup();
            let label = turn_ranges(&sorted);
            let mut named: Vec<u32> = Vec::new();
            if !label.is_empty() {
                for span in label.split(", ") {
                    let (from, to) = match span.split_once(" to ") {
                        Some((from, to)) => (from, to),
                        None => (span, span),
                    };
                    let from: u32 = from.trim_start_matches('t').parse().unwrap();
                    let to: u32 = to.trim_start_matches('t').parse().unwrap();
                    prop_assert!(from <= to);
                    named.extend(from..=to);
                }
            }
            prop_assert_eq!(named, sorted);
        }

        /// Whatever the lane recorded, ⌘Z targets exactly the newest record and
        /// only while it is applied: never an older undo, never a restored one.
        #[test]
        fn the_key_targets_the_newest_record_in_force(
            records in prop::sample::subsequence((1i64..40).collect::<Vec<_>>(), 0..8).prop_flat_map(|ids| {
                let count = ids.len();
                prop::collection::vec(any::<bool>(), count).prop_map(move |applied| {
                    ids.iter().copied().zip(applied).collect::<Vec<_>>()
                })
            }),
        ) {
            let turns: Vec<TurnSummary> = records
                .iter()
                .enumerate()
                .map(|(index, (id, applied))| {
                    let state = if *applied { UndoState::Applied } else { UndoState::Restored };
                    with_undo(index as u32 + 1, Some((*id, state)))
                })
                .collect();
            let newest = records.iter().max_by_key(|(id, _)| *id);
            let expected = newest.filter(|(_, applied)| *applied).map(|(id, _)| *id);
            let target = undo_target(&turns);
            prop_assert_eq!(target, expected);
            if let Some(target) = target {
                let record = records.iter().find(|(id, _)| *id == target).unwrap();
                prop_assert!(record.1, "a restored record is never the target");
                prop_assert!(records.iter().all(|(id, _)| *id <= target));
            }
        }

        /// The note names the first paths the removal wrote, with their
        /// repository, and counts the rest: it can be read as what happened.
        #[test]
        fn the_note_names_what_it_reports(
            paths in prop::collection::vec("[a-z]{1,5}\\.ts", 0..7),
        ) {
            let removal = removal(
                4,
                11,
                paths.iter().map(|path| ("web", path.as_str())).collect(),
            );
            let note = removal_note(&removal);
            prop_assert!(note.starts_with("I removed turn 4's changes"));
            let named = paths.len().min(NOTE_PATHS);
            for path in paths.iter().take(named) {
                prop_assert!(note.contains(&format!("web/{path}")), "{note}");
            }
            // Only the named paths are in it; the rest are counted.
            prop_assert_eq!(note.matches("web/").count(), named, "{}", note);
            let left = paths.len() - named;
            if left == 0 {
                prop_assert!(!note.contains("more file"), "{note}");
            } else {
                let counted = plural(left, "more file", "more files");
                prop_assert!(note.contains(&format!("and {counted}")), "{note}");
            }
            prop_assert!(note.ends_with('.'));
        }

        /// ⌘Z belongs to the field exactly while a draft is being written.
        #[test]
        fn the_key_belongs_to_the_field_only_with_a_draft(focused in any::<bool>(), empty in any::<bool>()) {
            let key = restore_key(RestoreInput {
                field_focused: focused,
                empty,
            });
            prop_assert_eq!(key == RestoreKey::PassOn, focused && !empty);
        }
    }
}
