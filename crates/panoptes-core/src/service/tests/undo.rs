use std::fs;
use std::path::PathBuf;

use panoptes_harness::{EventSink, HarnessEvent, PromptMode, PromptOutcome, SessionStatus};

use super::fake::*;
use crate::features::Feature;
use crate::git::ref_exists;
use crate::store::turns::TurnOutcome;
use crate::store::undos::{NewUndo, UndoKind, UndoState};
use crate::store::{Lane, NewLane, NewLaneWorktree};

/// A fixture with single-turn undo switched on, as the flag now ships.
fn undo_fixture() -> Fixture {
    fixture_with_features(FakeHarness::default(), Feature::TurnUndo.name())
}

/// The one line of an error a test checks, so the kind and the message are
/// proven together.
fn rejected(error: &crate::service::ServiceError, contains: &str) {
    assert_eq!(error.kind, crate::service::ErrorKind::Rejected, "{error:?}");
    assert!(error.message.contains(contains), "{error:?}");
}

/// Runs one turn of a lane's open session: the prompt, its start, whatever the
/// agent wrote, and the run settling. Waits for the turn to be recorded.
async fn run_turn(
    f: &Fixture,
    lane_id: i64,
    turn: u32,
    key: &str,
    sink: &EventSink,
    write: impl FnOnce(),
) {
    let mode = if turn == 1 {
        PromptMode::Start
    } else {
        PromptMode::FollowUp
    };
    assert_eq!(
        f.service
            .prompt(key, format!("Turn {turn}"), Vec::new(), mode)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    write();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_until_settled(f, lane_id, turn).await;
}

/// Waits until a turn is recorded and the lane's run no longer reads as
/// Running or Waiting.
///
/// The forwarder records a settled turn before it folds the run's status in,
/// and an undo reads that status to refuse mid-run. Waiting on the row alone
/// therefore lets a preview race the settle on a loaded machine.
async fn wait_until_settled(f: &Fixture, lane_id: i64, turn: u32) {
    for _ in 0..100 {
        settle().await;
        let recorded = f
            .service
            .store
            .lock()
            .turn(lane_id, turn)
            .is_ok_and(|row| row.outcome == Some(TurnOutcome::Done));
        let settled = !matches!(
            f.service.registry.lane_status(lane_id).await,
            Some(SessionStatus::Running | SessionStatus::Waiting)
        );
        if recorded && settled {
            return;
        }
    }
    panic!("turn {turn} did not settle");
}

/// A lane with its own open session, ready for turns.
async fn open_lane(f: &Fixture) -> (tempfile::TempDir, Lane, String, EventSink) {
    let (code, lane) = lane_of(f).await;
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    (code, lane, opened.key, sink)
}

fn worktree_path(lane: &Lane) -> PathBuf {
    PathBuf::from(&lane.worktrees[0].path)
}

/// Every event line in the fixture's log, in order.
fn logged(f: &Fixture) -> Vec<serde_json::Value> {
    let dir = f._dir.path().join("logs");
    let mut files: Vec<_> = std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    files
        .iter()
        .flat_map(|file| {
            std::fs::read_to_string(file)
                .unwrap()
                .lines()
                .map(|line| serde_json::from_str(line).unwrap())
                .collect::<Vec<_>>()
        })
        .collect()
}

#[tokio::test]
async fn undo_removes_one_turn_and_keeps_a_later_one() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    let head = git(&repo, &["rev-parse", "HEAD"]);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("first.txt"), "first\n").unwrap()
    })
    .await;
    run_turn(&f, lane.id, 2, &key, &sink, || {
        fs::write(repo.join("second.txt"), "second\n").unwrap()
    })
    .await;

    let preview = f.service.preview_undo(&key, 1).await.unwrap();
    assert_eq!((preview.lane_id, preview.turn), (lane.id, 1));
    assert!(preview.available());
    let worktree = &preview.worktrees[0];
    assert_eq!(worktree.project_name, "web");
    assert_eq!(
        (worktree.files, worktree.added, worktree.removed),
        (Some(1), Some(1), Some(0))
    );
    assert!(worktree.later_turns.is_empty());
    assert!(worktree.conflicts.is_empty());
    assert_eq!(worktree.unavailable, None);

    let outcome = f.service.undo_turn(&key, 1).await.unwrap();
    assert_eq!((outcome.lane_id, outcome.turn), (lane.id, 1));
    assert_eq!(outcome.worktrees.len(), 1);
    assert_eq!(outcome.worktrees[0].files, 1);
    assert_eq!(outcome.worktrees[0].paths, vec!["first.txt".to_string()]);
    assert!(!repo.join("first.txt").exists(), "the turn's file stayed");
    assert_eq!(
        fs::read_to_string(repo.join("second.txt")).unwrap(),
        "second\n",
        "the later turn was undone with it"
    );
    // The undo moved nothing the user's own history owns.
    assert_eq!(git(&repo, &["rev-parse", "HEAD"]), head);
    let row = f.service.store.lock().undo(outcome.undo_id).unwrap();
    assert_eq!(row.state, UndoState::Applied);
    assert_eq!((row.lane_id, row.turn), (lane.id, 1));
    assert!(ref_exists(&repo, &row.pre_ref).unwrap());
}

