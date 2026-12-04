//! Feature flags as the UI sees them: the value every flag resolves to, and
//! the one way to switch a flag, so the store and the environment are read in
//! one place.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use super::error::err;
use super::{Service, ServiceResult};
use crate::features::{self, Feature, FeatureFlag};

impl Service {
    /// The flags in force: the environment this service was built with, then
    /// the row the user set in Labs, then the compiled default. A name this
    /// build does not know is reported once and ignored.
    pub async fn features(&self) -> ServiceResult<Vec<FeatureFlag>> {
        self.resolved_features().await
    }

    /// Whether one flag is on, resolved exactly as [`Service::features`]
    /// resolves it. A step that ships dark asks this before it reads a row or
    /// writes an object, so a flag that is off changes nothing.
    pub(super) async fn flag_enabled(&self, feature: Feature) -> ServiceResult<bool> {
        let flags = self.resolved_features().await?;
        Ok(flags
            .iter()
            .any(|flag| flag.name == feature.name() && flag.enabled))
    }

    async fn resolved_features(&self) -> ServiceResult<Vec<FeatureFlag>> {
        let stored = self
            .store
            .call(|store| store.stored_features())
            .await
            .map_err(err)?;
        let resolution = features::resolve(&features::parse_overrides(&self.features_env), &stored);
        report_unknown(&resolution.unknown);
        Ok(resolution.flags)
    }

    /// Switches one flag and answers with the flags in force. The answer is
    /// what the switch shows, so a flag the environment overrides stays where
    /// the environment put it while the row is saved for a later run.
    pub async fn set_feature(
        &self,
        name: String,
        enabled: bool,
    ) -> ServiceResult<Vec<FeatureFlag>> {
        let stored_name = name.clone();
        self.store
            .call(move |store| store.set_feature(&stored_name, enabled))
            .await
            .map_err(err)?;
        self.features().await
    }
}

/// The names this process already reported. Labs re-reads the flags each time
/// it opens, and a repeated warning about the same stale name adds nothing.
fn reported() -> &'static Mutex<HashSet<String>> {
    static REPORTED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    REPORTED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Reports the unknown names not reported before, in one line on stderr: an
/// unknown flag is a name to fix, never a reason to stop, and repeating it on
/// every read would only bury the rest of the log.
fn report_unknown(names: &[String]) {
    let mut seen = reported()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let unseen = first_unreported(&mut seen, names);
    if !unseen.is_empty() {
        eprintln!("Ignoring unknown feature flags: {}", unseen.join(", "));
    }
}

/// The names in `names` that `seen` did not hold yet, marking every one of
/// them as seen.
fn first_unreported(seen: &mut HashSet<String>, names: &[String]) -> Vec<String> {
    let mut unseen = Vec::new();
    for name in names {
        if seen.insert(name.clone()) {
            unseen.push(name.clone());
        }
    }
    unseen
}

#[cfg(test)]
mod tests {
    use super::first_unreported;
    use std::collections::HashSet;

    #[test]
    fn an_unknown_flag_name_is_reported_once_per_process() {
        let mut seen = HashSet::new();
        let names = ["nonsense".to_string(), "another".to_string()];
        assert_eq!(first_unreported(&mut seen, &names), names);
        assert!(first_unreported(&mut seen, &names).is_empty());
        assert_eq!(
            first_unreported(&mut seen, &["fresh".to_string()]),
            ["fresh"]
        );
    }
}
