//! The composer in a real, headless window, driven by keystrokes through
//! GPUI's own dispatch: the key handling these tests cover lives in the
//! order GPUI runs capture handlers, which no pure function can show.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::*;
use panoptes_harness::{ModelInfo, SessionSettings};

use panoptes_core::features::{Feature, FeatureFlag};
use panoptes_core::service::{TurnSummary, TurnUndoSummary, TurnWorktreeSummary, UndoPreview};
use panoptes_core::store::{Boundary, TurnOutcome, UndoKind, UndoState};

use super::Composer;
use crate::backend::Backend;
use crate::model::conversation::Conversation;
use crate::model::undo::{UndoDock, UndoOffer, UndoRemoval};
use crate::store::{AppStore, Startup};
use crate::ui::Ui;
use crate::views::picker::PickerEvent;

const KEY: &str = "pi:test";

fn model(id: &str, name: &str) -> ModelInfo {
    ModelInfo {
        id: id.into(),
        name: name.into(),
        provider: "test".into(),
        context_window: None,
        images: true,
    }
}

struct Fixture {
    composer: Entity<Composer>,
    store: Entity<AppStore>,
    cx: VisualTestContext,
    /// Models the model list chose, in order.
    chosen: Rc<RefCell<Vec<String>>>,
    _dir: tempfile::TempDir,
}

/// A composer for a session on model One of One and Two, with `draft`
/// typed in its focused field. `stalled` keeps every backend call waiting,
/// so the model list stays open on what the store already has.
fn composer(stalled: bool, busy: bool, draft: &str) -> Fixture {
    composer_docked(stalled, busy, draft, None)
}

/// The same composer, with the undo dock it opens on.
fn composer_docked(stalled: bool, busy: bool, draft: &str, dock: Option<UndoDock>) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let backend = Backend::for_tests(dir.path(), stalled);
    let mut app = TestAppContext::single();
    app.update(|cx| {
        gpui_kit::init(cx);
        crate::theme::init(cx, Some(false));
        super::init(cx);
    });
    let store = app.new(|cx| AppStore::new(backend, cx));
    store.update(&mut app, |store, _| {
        let state = &mut store.state;
        state.features = vec![FeatureFlag {
            name: Feature::TurnUndo.name(),
            label: Feature::TurnUndo.label(),
            detail: Feature::TurnUndo.detail(),
            enabled: dock.is_some(),
        }];
        if let Some(dock) = dock {
            state.undo_docks.insert(KEY.into(), dock);
        }
        state.settings.insert(
            KEY.into(),
            SessionSettings {
                model: Some(model("test/one", "One")),
                ..Default::default()
            },
        );
        state.models.insert(
            KEY.into(),
            vec![model("test/one", "One"), model("test/two", "Two")],
        );
        state.conversations.insert(
            KEY.into(),
            Conversation {
                busy,
                ..Default::default()
            },
        );
    });
    let ui = app.new(|_| Ui::default());
    let (composer, cx) = app.add_window_view(|window, cx| {
        Composer::new(KEY.into(), store.clone(), ui.clone(), window, cx)
    });
    let mut cx = cx.clone();
    let chosen = Rc::new(RefCell::new(Vec::new()));
    {
        let chosen = chosen.clone();
        let picker = composer.read_with(&cx, |c, _| c.model_picker.clone());
        cx.update(|_, cx| {
            cx.subscribe(&picker, move |_, event, _| {
                if let PickerEvent::Selected(id) = event {
                    chosen.borrow_mut().push(id.clone());
                }
            })
            .detach();
        });
    }
    composer.update_in(&mut cx, |c, window, cx| {
        let focus = c.input.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
    });
    cx.simulate_input(draft);
    cx.run_until_parked();
    Fixture {
        composer,
        store,
        cx,
        chosen,
        _dir: dir,
    }
}

impl Fixture {
    fn model_list_open(&mut self) -> bool {
        self.composer
            .read_with(&self.cx, |c, cx| c.model_picker.read(cx).is_open())
    }

    fn field_focused(&mut self) -> bool {
        self.composer.update_in(&mut self.cx, |c, window, cx| {
            c.input.read(cx).focus_handle(cx).is_focused(window)
        })
    }