#[tokio::test]
async fn undo_keeps_the_users_edit_made_after_the_turn() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("agent.txt"), "agent\n").unwrap()
    })
    .await;
    fs::write(repo.join("note.txt"), "a thought\n").unwrap();

    let preview = f.service.preview_undo(&key, 1).await.unwrap();
    assert!(preview.worktrees[0].human_edits_kept);

    f.service.undo_turn(&key, 1).await.unwrap();

    assert!(!repo.join("agent.txt").exists());
    assert_eq!(
        fs::read_to_string(repo.join("note.txt")).unwrap(),
        "a thought\n",
        "the user's own file was lost"
    );
}

#[tokio::test]
async fn undo_then_restore_returns_the_exact_pre_undo_tree() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("agent.txt"), "agent\n").unwrap()
    })
    .await;
    let before_undo = crate::lanes::snapshot_tree(&repo, &lane).unwrap();

    let outcome = f.service.undo_turn(&key, 1).await.unwrap();
    let after_undo = crate::lanes::snapshot_tree(&repo, &lane).unwrap();
    assert_ne!(after_undo, before_undo);
    assert!(!repo.join("agent.txt").exists());

    f.service.restore_undo(outcome.undo_id).await.unwrap();

    assert_eq!(
        crate::lanes::snapshot_tree(&repo, &lane).unwrap(),
        before_undo,
        "the restore did not put the worktree back"
    );
    assert_eq!(
        fs::read_to_string(repo.join("agent.txt")).unwrap(),
        "agent\n"
    );
    assert_eq!(
        f.service.store.lock().undo(outcome.undo_id).unwrap().state,
        UndoState::Restored
    );
}

#[tokio::test]
async fn restore_keeps_what_was_written_after_the_undo() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("agent.txt"), "agent\n").unwrap()
    })
    .await;
    let outcome = f.service.undo_turn(&key, 1).await.unwrap();
    fs::write(repo.join("later.txt"), "after the undo\n").unwrap();

    f.service.restore_undo(outcome.undo_id).await.unwrap();

    assert!(repo.join("agent.txt").exists());
    assert_eq!(
        fs::read_to_string(repo.join("later.txt")).unwrap(),
        "after the undo\n",
        "the restore lost what was written after the undo"
    );
}

#[tokio::test]
async fn restoring_the_same_undo_twice_is_refused() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("agent.txt"), "agent\n").unwrap()
    })
    .await;
    let outcome = f.service.undo_turn(&key, 1).await.unwrap();
    f.service.restore_undo(outcome.undo_id).await.unwrap();

    let error = f
        .service
        .restore_undo(outcome.undo_id)
        .await
        .expect_err("a restored undo is not restored again");

    rejected(&error, "already been restored");
}

