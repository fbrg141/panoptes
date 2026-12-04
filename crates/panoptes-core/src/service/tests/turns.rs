use std::fs;
use std::path::{Path, PathBuf};

use panoptes_harness::{HarnessEvent, PromptMode, PromptOutcome, QueuedPrompt};

use crate::service::{SessionEvent, SessionUpdate};

use super::fake::*;
use crate::git::ref_exists;
use crate::store::UndoKind;
use crate::store::turns::{Boundary, Turn, TurnOutcome};
use crate::store::undos::NewUndo;

async fn wait_for_turn(f: &Fixture, lane_id: i64, turn: u32, ready: impl Fn(&Turn) -> bool) {
    for _ in 0..100 {
        settle().await;
        let current = f.service.store.lock().turn(lane_id, turn);
        if let Ok(current) = current
            && ready(&current)
        {
            return;
        }
    }
    panic!("turn {turn} did not reach the expected state");
}

async fn complete(f: &Fixture, lane_id: i64, turn: u32, key: &str, text: &str, repo: &Path) {
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    complete_on(f, lane_id, turn, key, text, repo, &sink).await;
}

/// The same, through a given session's event sink, so a test with two
/// sessions settles the turn of the lane it means.
async fn complete_on(
    f: &Fixture,
    lane_id: i64,
    turn: u32,
    key: &str,
    text: &str,
    repo: &Path,
    sink: &panoptes_harness::EventSink,
) {
    assert_eq!(
        f.service
            .prompt(key, text.into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    sink.send(HarnessEvent::RunStarted).unwrap();
    // A real run reports the prompt message it opened, which is the id the
    // transcript knows the turn by.
    sink.send(HarnessEvent::MessageStarted {
        message_id: format!("u{turn}"),
        role: panoptes_harness::Role::User,
    })
    .unwrap();
    settle().await;
    fs::write(repo.join(format!("agent-{turn}.txt")), "agent\n").unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(f, lane_id, turn, |turn| {
        turn.outcome == Some(TurnOutcome::Done)
    })
    .await;
}

#[tokio::test]
async fn an_immediate_turn_keeps_exact_before_and_after_trees() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    let index = fs::read(repo.join(".git/index")).unwrap();
    let stash = git(&repo, &["stash", "list"]);
    let config = git(&repo, &["config", "--local", "--list"]);

    assert_eq!(
        f.service
            .prompt(
                &opened.key,
                "Fix login\nmore detail".into(),
                Vec::new(),
                PromptMode::Start,
            )
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    let turn = f.service.store.lock().turn(lane.id, 1).unwrap();
    assert_eq!(turn.prompt, "Fix login");
    assert_eq!(turn.worktrees[0].boundary, Boundary::Exact);
    let before = turn.worktrees[0].before_tree.clone().unwrap();
    let before_ref = turn.worktrees[0].before_ref.clone();
    let after_ref = turn.worktrees[0].after_ref.clone();
    assert!(ref_exists(&repo, &before_ref).unwrap());

    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    fs::write(repo.join("agent.txt"), "agent\n").unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.outcome == Some(TurnOutcome::Done)
    })
    .await;

    let turn = f.service.store.lock().turn(lane.id, 1).unwrap();
    let after = turn.worktrees[0].after_tree.clone().unwrap();
    assert_ne!(before, after);
    assert!(!turn.worktrees[0].recovered);
    assert!(ref_exists(&repo, &after_ref).unwrap());
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head);
    assert_eq!(fs::read(repo.join(".git/index")).unwrap(), index);
    assert_eq!(git(&repo, &["stash", "list"]), stash);
    assert_eq!(git(&repo, &["config", "--local", "--list"]), config);
}

