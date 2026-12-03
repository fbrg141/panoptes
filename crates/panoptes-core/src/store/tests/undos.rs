use super::*;
use crate::store::undos::{NewUndo, undo_ref};
use crate::store::{UndoKind, UndoState};

fn fixture() -> (tempfile::TempDir, Store, Lane, i64) {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let lane = lane_in(&store);
    let session = store.add_session(lane.id, "pi").unwrap();
    (dir, store, lane, session.id)
}

fn next_turn(store: &Store, lane: &Lane, session: i64) -> u32 {
    store
        .create_turn(lane.id, session, None, "Prompt", false)
        .unwrap()
        .turn
}

fn record<'a>(lane: &Lane, turn: u32, pre_tree: &'a str, result_tree: &'a str) -> NewUndo<'a> {
    NewUndo {
        group_id: "group-one",
        lane_id: lane.id,
        turn,
        project_id: lane.project_id,
        kind: UndoKind::Undo,
        why: None,
        pre_tree,
        result_tree,
    }
}

#[test]
fn an_undo_record_keeps_its_trees_and_names_the_ref_that_holds_the_old_one() {
    let (dir, store, lane, session) = fixture();
    let turn = next_turn(&store, &lane, session);
    let pre = "a".repeat(40);
    let result = "b".repeat(40);

    let written = store
        .insert_undos(&[record(&lane, turn, &pre, &result)])
        .unwrap();
    assert_eq!(written.len(), 1);
    let undo = &written[0];
    assert_eq!(undo.group_id, "group-one");
    assert_eq!(
        (undo.lane_id, undo.turn, undo.project_id),
        (lane.id, turn, lane.project_id)
    );
    assert_eq!(undo.kind, UndoKind::Undo);
    assert_eq!(undo.why, None);
    assert_eq!(undo.pre_tree, pre);
    assert_eq!(undo.result_tree, result);
    assert_eq!(undo.pre_ref, undo_ref(&lane, undo.id));
    assert_eq!(
        undo.pre_ref,
        format!("refs/panoptes/lanes/fix-login/undo/{}", undo.id)
    );
    assert_eq!(undo.state, UndoState::Applied);
    assert!(undo.created_at > 0);
    assert_eq!(undo.restored_at, None);
    assert_eq!(store.undo(undo.id).unwrap(), *undo);
    assert_eq!(
        store.owned_undo_refs().unwrap(),
        std::slice::from_ref(&undo.pre_ref)
    );

    // The record is what a later Panoptes restores from, so it survives the
    // process that wrote it.
    drop(store);
    let store = Store::open(dir.path()).unwrap();
    assert_eq!(store.undo(undo.id).unwrap(), *undo);
}

#[test]
fn a_rewind_records_every_turn_it_put_back_in_one_group() {
    let (_dir, store, lane, session) = fixture();
    let first = next_turn(&store, &lane, session);
    let second = next_turn(&store, &lane, session);
    let other = another_lane_in(&store, &lane);
    let (pre_one, result_one) = ("a".repeat(40), "b".repeat(40));
    let (pre_two, result_two) = ("c".repeat(40), "d".repeat(40));

    let written = store
        .insert_undos(&[
            NewUndo {
                group_id: "rewind-one",
                kind: UndoKind::Rewind,
                why: Some("The parser was the wrong idea"),
                ..record(&lane, first, &pre_one, &result_one)
            },
            NewUndo {
                group_id: "rewind-one",
                kind: UndoKind::Rewind,
                why: Some("The parser was the wrong idea"),
                ..record(&lane, second, &pre_two, &result_two)
            },
        ])
        .unwrap();
    assert_eq!(written.len(), 2);
    assert_eq!(written[1].id, written[0].id + 1);
    assert!(written.iter().all(|undo| undo.group_id == "rewind-one"));
    assert_eq!(
        written[0].why.as_deref(),
        Some("The parser was the wrong idea")
    );
    assert_eq!(written[0].kind, UndoKind::Rewind);

    let listed = store.lane_undos(lane.id).unwrap();
    assert_eq!(listed, written);
    assert_eq!(
        listed.iter().map(|undo| undo.turn).collect::<Vec<_>>(),
        [first, second]
    );
    assert!(store.lane_undos(other.id).unwrap().is_empty());
    assert_eq!(count(&store, "turn_undos"), 2);

    // A reason that says nothing is stored as nothing, not as whitespace.
    let blank = store
        .insert_undos(&[NewUndo {
            group_id: "rewind-two",
            why: Some("   "),
            ..record(&lane, second, &pre_one, &result_one)
        }])
        .unwrap();
    assert_eq!(blank[0].why, None);
    assert_eq!(blank[0].kind, UndoKind::Undo);
}