#[tokio::test]
async fn undo_is_refused_while_the_run_is_running_or_waiting() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(worktree_path(&lane).join("agent.txt"), "agent\n").unwrap()
    })
    .await;
    assert_eq!(
        f.service
            .prompt(&key, "Turn 2".into(), Vec::new(), PromptMode::FollowUp)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;

    let error = f
        .service
        .undo_turn(&key, 1)
        .await
        .expect_err("a run is going");
    rejected(&error, "running");

    sink.send(question("q1", None)).unwrap();
    settle().await;
    let error = f.service.preview_undo(&key, 1).await.expect_err("waiting");
    rejected(&error, "waiting");
}

#[tokio::test]
async fn undo_is_refused_with_its_flag_off_and_writes_nothing() {
    let f = fixture_with_features(FakeHarness::default(), "-turn_undo");
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("agent.txt"), "agent\n").unwrap()
    })
    .await;

    let error = f
        .service
        .preview_undo(&key, 1)
        .await
        .expect_err("the flag is off");
    rejected(&error, "turned off");
    let error = f
        .service
        .undo_turn(&key, 1)
        .await
        .expect_err("the flag is off");
    rejected(&error, "turned off");

    assert!(
        repo.join("agent.txt").exists(),
        "a switched-off undo wrote the worktree"
    );
    assert_eq!(
        f.service.store.lock().lane_undos(lane.id).unwrap().len(),
        0,
        "a switched-off undo recorded a row"
    );
}

#[tokio::test]
async fn a_turn_that_has_not_settled_is_refused() {
    let f = undo_fixture();
    let (_code, _lane, key, sink) = open_lane(&f).await;
    assert_eq!(
        f.service
            .prompt(&key, "Turn 1".into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;

    let error = f
        .service
        .undo_turn(&key, 1)
        .await
        .expect_err("the turn has not settled");

    rejected(&error, "has not settled");
}

#[tokio::test]
async fn a_turn_without_an_after_snapshot_is_unavailable_in_the_preview() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    assert_eq!(
        f.service
            .prompt(&key, "Turn 1".into(), Vec::new(), PromptMode::Start)
            .await
            .unwrap(),
        PromptOutcome::Started
    );
    sink.send(HarnessEvent::RunStarted).unwrap();
    settle().await;
    // The worktree goes away before the run settles, so the turn has no after
    // snapshot to compare with.
    fs::remove_dir_all(&repo).unwrap();
    sink.send(HarnessEvent::RunSettled { aborted: false })
        .unwrap();
    wait_until_settled(&f, lane.id, 1).await;

    let preview = f.service.preview_undo(&key, 1).await.unwrap();

    assert!(!preview.available());
    let worktree = &preview.worktrees[0];
    assert_eq!(worktree.files, None);
    assert_eq!(worktree.added, None);
    assert_eq!(worktree.removed, None);
    assert!(
        worktree
            .unavailable
            .as_deref()
            .is_some_and(|reason| reason.contains("after snapshot")),
        "{worktree:?}"
    );
    let error = f
        .service
        .undo_turn(&key, 1)
        .await
        .expect_err("nothing can be undone without a snapshot");
    rejected(&error, "after snapshot");
}

#[tokio::test]
async fn a_conflicting_undo_names_the_later_turn_and_writes_nothing() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    fs::write(repo.join("line.txt"), "one\ntwo\n").unwrap();
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("line.txt"), "from turn one\ntwo\n").unwrap()
    })
    .await;
    run_turn(&f, lane.id, 2, &key, &sink, || {
        fs::write(repo.join("line.txt"), "from turn two\ntwo\n").unwrap()
    })
    .await;

    let preview = f.service.preview_undo(&key, 1).await.unwrap();

    assert!(!preview.available());
    let worktree = &preview.worktrees[0];
    assert_eq!(worktree.conflicts, vec!["line.txt".to_string()]);
    assert_eq!(worktree.later_turns, vec![2]);
    let error = f
        .service
        .undo_turn(&key, 1)
        .await
        .expect_err("later work owns the same lines");
    rejected(&error, "line.txt");
    assert_eq!(
        fs::read_to_string(repo.join("line.txt")).unwrap(),
        "from turn two\ntwo\n",
        "a refused undo wrote the worktree"
    );
    // The log names the conflict by its count, never by its path.
    let conflicted = logged(&f)
        .into_iter()
        .find(|line| line["event"] == "undoConflicted")
        .expect("a conflicted undo is recorded");
    assert_eq!(conflicted["lane"], lane.id);
    assert_eq!(conflicted["turn"], 1);
    assert_eq!(conflicted["files"], 1);
    let text = serde_json::to_string(&logged(&f)).unwrap();
    assert!(!text.contains("line.txt"), "{text}");
}

