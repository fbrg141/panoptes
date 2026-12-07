use std::path::Path;
use std::sync::Arc;

use super::super::Service;
use crate::features::Feature;
use crate::store::Store;

/// A service over its own store in `dir`, with the flag overrides it is told
/// to have: the process environment would make these tests depend on the
/// shell that runs them.
fn service(dir: &Path, features_env: &str) -> Service {
    Service::with_features_env(
        Vec::new(),
        Store::open(dir).unwrap(),
        dir.join("lanes"),
        Arc::new(|_| {}),
        features_env.to_string(),
    )
}

fn enabled(flags: &[crate::features::FeatureFlag], feature: Feature) -> bool {
    flags
        .iter()
        .find(|flag| flag.name == feature.name())
        .expect("every flag is in the list")
        .enabled
}

#[tokio::test]
async fn a_switched_flag_persists_across_a_reopened_store() {
    let dir = tempfile::tempdir().unwrap();
    let flags = service(dir.path(), "").features().await.unwrap();
    assert_eq!(flags.len(), Feature::ALL.len());
    assert!(enabled(&flags, Feature::TurnUndo));
    assert!(!enabled(&flags, Feature::ClaimChecks));

    let flags = service(dir.path(), "")
        .set_feature(Feature::TurnUndo.name().into(), true)
        .await
        .unwrap();
    assert!(enabled(&flags, Feature::TurnUndo));
    assert!(!enabled(&flags, Feature::ClaimChecks));

    let flags = service(dir.path(), "").features().await.unwrap();
    assert!(enabled(&flags, Feature::TurnUndo));
    assert!(
        Store::open(dir.path())
            .unwrap()
            .stored_features()
            .unwrap()
            .contains(&(Feature::TurnUndo.name().to_string(), true))
    );
}

#[tokio::test]
async fn the_graduated_default_resolves_without_a_stored_row() {
    let dir = tempfile::tempdir().unwrap();
    let flags = service(dir.path(), "").features().await.unwrap();
    assert!(enabled(&flags, Feature::TurnUndo));
    assert!(
        Store::open(dir.path())
            .unwrap()
            .stored_features()
            .unwrap()
            .is_empty(),
        "graduation must not need a row to resolve on"
    );
}

#[tokio::test]
async fn the_environment_overrides_a_switched_flag_for_the_run_and_the_row_stays() {
    let dir = tempfile::tempdir().unwrap();
    let flags = service(dir.path(), "-turn_undo,+claim_checks")
        .set_feature(Feature::TurnUndo.name().into(), true)
        .await
        .unwrap();
    assert!(!enabled(&flags, Feature::TurnUndo));
    assert!(enabled(&flags, Feature::ClaimChecks));

    // The run without overrides sees what Labs saved: the environment never
    // reaches the row, and `turn_undo` now resolves on by default, so the row
    // itself is asserted rather than inferred from the flag.
    let flags = service(dir.path(), "").features().await.unwrap();
    assert!(enabled(&flags, Feature::TurnUndo));
    assert!(
        Store::open(dir.path())
            .unwrap()
            .stored_features()
            .unwrap()
            .contains(&(Feature::TurnUndo.name().to_string(), true))
    );
}

#[tokio::test]
async fn a_name_that_is_not_a_flag_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let error = service(dir.path(), "")
        .set_feature("teleport".into(), true)
        .await
        .unwrap_err();
    assert!(error.message.contains("teleport"));
    assert!(
        Store::open(dir.path())
            .unwrap()
            .stored_features()
            .unwrap()
            .is_empty()
    );
}