#[tokio::test]
async fn a_queued_turn_refreshes_its_boundary_on_run_started() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    assert_eq!(
        f.service
            .prompt(
                &opened.key,
                "queue".into(),
                Vec::new(),
                PromptMode::FollowUp,
            )
            .await
            .unwrap(),
        PromptOutcome::Queued
    );
    let queued = f.service.store.lock().turn(lane.id, 1).unwrap();
    assert!(queued.queued);
    assert_eq!(queued.worktrees[0].boundary, Boundary::Unavailable);

    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::QueueChanged {
        queued: vec![QueuedPrompt {
            id: "q1".into(),
            text: "queue".into(),
            mode: PromptMode::FollowUp,
        }],
    })
    .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.message_id.as_deref() == Some("q1")
    })
    .await;
    sink.send(HarnessEvent::RunStarted).unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.worktrees[0].boundary == Boundary::Observed
    })
    .await;
    fs::write(repo.join("agent.txt"), "agent\n").unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.outcome == Some(TurnOutcome::Done)
    })
    .await;
    let turn = f.service.store.lock().turn(lane.id, 1).unwrap();
    assert!(turn.worktrees[0].after_tree.is_some());
}

#[tokio::test]
async fn handled_steer_failed_raw_and_preview_prompts_create_no_turn() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let first = f.service.create(lane.id, "fake").await.unwrap();
    assert_eq!(
        f.service
            .prompt(&first.key, "handled".into(), Vec::new(), PromptMode::Start,)
            .await
            .unwrap(),
        PromptOutcome::Handled
    );
    assert!(f.service.store.lock().turn(lane.id, 1).is_err());
    assert_eq!(
        f.service
            .prompt(&first.key, "steer".into(), Vec::new(), PromptMode::Steer,)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    assert!(f.service.store.lock().turn(lane.id, 1).is_err());
    assert!(
        f.service
            .prompt(&first.key, "fail".into(), Vec::new(), PromptMode::Start,)
            .await
            .is_err()
    );
    assert!(f.service.store.lock().turn(lane.id, 1).is_err());

    f.service
        .open("fake", "fake:s1", "s1".into(), "/tmp".into())
        .await
        .unwrap();
    assert_eq!(
        f.service
            .prompt("fake:s1", "raw".into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    f.service.replace_lane_session(lane.id).await.unwrap();
    settle().await;
    f.service.preview(&first.key).await.unwrap();
    assert_eq!(
        f.service
            .prompt(&first.key, "preview".into(), Vec::new(), PromptMode::Start,)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    assert!(
        f.service
            .store
            .lock()
            .unfinished_turns()
            .unwrap()
            .is_empty()
    );
    assert!(f.service.store.lock().turn(lane.id, 1).is_err());
}

#[tokio::test]
async fn an_exited_run_settles_its_turn_as_failed() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    f.service
        .prompt(&opened.key, "Work".into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    sink.send(HarnessEvent::Exited {
        code: Some(7),
        stderr_tail: "crashed".into(),
    })
    .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.outcome == Some(TurnOutcome::Failed)
    })
    .await;
    let turn = f.service.store.lock().turn(lane.id, 1).unwrap();
    assert!(turn.worktrees[0].after_tree.is_some());
}

#[tokio::test]
async fn human_edits_between_turns_are_flagged() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    complete(&f, lane.id, 1, &opened.key, "First", &repo).await;
    fs::write(repo.join("human.txt"), "human\n").unwrap();
    assert_eq!(
        f.service
            .prompt(&opened.key, "Second".into(), Vec::new(), PromptMode::Start,)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    let second = f.service.store.lock().turn(lane.id, 2).unwrap();
    assert_eq!(second.worktrees[0].boundary, Boundary::Exact);
    assert!(second.worktrees[0].human_edits_before);
}

#[tokio::test]
async fn a_settled_run_leaves_a_queued_turn_alone() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    assert_eq!(
        f.service
            .prompt(
                &opened.key,
                "queue".into(),
                Vec::new(),
                PromptMode::FollowUp
            )
            .await
            .unwrap(),
        PromptOutcome::Queued
    );
    // A run that no turn belongs to settles nothing: the follow-up that never
    // started keeps its row, and is not given this run's after snapshot.
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    settle().await;
    let queued = f.service.store.lock().turn(lane.id, 1).unwrap();
    assert_eq!(queued.outcome, None);
    assert!(queued.worktrees[0].after_tree.is_none());
}