#[tokio::test]
async fn an_undo_is_logged_with_counts_and_no_paths() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("secret-name.txt"), "agent\n").unwrap()
    })
    .await;

    let outcome = f.service.undo_turn(&key, 1).await.unwrap();
    let lines = logged(&f);
    let undone = lines
        .iter()
        .find(|line| line["event"] == "turnUndone")
        .expect("an undo is recorded");
    assert_eq!(undone["lane"], lane.id);
    assert_eq!(undone["turn"], 1);
    assert_eq!(undone["worktrees"], 1);
    assert_eq!(undone["files"], 1);
    let text = serde_json::to_string(&lines).unwrap();
    assert!(!text.contains("secret-name.txt"), "{text}");
    assert!(!text.contains("agent"), "{text}");

    f.service.restore_undo(outcome.undo_id).await.unwrap();
    let restored = logged(&f)
        .into_iter()
        .find(|line| line["event"] == "undoRestored")
        .expect("a restore is recorded");
    assert_eq!(restored["lane"], lane.id);
    assert_eq!(restored["id"], outcome.undo_id);
}

#[tokio::test]
async fn a_harness_conversation_cannot_be_undone() {
    let f = undo_fixture();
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

    let error = f
        .service
        .preview_undo("fake:s1", 1)
        .await
        .expect_err("a conversation outside a lane has no checkpoint");

    rejected(&error, "lane");
}

/// A lane over two repositories, with one open session in it. The service
/// creates single-repository lanes today, so the second worktree is written
/// straight to the store; the undo has to cover both either way.
async fn two_project_lane(
    f: &Fixture,
) -> (tempfile::TempDir, Lane, String, EventSink, PathBuf, PathBuf) {
    let code = tempfile::tempdir().unwrap();
    let root = std::fs::canonicalize(code.path()).unwrap();
    let mut repos = Vec::new();
    let mut projects = Vec::new();
    for name in ["web", "api"] {
        let repo = root.join(name);
        fs::create_dir_all(&repo).unwrap();
        git(&repo, &["init", "--quiet", "--initial-branch", "trunk"]);
        fs::write(repo.join(format!("{name}.txt")), "start\n").unwrap();
        git(&repo, &["add", "-A"]);
        git(&repo, &["commit", "--quiet", "-m", "start"]);
        projects.push(
            f.service
                .add_project(repo.to_string_lossy().into_owned())
                .await
                .unwrap(),
        );
        repos.push(repo);
    }
    let lane = f
        .service
        .store
        .lock()
        .add_lane(&NewLane {
            project_id: projects[0].id,
            name: "both".into(),
            task: "Change both".into(),
            branch: "panoptes/both".into(),
            worktrees: vec![
                NewLaneWorktree {
                    project_id: projects[0].id,
                    path: repos[0].to_string_lossy().into_owned(),
                    main_checkout: true,
                },
                NewLaneWorktree {
                    project_id: projects[1].id,
                    path: repos[1].to_string_lossy().into_owned(),
                    main_checkout: true,
                },
            ],
        })
        .unwrap();
    assert_eq!(lane.worktrees.len(), 2);
    let opened = f.service.create(lane.id, "fake").await.unwrap();
    let sink = f.harness.sinks.lock().unwrap()[0].clone();
    (
        code,
        lane,
        opened.key,
        sink,
        repos[0].clone(),
        repos[1].clone(),
    )
}