    fn draft(&mut self) -> String {
        self.composer.read_with(&self.cx, |c, cx| c.text(cx))
    }

    fn dock(&mut self) -> Option<UndoDock> {
        self.store
            .read_with(&self.cx, |s, _| s.state.undo_docks.get(KEY).cloned())
    }

    /// The lane turns of the session, with `undo` recorded on turn 4, as the
    /// turn read answers after a removal.
    fn record_undo(&mut self, undo: Option<(i64, UndoState)>) {
        let summary = TurnSummary {
            lane_id: 7,
            turn: 4,
            message_id: Some("u4".into()),
            prompt_label: "fix the login".into(),
            outcome: Some(TurnOutcome::Done),
            started_at: 0,
            settled_at: Some(1),
            worktrees: vec![TurnWorktreeSummary {
                project_id: 1,
                project_name: "web".into(),
                boundary: Boundary::Exact,
                human_edits_before: false,
                files_changed: Some(1),
                added: Some(1),
                removed: Some(0),
                available: true,
            }],
            undo: undo.map(|(id, state)| TurnUndoSummary {
                id,
                group_id: format!("undo:7:4:{id}"),
                kind: UndoKind::Undo,
                why: None,
                state,
            }),
        };
        self.store.update(&mut self.cx, |store, _| {
            let checkpoints = store.state.turns.entry(KEY.into()).or_default();
            let generation = checkpoints.begin_refresh();
            assert!(checkpoints.apply_refresh(generation, &[summary]));
        });
    }

    fn messages(&mut self) -> usize {
        self.store.read_with(&self.cx, |s, _| {
            s.state
                .conversations
                .get(KEY)
                .map_or(0, |c| c.messages.len())
        })
    }

    fn press(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.cx.run_until_parked();
    }
}

/// The offer the dock of a two-file turn shows: clean, so Enter would remove
/// the turn.
fn offer() -> UndoDock {
    UndoDock::Offer(UndoOffer::from_preview(&UndoPreview {
        lane_id: 7,
        turn: 4,
        worktrees: vec![panoptes_core::service::UndoWorktreePreview {
            project_id: 1,
            project_name: "web".into(),
            files: Some(2),
            added: Some(9),
            removed: Some(1),
            later_turns: vec![5],
            human_edits_kept: true,
            conflicts: Vec::new(),
            unavailable: None,
        }],
    }))
}

#[::core::prelude::v1::test]
fn enter_in_the_model_list_chooses_the_model_and_keeps_the_draft() {
    let mut f = composer(true, false, "hello agent");
    f.cx.simulate_keystrokes("cmd-m");
    assert!(f.model_list_open(), "cmd-m opens the model list");
    assert!(!f.field_focused(), "the list's search has the focus");

    f.cx.simulate_keystrokes("down enter");
    assert_eq!(*f.chosen.borrow(), ["test/two"], "Enter chose Two");
    assert!(!f.model_list_open(), "choosing closes the list");
    assert_eq!(f.draft(), "hello agent", "the draft was not sent");
    assert!(f.field_focused(), "the caret is back in the field");
}

#[::core::prelude::v1::test]
fn escape_in_the_model_list_closes_it_and_leaves_the_run_alone() {
    let mut f = composer(true, true, "steer this");
    f.cx.simulate_keystrokes("cmd-m");
    assert!(f.model_list_open());

    // Were the composer's Escape to stop the run, it would stop the key
    // first, and the list would stay open.
    f.cx.simulate_keystrokes("escape");
    assert!(!f.model_list_open(), "Escape reached the list");
    assert!(f.field_focused(), "the caret is back in the field");
    assert_eq!(f.draft(), "steer this");
    assert!(f.chosen.borrow().is_empty(), "nothing was chosen");
}

#[::core::prelude::v1::test]
fn keys_in_the_field_still_work_after_the_list_closes() {
    let mut f = composer(true, false, "");
    f.cx.simulate_keystrokes("cmd-m escape");
    assert!(f.field_focused());
    f.cx.simulate_input("typed after");
    assert_eq!(f.draft(), "typed after", "the field takes typing again");
}