#[test]
fn restoring_an_undo_records_when_and_is_refused_a_second_time() {
    let (_dir, store, lane, session) = fixture();
    let turn = next_turn(&store, &lane, session);
    let (pre, result) = ("a".repeat(40), "b".repeat(40));
    let undo = store
        .insert_undos(&[record(&lane, turn, &pre, &result)])
        .unwrap()
        .remove(0);

    store.mark_undo_restored(undo.id).unwrap();
    let restored = store.undo(undo.id).unwrap();
    assert_eq!(restored.state, UndoState::Restored);
    let restored_at = restored.restored_at.unwrap();
    assert!(restored_at >= restored.created_at);
    // The trees and the ref it names do not change when it is put back.
    assert_eq!(restored.pre_ref, undo.pre_ref);
    assert_eq!(restored.result_tree, undo.result_tree);

    let error = store.mark_undo_restored(undo.id).unwrap_err();
    assert!(
        error.to_string().contains("already been restored"),
        "{error}"
    );
    assert_eq!(store.undo(undo.id).unwrap(), restored);

    let error = store.mark_undo_restored(undo.id + 1).unwrap_err();
    assert!(error.to_string().contains("no longer exists"), "{error}");
}

#[test]
fn undo_records_written_together_share_one_lane_and_group() {
    let (_dir, store, lane, session) = fixture();
    let turn = next_turn(&store, &lane, session);
    let other = another_lane_in(&store, &lane);
    let (pre, result) = ("a".repeat(40), "b".repeat(40));

    let error = store
        .insert_undos(&[
            record(&lane, turn, &pre, &result),
            NewUndo {
                group_id: "group-two",
                ..record(&lane, turn, &pre, &result)
            },
        ])
        .unwrap_err();
    assert!(error.to_string().contains("share one group"), "{error}");

    let error = store
        .insert_undos(&[
            record(&lane, turn, &pre, &result),
            NewUndo {
                lane_id: other.id,
                ..record(&other, turn, &pre, &result)
            },
        ])
        .unwrap_err();
    assert!(error.to_string().contains("belong to one lane"), "{error}");

    let error = store.insert_undos(&[]).unwrap_err();
    assert!(error.to_string().contains("at least one turn"), "{error}");
    assert_eq!(count(&store, "turn_undos"), 0);
}

#[test]
fn deleting_a_lane_drops_its_undo_records() {
    let (_dir, store, lane, session) = fixture();
    let turn = next_turn(&store, &lane, session);
    let (pre, result) = ("a".repeat(40), "b".repeat(40));
    let undo = store
        .insert_undos(&[record(&lane, turn, &pre, &result)])
        .unwrap()
        .remove(0);

    store.delete_lane(lane.id).unwrap();
    assert!(store.undo(undo.id).is_err());
    assert!(store.lane_undos(lane.id).unwrap().is_empty());
    assert!(store.owned_undo_refs().unwrap().is_empty());
    assert_eq!(count(&store, "turn_undos"), 0);
}

#[test]
fn the_undo_table_refuses_rows_that_break_its_rules() {
    let (_dir, store, lane, session) = fixture();
    let turn = next_turn(&store, &lane, session);
    let columns = "INSERT INTO turn_undos (group_id, lane_id, turn, project_id, kind,
                     why, pre_tree, result_tree, pre_ref, state, created_at, restored_at)";
    let (lane_id, project_id) = (lane.id, lane.project_id);
    let bad = [
        format!(
            "{columns} VALUES ('', {lane_id}, {turn}, {project_id}, 'undo', NULL, 'a', 'b', 'r', 'applied', 0, NULL)"
        ),
        format!(
            "{columns} VALUES ('g', {lane_id}, {turn}, {project_id}, 'revert', NULL, 'a', 'b', 'r', 'applied', 0, NULL)"
        ),
        format!(
            "{columns} VALUES ('g', {lane_id}, {turn}, {project_id}, 'undo', '', 'a', 'b', 'r', 'applied', 0, NULL)"
        ),
        format!(
            "{columns} VALUES ('g', {lane_id}, {turn}, {project_id}, 'undo', NULL, '', 'b', 'r', 'applied', 0, NULL)"
        ),
        format!(
            "{columns} VALUES ('g', {lane_id}, {turn}, {project_id}, 'undo', NULL, 'a', '', 'r', 'applied', 0, NULL)"
        ),
        format!(
            "{columns} VALUES ('g', {lane_id}, {turn}, {project_id}, 'undo', NULL, 'a', 'b', '', 'applied', 0, NULL)"
        ),
        format!(
            "{columns} VALUES ('g', {lane_id}, {turn}, {project_id}, 'undo', NULL, 'a', 'b', 'r', 'pending', 0, NULL)"
        ),
        // A restored record always says when, and an applied one never does.
        format!(
            "{columns} VALUES ('g', {lane_id}, {turn}, {project_id}, 'undo', NULL, 'a', 'b', 'r', 'restored', 0, NULL)"
        ),
        format!(
            "{columns} VALUES ('g', {lane_id}, {turn}, {project_id}, 'undo', NULL, 'a', 'b', 'r', 'applied', 0, 5)"
        ),
        // A lane and a project that are not there are refused too.
        format!(
            "{columns} VALUES ('g', 9999, {turn}, {project_id}, 'undo', NULL, 'a', 'b', 'r', 'applied', 0, NULL)"
        ),
        format!(
            "{columns} VALUES ('g', {lane_id}, {turn}, 9999, 'undo', NULL, 'a', 'b', 'r', 'applied', 0, NULL)"
        ),
    ];
    for sql in bad {
        assert!(store.conn.execute(&sql, []).is_err(), "{sql}");
    }
    assert_eq!(count(&store, "turn_undos"), 0);
}
