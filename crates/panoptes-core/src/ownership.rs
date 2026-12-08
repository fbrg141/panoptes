//! Which project folder a session belongs to, and a project's counts.
//!
//! A session belongs to the deepest project folder that contains its `cwd`,
//! comparing whole path components; the home folder only owns sessions that
//! started in exactly the home folder. See `docs/swarm-plan.md`.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::model::{Project, SessionInfo};

/// The deepest of `folders` that contains `cwd`, or `None`. A folder equal
/// to `home` contains only `home` itself.
pub fn owner<'a>(cwd: &Path, folders: &'a [PathBuf], home: &Path) -> Option<&'a Path> {
    folders
        .iter()
        .filter(|folder| contains(folder, cwd, home))
        .max_by_key(|folder| folder.components().count())
        .map(PathBuf::as_path)
}

/// Whether `folder` owns sessions started in `cwd`.
fn contains(folder: &Path, cwd: &Path, home: &Path) -> bool {
    if folder == home {
        cwd == home
    } else {
        cwd.starts_with(folder)
    }
}

/// The sessions some folder in `folders` owns, newest first.
pub fn sessions_of<'a>(
    sessions: &'a [SessionInfo],
    folders: &[PathBuf],
    home: &Path,
) -> Vec<&'a SessionInfo> {
    let mut owned: Vec<&SessionInfo> = sessions
        .iter()
        .filter(|session| owner(&session.cwd, folders, home).is_some())
        .collect();
    owned.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then(a.id.cmp(&b.id)));
    owned
}

/// The numbers a project's header shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProjectCounts {
    /// The project's folders.
    pub folders: u32,
    /// The sessions the project's folders own.
    pub sessions: u32,
    /// Distinct git repositories among the folders and their direct children.
    pub repos: u32,
}

/// Counts a project's folders, sessions and repositories. Repositories are
/// found by reading the disk: a folder or a direct child directory with a
/// `.git` directory or file.
pub fn counts(project: &Project, sessions: &[SessionInfo], home: &Path) -> ProjectCounts {
    ProjectCounts {
        folders: to_u32(project.folders.len()),
        sessions: to_u32(sessions_of(sessions, &project.folders, home).len()),
        repos: to_u32(repositories(&project.folders).len()),
    }
}

/// The git repositories among `folders` and their direct child directories.
fn repositories(folders: &[PathBuf]) -> BTreeSet<PathBuf> {
    let mut repos = BTreeSet::new();
    for folder in folders {
        if is_git(folder) {
            repos.insert(folder.clone());
        }
        let Ok(entries) = std::fs::read_dir(folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() && is_git(&path) {
                repos.insert(path);
            }
        }
    }
    repos
}

/// Whether `path` holds a `.git` directory or file.
fn is_git(path: &Path) -> bool {
    path.join(".git").exists()
}