#[tokio::test]
async fn undo_of_a_multi_repository_turn_writes_every_worktree() {
    let f = undo_fixture();
    let (_code, lane, key, sink, web, api) = two_project_lane(&f).await;
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(web.join("web.txt"), "from the turn\n").unwrap();
        fs::write(api.join("api.txt"), "from the turn\n").unwrap();
    })
    .await;

    let preview = f.service.preview_undo(&key, 1).await.unwrap();
    assert!(preview.available());
    assert_eq!(preview.worktrees.len(), 2);

    let outcome = f.service.undo_turn(&key, 1).await.unwrap();

    assert_eq!(outcome.worktrees.len(), 2);
    // What each repository's undo wrote stays in the answer for the window to
    // name, while the log keeps counts.
    let names: Vec<&str> = outcome
        .worktrees
        .iter()
        .flat_map(|worktree| worktree.paths.iter().map(String::as_str))
        .collect();
    assert_eq!(names, vec!["web.txt", "api.txt"]);
    assert_eq!(fs::read_to_string(web.join("web.txt")).unwrap(), "start\n");
    assert_eq!(fs::read_to_string(api.join("api.txt")).unwrap(), "start\n");
    let rows = f.service.store.lock().lane_undos(lane.id).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row.group_id == rows[0].group_id));
    assert!(rows.iter().all(|row| row.state == UndoState::Applied));
    // The turn reports one undo for both repositories, named by the group's
    // first record, which is the one a restore takes.
    let turns = f.service.turns(&key).await.unwrap();
    let undo = turns[0].undo.as_ref().expect("both rows are one undo");
    assert_eq!((undo.id, undo.state), (rows[0].id, UndoState::Applied));
    // One restore takes the whole group back, in both repositories.
    f.service.restore_undo(outcome.undo_id).await.unwrap();
    assert_eq!(
        fs::read_to_string(web.join("web.txt")).unwrap(),
        "from the turn\n"
    );
    assert_eq!(
        fs::read_to_string(api.join("api.txt")).unwrap(),
        "from the turn\n"
    );
}

#[tokio::test]
async fn one_conflicting_worktree_stops_the_whole_multi_repository_undo() {
    let f = undo_fixture();
    let (_code, lane, key, sink, web, api) = two_project_lane(&f).await;
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(web.join("web.txt"), "from the turn\n").unwrap();
        fs::write(api.join("api.txt"), "from the turn\n").unwrap();
    })
    .await;
    // A later edit on the same line of one repository only.
    fs::write(web.join("web.txt"), "from the user\n").unwrap();

    let error = f
        .service
        .undo_turn(&key, 1)
        .await
        .expect_err("one worktree conflicts");

    rejected(&error, "web.txt");
    assert_eq!(
        fs::read_to_string(api.join("api.txt")).unwrap(),
        "from the turn\n",
        "a refused undo wrote the other repository"
    );
    assert!(
        f.service
            .store
            .lock()
            .lane_undos(lane.id)
            .unwrap()
            .is_empty(),
        "a refused undo recorded a row"
    );
}

