//! Feature flags: a half-finished step ships dark and is switched on when it
//! is done. A flag that is off changes nothing, so a step can land early
//! without altering what the app does. A graduated step keeps its name, row
//! and switch; only its compiled default changes.
//!
//! A flag resolves from three places, first match wins: the environment
//! ([`ENV`], so a run can be tried without opening Labs), the row the user set
//! in Labs, and the compiled default. A name that is not a flag is ignored and
//! reported once; a stale name in a shell profile must never stop the app.

use std::collections::BTreeMap;

use serde::Serialize;

/// The environment variable that overrides flags for one run: a comma
/// separated list in which a bare name means on, `+name` means on and
/// `-name` means off.
pub const ENV: &str = "PANOPTES_FEATURES";

/// A step of the revamp that can ship before it is finished. The names are the
/// contract between the store, the environment, the service and the UI, so a
/// name that has shipped is never renamed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Feature {
    TurnUndo,
    AgentRewind,
    LeanLook,
    Workspaces,
    ClaimChecks,
    LazyForks,
    CommentMarks,
}

impl Feature {
    /// Every flag, in the order Labs lists them.
    pub const ALL: [Feature; 7] = [
        Feature::TurnUndo,
        Feature::AgentRewind,
        Feature::LeanLook,
        Feature::Workspaces,
        Feature::ClaimChecks,
        Feature::LazyForks,
        Feature::CommentMarks,
    ];

    /// The stable name used by the environment, the store and the service.
    pub const fn name(self) -> &'static str {
        match self {
            Feature::TurnUndo => "turn_undo",
            Feature::AgentRewind => "agent_rewind",
            Feature::LeanLook => "lean_look",
            Feature::Workspaces => "workspaces",
            Feature::ClaimChecks => "claim_checks",
            Feature::LazyForks => "lazy_forks",
            Feature::CommentMarks => "comment_marks",
        }
    }

    /// The flag with this stable name, or `None` for a name this build does
    /// not know. The comparison is exact: the environment is normalized
    /// before it gets here, and a stored row is written from a real flag.
    pub fn from_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|feature| feature.name() == name)
    }

    /// What the build ships with, before the environment and the store. A
    /// graduated step returns `true`; everything still being built stays off.
    pub const fn default_enabled(self) -> bool {
        matches!(self, Feature::TurnUndo)
    }

    /// The short name Labs shows for the flag.
    pub const fn label(self) -> &'static str {
        match self {
            Feature::TurnUndo => "Single-turn undo",
            Feature::AgentRewind => "Agent rewind",
            Feature::LeanLook => "Lean mono look",
            Feature::Workspaces => "Workspaces",
            Feature::ClaimChecks => "Claim checks",
            Feature::LazyForks => "Lazy forks",
            Feature::CommentMarks => "Comment marks",
        }
    }

    /// One sentence on what the flag guards, shown under its switch.
    pub const fn detail(self) -> &'static str {
        match self {
            Feature::TurnUndo => "Undo any one agent turn from its checkpoint.",
            Feature::AgentRewind => "Let an agent return to an earlier turn through its own tool.",
            Feature::LeanLook => "The black-and-bone mono design with the status optic.",
            Feature::Workspaces => "One workspace over several repositories, instead of lanes.",
            Feature::ClaimChecks => "Quietly check a claim like \"tests pass\" against that turn.",
            Feature::LazyForks => "Move a colliding session to a private copy and merge it back.",
            Feature::CommentMarks => "Mark added comment lines in a diff.",
        }
    }
}

/// A flag and the value in force, as Labs shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureFlag {
    /// The stable name, which Labs sends back when its switch moves.
    pub name: &'static str,
    pub label: &'static str,
    pub detail: &'static str,
    /// The value the flag resolves to: the environment, then the store, then
    /// the compiled default.
    pub enabled: bool,
}

/// What [`ENV`] asked for, plus the names it did not know.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Overrides {
    values: BTreeMap<Feature, bool>,
    /// Names that are not flags, in the order they were written, so the
    /// caller can report them.
    pub unknown: Vec<String>,
}

impl Overrides {
    /// What the environment said about one flag, or `None` when it is silent
    /// and the store or the default decides.
    pub fn get(&self, feature: Feature) -> Option<bool> {
        self.values.get(&feature).copied()
    }
}

/// Reads [`ENV`]'s value. Surrounding spaces and empty entries are harmless,
/// names are matched without regard to case, and a name written twice keeps
/// its last value so the last word on a line wins.
pub fn parse_overrides(value: &str) -> Overrides {
    let mut overrides = Overrides::default();
    for entry in value.split(',') {
        let entry = entry.trim();
        let (enabled, name) = match entry.strip_prefix('+') {
            Some(name) => (true, name),
            None => match entry.strip_prefix('-') {
                Some(name) => (false, name),
                None => (true, entry),
            },
        };
        let name = name.trim().to_ascii_lowercase();
        if name.is_empty() {
            continue;
        }
        match Feature::from_name(&name) {
            Some(feature) => {
                overrides.values.insert(feature, enabled);
            }
            None => overrides.unknown.push(name),
        }
    }
    overrides
}

/// Every flag with the value it resolves to, and the names from the
/// environment or the store that this build does not know.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    pub flags: Vec<FeatureFlag>,
    pub unknown: Vec<String>,
}