#[tokio::test]
async fn a_prompt_while_a_turn_runs_waits_instead_of_replacing_it() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    // Two prompts both answer Started before the first run settles, which a
    // lagging forwarder allows.
    for text in ["First", "Second"] {
        assert_eq!(
            f.service
                .prompt(&opened.key, text.into(), Vec::new(), PromptMode::Start)
                .await
                .unwrap(),
            PromptOutcome::Started
        );
    }
    fs::write(repo.join("agent-1.txt"), "agent\n").unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.outcome == Some(TurnOutcome::Done)
    })
    .await;
    // The second turn was not overwritten and runs when its own run starts,
    // where it takes its boundary: the one it held was from inside the first
    // turn's run.
    sink.send(HarnessEvent::RunStarted).unwrap();
    wait_for_turn(&f, lane.id, 2, |turn| {
        turn.worktrees[0].boundary == Boundary::Observed
    })
    .await;
    fs::write(repo.join("agent-2.txt"), "agent\n").unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(&f, lane.id, 2, |turn| {
        turn.outcome == Some(TurnOutcome::Done)
    })
    .await;
}

#[tokio::test]
async fn a_run_started_before_its_prompt_answered_keeps_the_exact_boundary() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    assert_eq!(
        f.service
            .prompt(&opened.key, "eager".into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    // The boundary was reserved before the prompt was sent, so it is exact
    // even though the run began before the answer came back.
    let turn = f.service.store.lock().turn(lane.id, 1).unwrap();
    assert_eq!(turn.worktrees[0].boundary, Boundary::Exact);
    fs::write(repo.join("agent.txt"), "agent\n").unwrap();
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.outcome == Some(TurnOutcome::Done)
    })
    .await;
}

#[tokio::test]
async fn a_queued_turn_is_parented_to_the_previous_after_snapshot() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    let sink = f.harness.sinks.lock().unwrap()[0].clone();

    assert_eq!(
        f.service
            .prompt(&opened.key, "First".into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    // Queued while the first turn is still running: at that moment the turn
    // ahead of it has no after tree at all.
    assert_eq!(
        f.service
            .prompt(
                &opened.key,
                "queue".into(),
                Vec::new(),
                PromptMode::FollowUp
            )
            .await
            .unwrap(),
        PromptOutcome::Queued
    );
    fs::write(repo.join("agent-1.txt"), "agent\n").unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.outcome == Some(TurnOutcome::Done)
    })
    .await;
    sink.send(HarnessEvent::RunStarted).unwrap();
    wait_for_turn(&f, lane.id, 2, |turn| {
        turn.worktrees[0].boundary == Boundary::Observed
    })
    .await;

    let turn = f.service.store.lock().turn(lane.id, 2).unwrap();
    let previous_after = f.service.store.lock().turn(lane.id, 1).unwrap().worktrees[0]
        .after_ref
        .clone();
    // The queued turn's before commit hangs off the turn it follows, not off
    // the one before that: its agent's edits are not counted as human ones.
    assert_eq!(
        git(
            &repo,
            &["rev-parse", &format!("{}^", turn.worktrees[0].before_ref)]
        ),
        git(&repo, &["rev-parse", &previous_after])
    );
    assert!(!turn.worktrees[0].human_edits_before);
}