#[tokio::test]
async fn a_restore_point_that_is_gone_is_refused() {
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("agent.txt"), "agent\n").unwrap()
    })
    .await;
    // A record whose restore point the repository does not hold, as an undo
    // interrupted before its ref was written leaves behind.
    let missing = "0".repeat(40);
    let now = crate::lanes::snapshot_tree(&repo, &lane).unwrap();
    let rows = f
        .service
        .store
        .lock()
        .insert_undos(&[NewUndo {
            group_id: "lost",
            lane_id: lane.id,
            turn: 1,
            project_id: lane.project_id,
            kind: UndoKind::Undo,
            why: None,
            pre_tree: &missing,
            result_tree: &now,
        }])
        .unwrap();

    let error = f
        .service
        .restore_undo(rows[0].id)
        .await
        .expect_err("the restore point is missing");

    rejected(&error, "restore point");
}

#[tokio::test]
async fn an_undo_after_a_restore_reports_its_own_record() {
    // The window picks the undo a ⌘Z takes from this read, so the read has to
    // name the group in force and never the one already put back.
    let f = undo_fixture();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("agent.txt"), "agent\n").unwrap()
    })
    .await;

    let first = f.service.undo_turn(&key, 1).await.unwrap();
    f.service.restore_undo(first.undo_id).await.unwrap();
    let second = f.service.undo_turn(&key, 1).await.unwrap();
    assert_ne!(
        second.undo_id, first.undo_id,
        "a second undo is its own record"
    );

    let turns = f.service.turns(&key).await.unwrap();
    let undo = turns[0].undo.as_ref().expect("the turn carries its undo");
    assert_eq!(
        (undo.id, undo.state),
        (second.undo_id, UndoState::Applied),
        "the turn reports the group that is out now"
    );
    // The first group stays in the store as the record of what happened.
    let rows = f.service.store.lock().lane_undos(lane.id).unwrap();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[0].state, UndoState::Restored);
    assert_eq!(rows[1].state, UndoState::Applied);
}

#[tokio::test]
async fn a_turns_undo_state_survives_a_reload_and_a_restore() {
    // The flag comes from the store here, so the same service can switch it
    // off again and the records stay readable.
    let f = fixture(FakeHarness::default());
    f.service
        .set_feature(Feature::TurnUndo.name().into(), true)
        .await
        .unwrap();
    let (_code, lane, key, sink) = open_lane(&f).await;
    let repo = worktree_path(&lane);
    run_turn(&f, lane.id, 1, &key, &sink, || {
        fs::write(repo.join("agent.txt"), "agent\n").unwrap()
    })
    .await;
    // A settled turn that nobody undid carries no undo record.
    assert_eq!(f.service.turns(&key).await.unwrap()[0].undo, None);

    let outcome = f.service.undo_turn(&key, 1).await.unwrap();
    let undone = f.service.turns(&key).await.unwrap();
    let undo = undone[0].undo.clone().expect("the turn carries its undo");
    assert_eq!(undo.id, outcome.undo_id);
    assert_eq!(
        (undo.kind, undo.state),
        (UndoKind::Undo, UndoState::Applied)
    );

    // A window that reloads reads the same state from the store, not from
    // anything the undo left in memory.
    f.service.close(&key).await;
    let reloaded = f.service.turns(&key).await.unwrap();
    let reloaded = reloaded[0].undo.as_ref().expect("the undo is durable");
    assert_eq!(
        (reloaded.id, reloaded.state),
        (outcome.undo_id, UndoState::Applied)
    );

    f.service.restore_undo(outcome.undo_id).await.unwrap();
    let restored = f.service.turns(&key).await.unwrap();
    assert_eq!(
        restored[0].undo.as_ref().map(|undo| undo.state),
        Some(UndoState::Restored)
    );

    // Records written while the flag was on stay readable when it is off;
    // only the action on them is refused.
    f.service
        .set_feature(Feature::TurnUndo.name().into(), false)
        .await
        .unwrap();
    let off = f.service.turns(&key).await.unwrap();
    assert_eq!(
        off[0].undo.as_ref().map(|undo| undo.state),
        Some(UndoState::Restored)
    );
    let error = f
        .service
        .restore_undo(outcome.undo_id)
        .await
        .expect_err("the flag is off");
    rejected(&error, "turned off");
}
