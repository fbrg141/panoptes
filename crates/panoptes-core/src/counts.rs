//! A project's counts: its folders and the git repositories among them.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::model::Project;

/// The numbers a project's header shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ProjectCounts {
    /// The project's folders.
    pub folders: u32,
    /// Distinct git repositories among the folders and their direct children.
    pub repos: u32,
}

/// Counts a project's folders and repositories. Repositories are found by
/// reading the disk: a folder or a direct child directory with a `.git`
/// directory or file.
pub fn counts(project: &Project) -> ProjectCounts {
    ProjectCounts {
        folders: to_u32(project.folders.len()),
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
    use crate::model::ProjectId;
    use panoptes_fixtures::FixtureHome;

    fn project(home: &FixtureHome, folders: &[&str]) -> Project {
        Project {
            id: ProjectId("created".into()),
            name: "created".into(),
            folders: folders.iter().map(|f| home.path(f)).collect(),
            created_at: 0,
        }
    }

    #[test]
    fn the_created_project_matches_the_prototype_header() {
        let home = FixtureHome::new();
        let created = project(
            &home,
            &[
                "~/code/personal/panoptes",
                "~/code/brenock/brenock.one.prototypes",
            ],
        );
        let expected = ProjectCounts {
            folders: 2,
            repos: 2,
        };
        assert_eq!(counts(&created), expected);
    }

    #[test]
    fn repositories_among_children_are_counted_once() {
        let home = FixtureHome::new();
        let brenock = project(&home, &["~/code/brenock", "~/code/brenock/brenock.shared"]);
        assert_eq!(counts(&brenock).repos, 6);
    }

    #[test]
    fn a_missing_folder_has_no_repositories() {
        let home = FixtureHome::new();
        let gone = project(&home, &["~/nowhere"]);
        assert_eq!(counts(&gone).repos, 0);
    }
}