#[tokio::test]
async fn a_turn_that_waited_is_parented_to_the_turn_it_follows() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    let sink = f.harness.sinks.lock().unwrap()[0].clone();

    assert_eq!(
        f.service
            .prompt(&opened.key, "First".into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    // Answered Started while the first turn is still running, so it waits and
    // its before snapshot is compared with the turn before last.
    assert_eq!(
        f.service
            .prompt(&opened.key, "Second".into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    fs::write(repo.join("agent-1.txt"), "agent\n").unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.outcome == Some(TurnOutcome::Done)
    })
    .await;
    sink.send(HarnessEvent::RunStarted).unwrap();
    wait_for_turn(&f, lane.id, 2, |turn| {
        turn.worktrees[0].boundary == Boundary::Observed
    })
    .await;

    let turn = f.service.store.lock().turn(lane.id, 2).unwrap();
    let previous_after = f.service.store.lock().turn(lane.id, 1).unwrap().worktrees[0]
        .after_ref
        .clone();
    // The waiting turn's snapshot is taken when its own run begins, so it hangs
    // off the turn it followed and the agent's own edits are not human edits.
    assert_eq!(
        git(
            &repo,
            &["rev-parse", &format!("{}^", turn.worktrees[0].before_ref)]
        ),
        git(&repo, &["rev-parse", &previous_after])
    );
    assert!(!turn.worktrees[0].human_edits_before);
}

#[tokio::test]
async fn queued_turns_are_matched_by_their_whole_prompt_not_their_first_line() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    for text in ["queue first", "queue second"] {
        assert_eq!(
            f.service
                .prompt(&opened.key, text.into(), Vec::new(), PromptMode::FollowUp)
                .await
                .unwrap(),
            PromptOutcome::Queued
        );
    }
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::QueueChanged {
        queued: vec![
            QueuedPrompt {
                id: "q1".into(),
                text: "queue first".into(),
                mode: PromptMode::FollowUp,
            },
            QueuedPrompt {
                id: "q2".into(),
                text: "queue second".into(),
                mode: PromptMode::FollowUp,
            },
        ],
    })
    .unwrap();
    // Both share the label "queue"; each still gets its own prompt id.
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.message_id.as_deref() == Some("q1")
    })
    .await;
    wait_for_turn(&f, lane.id, 2, |turn| {
        turn.message_id.as_deref() == Some("q2")
    })
    .await;
}

#[tokio::test]
async fn identical_prompts_queued_apart_keep_their_own_ids() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    let queued = |id: &str| QueuedPrompt {
        id: id.into(),
        text: "queue the fix".into(),
        mode: PromptMode::FollowUp,
    };
    let follow_up = || {
        f.service.prompt(
            &opened.key,
            "queue the fix".into(),
            Vec::new(),
            PromptMode::FollowUp,
        )
    };
    assert_eq!(follow_up().await.unwrap(), PromptOutcome::Queued);
    sink.send(HarnessEvent::QueueChanged {
        queued: vec![queued("q1")],
    })
    .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.message_id.as_deref() == Some("q1")
    })
    .await;
    // The queue lists every prompt still waiting, the first one included. Its
    // id is already taken, so the same text must not hand it to the second.
    assert_eq!(follow_up().await.unwrap(), PromptOutcome::Queued);
    sink.send(HarnessEvent::QueueChanged {
        queued: vec![queued("q1"), queued("q2")],
    })
    .unwrap();
    wait_for_turn(&f, lane.id, 2, |turn| {
        turn.message_id.as_deref() == Some("q2")
    })
    .await;
    let first = f.service.store.lock().turn(lane.id, 1).unwrap();
    assert_eq!(first.message_id.as_deref(), Some("q1"));
}

