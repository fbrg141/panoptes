use super::*;
use crate::features::Feature;

#[test]
fn feature_rows_survive_reopening_and_keep_one_row_per_flag() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    assert!(store.stored_features().unwrap().is_empty());
    store.set_feature(Feature::TurnUndo.name(), true).unwrap();
    store
        .set_feature(Feature::ClaimChecks.name(), true)
        .unwrap();
    store
        .set_feature(Feature::ClaimChecks.name(), false)
        .unwrap();
    drop(store);

    let store = Store::open(dir.path()).unwrap();
    assert_eq!(
        store.stored_features().unwrap(),
        [
            ("claim_checks".to_string(), false),
            ("turn_undo".to_string(), true)
        ]
    );
    assert_eq!(count(&store, "features"), 2);

    // Turning every flag off leaves rows saying so; it never clears the table
    // a future build might read.
    store.set_feature(Feature::TurnUndo.name(), false).unwrap();
    assert_eq!(
        store.stored_features().unwrap(),
        [
            ("claim_checks".to_string(), false),
            ("turn_undo".to_string(), false)
        ]
    );
}

#[test]
fn a_name_that_is_not_a_flag_is_refused_instead_of_stored() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let error = store.set_feature("teleport", true).unwrap_err();
    assert!(error.to_string().contains("teleport"));
    assert!(store.stored_features().unwrap().is_empty());
    assert_eq!(count(&store, "features"), 0);
}