/// Applies the documented order: the environment first, then a stored row,
/// then the compiled default. A stored name this build does not know is kept
/// in `unknown` rather than dropped, so it can be reported and its row left
/// alone.
pub fn resolve(overrides: &Overrides, stored: &[(String, bool)]) -> Resolution {
    let mut unknown = overrides.unknown.clone();
    let mut rows: BTreeMap<&str, bool> = BTreeMap::new();
    for (name, enabled) in stored {
        match Feature::from_name(name) {
            Some(feature) => {
                rows.insert(feature.name(), *enabled);
            }
            None => unknown.push(name.clone()),
        }
    }
    let flags = Feature::ALL
        .into_iter()
        .map(|feature| FeatureFlag {
            name: feature.name(),
            label: feature.label(),
            detail: feature.detail(),
            enabled: overrides
                .get(feature)
                .or_else(|| rows.get(feature.name()).copied())
                .unwrap_or(feature.default_enabled()),
        })
        .collect();
    Resolution { flags, unknown }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled(resolution: &Resolution, feature: Feature) -> bool {
        resolution
            .flags
            .iter()
            .find(|flag| flag.name == feature.name())
            .expect("every flag is in the resolution")
            .enabled
    }

    #[test]
    fn every_flag_keeps_the_stable_name_that_ships() {
        let names: Vec<&str> = Feature::ALL.iter().map(|f| f.name()).collect();
        assert_eq!(
            names,
            [
                "turn_undo",
                "agent_rewind",
                "lean_look",
                "workspaces",
                "claim_checks",
                "lazy_forks",
                "comment_marks"
            ]
        );
        for feature in Feature::ALL {
            assert_eq!(Feature::from_name(feature.name()), Some(feature));
            assert!(!feature.label().is_empty());
            assert!(!feature.detail().is_empty());
        }
        assert_eq!(Feature::from_name("turn-undo"), None);
    }

    #[test]
    fn only_the_graduated_step_ships_on() {
        let resolution = resolve(&parse_overrides(""), &[]);
        assert_eq!(resolution.flags.len(), Feature::ALL.len());
        assert!(resolution.unknown.is_empty());
        for feature in Feature::ALL {
            let graduated = feature == Feature::TurnUndo;
            assert_eq!(feature.default_enabled(), graduated, "{}", feature.name());
            assert_eq!(
                enabled(&resolution, feature),
                graduated,
                "{}",
                feature.name()
            );
        }
    }

    #[test]
    fn the_graduated_default_resolves_enabled_without_a_row() {
        // A store with no row for `turn_undo` resolves it on, because its
        // compiled default is now the value in force.
        let resolution = resolve(&parse_overrides(""), &[]);
        assert!(enabled(&resolution, Feature::TurnUndo));
        // Graduation is not a blanket change: every other flag stays off.
        assert!(!enabled(&resolution, Feature::AgentRewind));
    }

    #[test]
    fn overrides_read_bare_plus_and_minus_names() {
        let overrides = parse_overrides("+turn_undo,-agent_rewind,workspaces");
        assert_eq!(overrides.get(Feature::TurnUndo), Some(true));
        assert_eq!(overrides.get(Feature::AgentRewind), Some(false));
        assert_eq!(overrides.get(Feature::Workspaces), Some(true));
        assert_eq!(overrides.get(Feature::LazyForks), None);
        assert!(overrides.unknown.is_empty());
    }

    #[test]
    fn overrides_ignore_spaces_empty_entries_and_a_name_written_twice() {
        let overrides = parse_overrides("  turn_undo , ,, -TURN_UNDO ");
        assert_eq!(overrides.get(Feature::TurnUndo), Some(false));
        assert!(overrides.unknown.is_empty());
        let empty = parse_overrides(" , ");
        assert_eq!(empty, Overrides::default());
    }

    #[test]
    fn overrides_keep_unknown_names_and_still_read_the_known_ones() {
        let overrides = parse_overrides("+nonsense,turn_undo,another");
        assert_eq!(overrides.unknown, ["nonsense", "another"]);
        let resolution = resolve(&overrides, &[]);
        assert_eq!(resolution.flags.len(), Feature::ALL.len());
        assert!(enabled(&resolution, Feature::TurnUndo));
        assert_eq!(resolution.unknown, ["nonsense", "another"]);
    }

    #[test]
    fn the_environment_wins_over_a_stored_row_and_a_row_over_the_default() {
        let stored = vec![
            ("turn_undo".to_string(), false),
            ("workspaces".to_string(), true),
        ];
        let resolution = resolve(&parse_overrides("turn_undo"), &stored);
        assert!(enabled(&resolution, Feature::TurnUndo));
        assert!(enabled(&resolution, Feature::Workspaces));
        assert!(!enabled(&resolution, Feature::ClaimChecks));

        let stored = vec![("turn_undo".to_string(), true)];
        let resolution = resolve(&parse_overrides("-turn_undo"), &stored);
        assert!(!enabled(&resolution, Feature::TurnUndo));
    }

    #[test]
    fn a_stored_name_this_build_does_not_know_is_reported_and_ignored() {
        let stored = vec![
            ("teleport".to_string(), true),
            ("turn_undo".to_string(), true),
        ];
        let resolution = resolve(&parse_overrides(""), &stored);
        assert_eq!(resolution.unknown, ["teleport"]);
        assert_eq!(resolution.flags.len(), Feature::ALL.len());
        assert!(enabled(&resolution, Feature::TurnUndo));
    }
}