#[tokio::test]
async fn closing_a_session_settles_the_turn_it_held() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    f.service
        .prompt(&opened.key, "Work".into(), Vec::new(), PromptMode::Start)
        .await
        .unwrap();
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    f.service.close(&opened.key).await;
    let turn = f.service.store.lock().turn(lane.id, 1).unwrap();
    // Settled where it stopped, rather than at the next launch, when later
    // work would be credited to it.
    assert_eq!(turn.outcome, Some(TurnOutcome::Stopped));
    assert!(turn.worktrees[0].after_tree.is_some());
    assert!(
        f.service
            .store
            .lock()
            .unfinished_turns()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn startup_cleans_orphan_refs_in_every_lane_of_a_repository() {
    let f = fixture(FakeHarness::default());
    let (_code, a, b, _sink) = two_lanes(&f).await;
    let repo = PathBuf::from(&a.worktrees[0].path);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    let orphans: Vec<String> = [&a, &b]
        .into_iter()
        .map(|lane| format!("refs/panoptes/lanes/{}/turns/orphan", lane.name))
        .collect();
    for orphan in &orphans {
        git(&repo, &["update-ref", orphan, &head]);
    }
    f.service.reconcile_turns().await.unwrap();
    for orphan in &orphans {
        assert!(!ref_exists(&repo, orphan).unwrap(), "{orphan} survived");
    }
}

#[tokio::test]
async fn startup_keeps_undo_refs_a_record_owns_and_removes_the_rest() {
    let f = fixture(FakeHarness::default());
    let (_code, a, b, _sink) = two_lanes(&f).await;
    let repo = PathBuf::from(&a.worktrees[0].path);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    let pre_tree = "a".repeat(40);
    let kept = f
        .service
        .store
        .lock()
        .insert_undos(&[NewUndo {
            group_id: "group-one",
            lane_id: a.id,
            turn: 1,
            project_id: a.worktrees[0].project_id,
            kind: UndoKind::Undo,
            why: None,
            pre_tree: &pre_tree,
            result_tree: &pre_tree,
        }])
        .unwrap()
        .remove(0)
        .pre_ref;
    let orphans = [
        format!("refs/panoptes/lanes/{}/undo/2", a.name),
        format!("refs/panoptes/lanes/{}/undo/1", b.name),
    ];
    for reference in std::iter::once(&kept).chain(orphans.iter()) {
        git(&repo, &["update-ref", reference, &head]);
    }

    f.service.reconcile_turns().await.unwrap();

    assert!(ref_exists(&repo, &kept).unwrap(), "{kept} was removed");
    for orphan in &orphans {
        assert!(!ref_exists(&repo, orphan).unwrap(), "{orphan} survived");
    }
}

#[tokio::test]
async fn startup_reconciles_an_interrupted_turn_and_removes_orphan_refs() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    f.service
        .prompt(
            &opened.key,
            "Interrupted".into(),
            Vec::new(),
            PromptMode::Start,
        )
        .await
        .unwrap();
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::RunStarted).unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.worktrees[0].boundary == Boundary::Exact
    })
    .await;
    let orphan = format!("refs/panoptes/lanes/{}/turns/orphan", lane.name);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    git(&repo, &["update-ref", &orphan, &head]);
    assert!(ref_exists(&repo, &orphan).unwrap());

    f.service.reconcile_turns().await.unwrap();
    let turn = f.service.store.lock().turn(lane.id, 1).unwrap();
    assert_eq!(turn.outcome, Some(TurnOutcome::Stopped));
    assert!(turn.worktrees[0].after_tree.is_some());
    assert!(turn.worktrees[0].recovered);
    assert!(!ref_exists(&repo, &orphan).unwrap());
    assert!(
        f.service
            .store
            .lock()
            .unfinished_turns()
            .unwrap()
            .is_empty()
    );
}

#[tokio::test]
async fn two_prompts_in_a_lane_give_two_summaries_with_their_counts() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    complete(&f, lane.id, 1, &opened.key, "Fix login", &repo).await;
    complete(&f, lane.id, 2, &opened.key, "Add tests", &repo).await;

    let turns = f.service.turns(&opened.key).await.unwrap();
    assert_eq!(
        turns
            .iter()
            .map(|turn| (turn.lane_id, turn.turn, turn.message_id.as_deref()))
            .collect::<Vec<_>>(),
        vec![(lane.id, 1, Some("u1")), (lane.id, 2, Some("u2"))]
    );
    let first = &turns[0];
    assert_eq!(first.prompt_label, "Fix login");
    assert_eq!(first.outcome, Some(TurnOutcome::Done));
    assert!(
        first
            .settled_at
            .is_some_and(|settled| settled >= first.started_at)
    );
    assert_eq!(first.worktrees.len(), 1);
    let worktree = &first.worktrees[0];
    assert_eq!(worktree.project_id, lane.worktrees[0].project_id);
    assert_eq!(worktree.project_name, "web");
    assert_eq!(worktree.boundary, Boundary::Exact);
    assert!(!worktree.human_edits_before);
    assert!(worktree.available);
    assert_eq!(
        (worktree.files_changed, worktree.added, worktree.removed),
        (Some(1), Some(1), Some(0))
    );
    // The second turn counts its own work, not the first turn's file.
    let second = &turns[1].worktrees[0];
    assert_eq!(second.boundary, Boundary::Exact);
    assert_eq!(
        (second.files_changed, second.added, second.removed),
        (Some(1), Some(1), Some(0))
    );
}