#[::core::prelude::v1::test]
fn a_failed_model_load_closes_the_list_and_returns_the_caret() {
    // No harness has this session open, so listing its models fails.
    let mut f = composer(false, false, "draft");
    f.cx.executor().allow_parking();
    f.cx.simulate_keystrokes("cmd-m");
    let deadline = Instant::now() + Duration::from_secs(10);
    while f.model_list_open() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
        f.cx.run_until_parked();
    }
    assert!(!f.model_list_open(), "the failed load closed the list");
    assert!(f.field_focused(), "the caret is back in the field");
    let error = f.store.read_with(&f.cx, |s, _| s.state.error.clone());
    assert!(error.is_some(), "the failure is in the error banner");
    f.cx.simulate_input(" more");
    assert_eq!(f.draft(), "draft more");
}

#[::core::prelude::v1::test]
fn enter_answers_the_undo_offer_instead_of_sending_the_draft() {
    let mut f = composer_docked(true, false, "hello agent", Some(offer()));
    f.press("enter");
    assert_eq!(
        f.dock(),
        Some(UndoDock::Removing { turn: 4 }),
        "Enter confirmed the removal"
    );
    assert_eq!(f.draft(), "hello agent", "the draft was not sent");
    let pending = f.store.read_with(&f.cx, |s, _| {
        s.state.conversations.get(KEY).map(|c| c.messages.len())
    });
    assert_eq!(pending, Some(0), "no prompt left for the agent");
    assert!(
        !f.store
            .read_with(&f.cx, |s, _| s.state.sending.contains(KEY)),
        "nothing was marked as sending"
    );
}

#[::core::prelude::v1::test]
fn escape_closes_the_undo_dock_before_it_reaches_the_model_list() {
    let mut f = composer_docked(true, false, "draft", Some(offer()));
    f.press("cmd-m");
    assert!(f.model_list_open(), "cmd-m opens the model list");

    f.press("escape");
    assert_eq!(f.dock(), None, "Escape closed the dock");
    assert!(f.model_list_open(), "the list kept the key it did not get");

    f.press("escape");
    assert!(!f.model_list_open(), "the next Escape reached the list");
}

#[::core::prelude::v1::test]
fn a_dock_below_its_flag_shows_nothing_and_takes_no_key() {
    // The flag is off, so the composer offers no dock even though a stale one
    // is still in the state.
    let mut f = composer(true, false, "draft");
    f.store.update(&mut f.cx, |store, _| {
        store
            .state
            .undo_docks
            .insert(KEY.into(), UndoDock::Reading { turn: 4 });
    });
    f.press("escape");
    assert_eq!(
        f.dock(),
        Some(UndoDock::Reading { turn: 4 }),
        "the composer did not answer for a dock it does not show"
    );
}

/// The dock a finished removal shows: turn 4 is out, and its record is the one
/// a restore or a note starts from.
fn removed() -> UndoDock {
    UndoDock::Removed(UndoRemoval {
        turn: 4,
        undo_id: 11,
        worktrees: vec![panoptes_core::service::UndoWorktreeChange {
            project_id: 1,
            project_name: "web".into(),
            files: 1,
            paths: vec!["src/login.tsx".into()],
        }],
    })
}

#[::core::prelude::v1::test]
fn the_key_puts_the_turn_back_while_the_field_is_empty() {
    let mut f = composer_docked(true, false, "", Some(removed()));
    f.record_undo(Some((11, UndoState::Applied)));

    f.press("cmd-z");

    assert_eq!(
        f.dock(),
        None,
        "the key restored the record the lane reports"
    );
    assert_eq!(f.draft(), "", "the field was empty and stays empty");
    assert_eq!(f.messages(), 0, "no prompt left for the agent");
}

#[::core::prelude::v1::test]
fn the_key_leaves_the_field_its_own_undo_while_a_draft_is_typed() {
    let mut f = composer_docked(true, false, "typed but not sent", Some(removed()));
    f.record_undo(Some((11, UndoState::Applied)));

    f.press("cmd-z");

    // The field took the key: its own undo took back the typing, which is what
    // ⌘Z means while writing, and the turn behind it stayed out.
    let draft = f.draft();
    assert_ne!(
        draft, "typed but not sent",
        "the field's own edit history answered the key"
    );
    assert!(
        "typed but not sent".starts_with(&draft),
        "only typing was taken back, not the turn: {draft:?}"
    );
    assert_eq!(f.dock(), Some(removed()), "the lane's undo was not taken");
    assert_eq!(f.messages(), 0, "no prompt left for the agent");
}