/// A count as `u32`, saturating.
fn to_u32(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{ProjectId, SessionState};
    use panoptes_harness::fixtures::FixtureHome;

    /// The manifest's recent sessions, with their folders under `home`.
    fn recent(home: &FixtureHome) -> Vec<SessionInfo> {
        home.manifest()
            .recent
            .iter()
            .map(|r| SessionInfo {
                id: r.id.clone(),
                cwd: home.path(&r.cwd),
                title: r.title.clone(),
                prompt_count: r.prompts,
                updated_at: r.last_active,
                state: SessionState::Idle,
            })
            .collect()
    }

    fn project(home: &FixtureHome, folders: &[&str]) -> Project {
        Project {
            id: ProjectId("created".into()),
            name: "created".into(),
            folders: folders.iter().map(|f| home.path(f)).collect(),
            created_at: 0,
        }
    }

    fn ids<'a>(sessions: &[&'a SessionInfo]) -> Vec<&'a str> {
        sessions.iter().map(|s| s.id.as_str()).collect()
    }

    #[test]
    fn the_created_project_matches_the_prototype_header() {
        let home = FixtureHome::new();
        let sessions = recent(&home);
        let created = project(
            &home,
            &[
                "~/code/personal/panoptes",
                "~/code/brenock/brenock.one.prototypes",
            ],
        );
        let owned = sessions_of(&sessions, &created.folders, home.home());
        assert_eq!(ids(&owned), ["01a255d6", "01a2510f", "01a251b3"]);
        let expected = ProjectCounts {
            folders: 2,
            sessions: 3,
            repos: 2,
        };
        assert_eq!(counts(&created, &sessions, home.home()), expected);
    }

    #[test]
    fn home_owns_only_its_own_sessions_and_the_deepest_folder_wins() {
        let home = FixtureHome::new();
        let sessions = recent(&home);
        let folders = vec![home.path("~"), home.path("~/code/brenock")];
        let owned = sessions_of(&sessions, &folders, home.home());
        let expected = [
            "01a250d4", "01a2557c", "01a255d6", "01a255c9", "01a254f8", "01a254fc",
        ];
        assert_eq!(ids(&owned), expected);

        let brenock = home.path("~/code/brenock");
        let prototypes = home.path("~/code/brenock/brenock.one.prototypes");
        assert_eq!(
            owner(&prototypes, &folders, home.home()),
            Some(brenock.as_path())
        );
        let with_prototypes = [folders.clone(), vec![prototypes.clone()]].concat();
        assert_eq!(
            owner(&prototypes, &with_prototypes, home.home()),
            Some(prototypes.as_path())
        );
        let panoptes = home.path("~/code/personal/panoptes");
        assert_eq!(owner(&panoptes, &folders, home.home()), None);
    }

    #[test]
    fn a_folder_is_matched_by_whole_components() {
        let folders = vec![PathBuf::from("/a/b")];
        let home = Path::new("/home/me");
        assert_eq!(owner(Path::new("/a/bc"), &folders, home), None);
        assert_eq!(
            owner(Path::new("/a/b/c"), &folders, home),
            Some(Path::new("/a/b"))
        );
    }

    #[test]
    fn repositories_among_children_are_counted_once() {
        let home = FixtureHome::new();
        let brenock = project(&home, &["~/code/brenock", "~/code/brenock/brenock.shared"]);
        let counts = counts(&brenock, &[], home.home());
        assert_eq!(counts.repos, 6);
        assert_eq!(counts.sessions, 0);
    }

    #[test]
    fn a_missing_folder_has_no_repositories() {
        let home = FixtureHome::new();
        let gone = project(&home, &["~/nowhere"]);
        assert_eq!(counts(&gone, &[], home.home()).repos, 0);
    }
}

#[cfg(test)]
mod properties {
    use proptest::prelude::*;

    use super::*;

    /// A path of up to three segments under `/h` from a small alphabet, so
    /// generated paths often nest, often share a prefix and often equal the
    /// home folder `/h`.
    fn arb_path() -> impl Strategy<Value = PathBuf> {
        prop::collection::vec(prop::sample::select(vec!["a", "b", "ab"]), 0..4).prop_map(|parts| {
            let mut path = PathBuf::from("/h");
            path.extend(parts);
            path
        })
    }

    proptest! {
        #[test]
        fn the_owner_is_the_deepest_ancestor_and_home_is_exact(
            cwd in arb_path(),
            folders in prop::collection::vec(arb_path(), 0..6),
        ) {
            let home = Path::new("/h");
            let eligible: Vec<&PathBuf> = folders
                .iter()
                .filter(|f| cwd.starts_with(f) && (f.as_path() != home || cwd == home))
                .collect();
            match owner(&cwd, &folders, home) {
                None => prop_assert!(eligible.is_empty()),
                Some(found) => {
                    prop_assert!(cwd.starts_with(found));
                    prop_assert!(found != home || cwd == home);
                    let depth = found.components().count();
                    prop_assert!(eligible.iter().all(|f| f.components().count() <= depth));
                }
            }
        }
    }
}