#[tokio::test]
async fn a_turn_with_a_missing_snapshot_is_unavailable_not_zero_counts() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let worktree = PathBuf::from(&lane.worktrees[0].path);
    assert_eq!(
        f.service
            .prompt(&opened.key, "Work".into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    // The worktree goes away before the run settles, so there is no after
    // snapshot to measure and the turn settles with the reason.
    fs::remove_dir_all(&worktree).unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(&f, lane.id, 1, |turn| {
        turn.outcome == Some(TurnOutcome::Done)
    })
    .await;
    let row = f.service.store.lock().turn(lane.id, 1).unwrap();
    assert!(row.worktrees[0].after_tree.is_none());
    assert!(row.worktrees[0].after_error.is_some());

    let turns = f.service.turns(&opened.key).await.unwrap();
    let worktree = &turns[0].worktrees[0];
    // Evidence that is missing is shown as missing, never as a turn that
    // changed nothing.
    assert!(!worktree.available);
    assert_eq!(worktree.files_changed, None);
    assert_eq!(worktree.added, None);
    assert_eq!(worktree.removed, None);
    assert_eq!(worktree.boundary, Boundary::Exact);
}

#[tokio::test]
async fn a_harness_conversation_has_no_turns() {
    let f = fixture(FakeHarness::default());
    let sink = open_s1(&f).await;
    assert_eq!(
        f.service
            .prompt("fake:s1", "Work".into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    // No lane means no checkpoint, and asking is not an error.
    assert!(f.service.turns("fake:s1").await.unwrap().is_empty());
}

#[tokio::test]
async fn turn_counts_are_kept_per_lane_and_turn() {
    let f = fixture(FakeHarness::default());
    let code = tempfile::tempdir().unwrap();
    let repo = std::fs::canonicalize(code.path()).unwrap().join("web");
    std::fs::create_dir_all(&repo).unwrap();
    git(&repo, &["init", "--quiet", "--initial-branch", "trunk"]);
    git(
        &repo,
        &["commit", "--quiet", "--allow-empty", "-m", "start"],
    );
    let project = f
        .service
        .add_project(repo.to_string_lossy().into_owned())
        .await
        .unwrap();
    let a = f
        .service
        .create_lane(project.id, "One".into(), false)
        .await
        .unwrap();
    let b = f
        .service
        .create_lane(project.id, "Two".into(), false)
        .await
        .unwrap();
    let opened_a = f.service.create(a.id, "fake").await.unwrap();
    let opened_b = f.service.create(b.id, "fake").await.unwrap();
    let sink_a = f.harness.sinks.lock().unwrap()[0].clone();
    let sink_b = f.harness.sinks.lock().unwrap()[1].clone();

    complete_on(
        &f,
        a.id,
        1,
        &opened_a.key,
        "One file",
        &PathBuf::from(&a.worktrees[0].path),
        &sink_a,
    )
    .await;
    // The other lane's turn 1 changes two files with three lines between
    // them, so a count remembered under the wrong lane would show.
    let worktree_b = PathBuf::from(&b.worktrees[0].path);
    assert_eq!(
        f.service
            .prompt(
                &opened_b.key,
                "Two files".into(),
                Vec::new(),
                PromptMode::Start
            )
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    sink_b.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    fs::write(worktree_b.join("one.txt"), "one\ntwo\n").unwrap();
    fs::write(worktree_b.join("two.txt"), "three\n").unwrap();
    sink_b
        .send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_for_turn(&f, b.id, 1, |turn| turn.outcome == Some(TurnOutcome::Done)).await;

    let lanes = f.service.turns(&opened_a.key).await.unwrap();
    let first = &lanes[0].worktrees[0];
    assert_eq!(
        (first.files_changed, first.added, first.removed),
        (Some(1), Some(1), Some(0))
    );
    let other = f.service.turns(&opened_b.key).await.unwrap();
    let second = &other[0].worktrees[0];
    assert_eq!(
        (second.files_changed, second.added, second.removed),
        (Some(2), Some(3), Some(0))
    );
    // Asked again, each lane keeps its own answer.
    assert_eq!(f.service.turns(&opened_a.key).await.unwrap(), lanes);
    assert_eq!(f.service.turns(&opened_b.key).await.unwrap(), other);
}

#[tokio::test]
async fn a_turn_is_readable_the_moment_its_run_settles() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    assert_eq!(
        f.service
            .prompt(
                &opened.key,
                "Fix login".into(),
                Vec::new(),
                PromptMode::Start
            )
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    fs::write(repo.join("agent.txt"), "agent\n").unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    // A window reads the lane's turns as soon as it sees the run settle, so
    // the after snapshot and its counts are already there. Reading them a
    // moment later would hide the race this asserts against.
    wait_for_event(&f, "the run settling", |event| {
        matches!(
            event.event,
            SessionUpdate::Harness(HarnessEvent::RunSettled { .. })
        )
    })
    .await;
    let turns = f.service.turns(&opened.key).await.unwrap();

    assert_eq!(turns.len(), 1);
    let worktree = &turns[0].worktrees[0];
    assert!(worktree.available, "the settled turn had no snapshots yet");
    assert_eq!(
        (worktree.files_changed, worktree.added, worktree.removed),
        (Some(1), Some(1), Some(0))
    );
}

/// The one event that tells a window the run settled.
fn is_run_settled(event: &SessionEvent) -> bool {
    matches!(
        event.event,
        SessionUpdate::Harness(HarnessEvent::RunSettled { .. })
    )
}

/// Lets the thread that holds the store go, whether the test finishes or
/// fails: a failed assertion must report itself instead of leaving a blocking
/// task waiting for a lock no one releases.
struct Release(std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.store(true, std::sync::atomic::Ordering::SeqCst);
    }
}

/// Whether a window has already been told the run settled.
fn heard_run_settled(f: &Fixture) -> bool {
    f.events.lock().unwrap().iter().any(is_run_settled)
}

#[tokio::test]
async fn the_window_hears_a_run_settle_only_once_its_turn_is_recorded() {
    let f = fixture(FakeHarness::default());
    let (_code, lane) = lane_of(&f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let repo = PathBuf::from(&lane.worktrees[0].path);
    assert_eq!(
        f.service
            .prompt(
                &opened.key,
                "Fix login".into(),
                Vec::new(),
                PromptMode::Start
            )
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    fs::write(repo.join("agent.txt"), "agent\n").unwrap();

    // Another thread holds the store, so the turn cannot be recorded yet.
    let store = f.service.store.clone();
    let released = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let (locked, acquired) = std::sync::mpsc::channel();
    let holder = {
        let released = released.clone();
        std::thread::spawn(move || {
            let guard = store.lock();
            locked.send(()).expect("the test is waiting");
            while !released.load(std::sync::atomic::Ordering::SeqCst) {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            drop(guard);
        })
    };
    acquired.recv().expect("the holder takes the store");
    let release = Release(released.clone());
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    // A window reading the turn the moment it hears the run settle would find
    // no after snapshot and report a checkpoint that cannot be undone.
    for _ in 0..20 {
        settle().await;
        assert!(
            !heard_run_settled(&f),
            "the window heard the run settle before the turn was recorded"
        );
    }
    drop(release);
    holder.join().expect("the holder lets go");
    wait_for_event(&f, "the run settling", is_run_settled).await;

    let turns = f.service.turns(&opened.key).await.unwrap();
    assert_eq!(turns.len(), 1);
    assert!(turns[0].worktrees[0].available);
}
