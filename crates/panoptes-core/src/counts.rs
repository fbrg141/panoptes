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

/// The git repositories inside `folders`: each folder that is itself a
/// repository, then the direct child directories that are, in folder order
/// and without repeats.
pub fn repositories(folders: &[PathBuf]) -> Vec<PathBuf> {
    let mut repos = Vec::new();
    let mut seen = BTreeSet::new();
    for folder in folders {
        let mut children = Vec::new();
        if let Ok(entries) = std::fs::read_dir(folder) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() && is_git(&path) {
                    children.push(path);
                }
            }
        }
        children.sort();
        let own = is_git(folder).then(|| folder.clone());
        for path in own.into_iter().chain(children) {
            if seen.insert(path.clone()) {
                repos.push(path);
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
    fn repositories_are_the_folder_itself_and_its_git_children() {
        let home = FixtureHome::new();
        let project = project(&home, &["~/code/brenock"]);
        let names: Vec<String> = repositories(&project.folders)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "brenock.admin",
                "brenock.one.prototypes",
                "brenock.shared",
                "brenock.tenant",
                "brenock.vendor",
                "c4docs"
            ]
        );
    }

    #[test]
    fn repositories_keep_the_project_folder_order() {
        let home = FixtureHome::new();
        let folders = vec![
            home.path("~/code/brenock/brenock.vendor"),
            home.path("~/code/brenock"),
        ];
        let names: Vec<String> = repositories(&folders)
            .iter()
            .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(
            names,
            [
                "brenock.vendor",
                "brenock.admin",
                "brenock.one.prototypes",
                "brenock.shared",
                "brenock.tenant",
                "c4docs"
            ]
        );
    }

    #[test]
    fn a_missing_folder_has_no_repositories() {
        let home = FixtureHome::new();
        let gone = project(&home, &["~/nowhere"]);
        assert_eq!(counts(&gone).repos, 0);
        assert!(repositories(&gone.folders).is_empty());
    }
}