#[::core::prelude::v1::test]
fn the_key_leaves_a_draft_with_no_history_exactly_as_it_was() {
    // A draft that was put in the field rather than typed, as a failed send
    // restores it: the field has nothing to undo, and the key still must not
    // spend itself on the turn behind the draft.
    let mut f = composer_docked(true, false, "", Some(removed()));
    f.record_undo(Some((11, UndoState::Applied)));
    f.composer.update_in(&mut f.cx, |composer, window, cx| {
        composer.set_text("fix the login", "fix the login".len(), window, cx);
    });

    f.press("cmd-z");

    assert_eq!(
        f.draft(),
        "fix the login",
        "the draft is exactly what it was"
    );
    assert_eq!(f.dock(), Some(removed()), "the lane's undo was not taken");
    assert_eq!(f.messages(), 0, "no prompt left for the agent");
}

#[::core::prelude::v1::test]
fn the_key_takes_nothing_back_once_the_undo_is_restored() {
    let mut f = composer_docked(true, false, "", Some(removed()));
    f.record_undo(Some((11, UndoState::Restored)));

    f.press("cmd-z");

    assert_eq!(f.dock(), Some(removed()), "there was nothing to take back");
}

#[::core::prelude::v1::test]
fn the_key_does_nothing_with_its_flag_off() {
    // The flag is off, so no dock is drawn and the key is not the app's.
    let mut f = composer(true, false, "");
    f.store.update(&mut f.cx, |store, _| {
        store.state.undo_docks.insert(KEY.into(), removed());
    });
    f.record_undo(Some((11, UndoState::Applied)));

    f.press("cmd-z");

    assert_eq!(
        f.dock(),
        Some(removed()),
        "a dock below its flag is not drawn"
    );
}

#[::core::prelude::v1::test]
fn telling_the_agent_writes_the_note_and_sends_nothing() {
    let mut f = composer_docked(true, false, "", Some(removed()));

    f.composer.update_in(&mut f.cx, |composer, window, cx| {
        composer.tell_agent(window, cx)
    });

    assert_eq!(
        f.draft(),
        "I removed turn 4's changes to web/src/login.tsx.",
        "the note names what the removal took out"
    );
    assert!(f.field_focused(), "the caret is in the note, to edit it");
    assert!(
        !f.store
            .read_with(&f.cx, |s, _| s.state.sending.contains(KEY)),
        "nothing was marked as sending"
    );
    assert_eq!(f.messages(), 0, "the note was not sent to the agent");
    assert_eq!(
        f.dock(),
        Some(removed()),
        "the dock waits for the prompt that is actually sent"
    );
}

#[::core::prelude::v1::test]
fn a_prompt_that_never_reached_the_agent_leaves_the_removal_dock() {
    // No harness has this session open, so the send fails. The dock reports a
    // fact that is still true, and only a prompt the agent took hides it.
    let mut f = composer_docked(false, false, "hello agent", None);
    f.cx.executor().allow_parking();
    let deadline = Instant::now() + Duration::from_secs(10);
    while f
        .store
        .read_with(&f.cx, |s, _| s.state.startup != Startup::Ready)
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(10));
        f.cx.run_until_parked();
    }
    // The listing the app reads at startup keeps only the docks of the
    // sessions it holds, so the removal is made after it, as a real one is.
    f.store.update(&mut f.cx, |store, _| {
        store.state.undo_docks.insert(KEY.into(), removed());
    });

    f.press("enter");

    let deadline = Instant::now() + Duration::from_secs(10);
    while f
        .store
        .read_with(&f.cx, |s, _| s.state.sending.contains(KEY))
        && Instant::now() < deadline
    {
        std::thread::sleep(Duration::from_millis(10));
        f.cx.run_until_parked();
    }
    assert!(
        f.store.read_with(&f.cx, |s, _| s.state.error.is_some()),
        "the send failed"
    );
    assert_eq!(
        f.dock(),
        Some(removed()),
        "a prompt the agent never took left the dock in place"
    );
    assert_eq!(f.messages(), 0, "no prompt reached the agent");
    assert_eq!(f.draft(), "hello agent", "the draft came back to be sent");
}
