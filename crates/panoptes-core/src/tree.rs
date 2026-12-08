//! A folder's child directories, listed lazily for the sidebar tree.
//!
//! Only directories are listed, sorted by name. Dot-folders are kept except
//! `.git`; `node_modules` and `target` are skipped. A link counts when it
//! resolves to a directory. An unreadable or missing folder lists nothing.

use std::fs::{self, DirEntry};
use std::path::{Path, PathBuf};

use crate::model::TreeNode;

/// The most children one folder lists.
pub const MAX_CHILDREN: usize = 200;

/// Folder names the tree never shows.
const SKIPPED: [&str; 3] = [".git", "node_modules", "target"];

/// The child directories of `path`, sorted by name, at most
/// [`MAX_CHILDREN`]. Each node says whether it is a git repository and
/// whether it has listable children of its own.
pub fn children(path: &Path) -> Vec<TreeNode> {
    let mut dirs = listable_dirs(path);
    dirs.sort_by(|a, b| a.0.cmp(&b.0));
    dirs.truncate(MAX_CHILDREN);
    dirs.into_iter()
        .map(|(name, path)| TreeNode {
            is_git: path.join(".git").exists(),
            has_children: has_listable_child(&path),
            name,
            path,
        })
        .collect()
}

/// Every listable child directory of `path`, by name and path, unsorted.
fn listable_dirs(path: &Path) -> Vec<(String, PathBuf)> {
    let Ok(entries) = fs::read_dir(path) else {
        return Vec::new();
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            is_listable(&name, &entry).then(|| (name, entry.path()))
        })
        .collect()
}

/// Whether `path` has at least one listable child directory.
fn has_listable_child(path: &Path) -> bool {
    let Ok(entries) = fs::read_dir(path) else {
        return false;
    };
    entries.flatten().any(|entry| {
        let name = entry.file_name();
        name.to_str().is_some_and(|name| is_listable(name, &entry))
    })
}

/// A directory, or a link that resolves to one, whose name is not skipped.
fn is_listable(name: &str, entry: &DirEntry) -> bool {
    if SKIPPED.contains(&name) {
        return false;
    }
    match entry.file_type() {
        Ok(kind) if kind.is_dir() => true,
        Ok(kind) if kind.is_file() => false,
        _ => fs::metadata(entry.path()).is_ok_and(|meta| meta.is_dir()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use panoptes_harness::fixtures::FixtureHome;

    fn names(nodes: &[TreeNode]) -> Vec<&str> {
        nodes.iter().map(|node| node.name.as_str()).collect()
    }

    fn node<'a>(nodes: &'a [TreeNode], name: &str) -> &'a TreeNode {
        nodes.iter().find(|node| node.name == name).unwrap()
    }

    #[test]
    fn the_panoptes_folder_lists_its_directories() {
        let home = FixtureHome::new();
        let nodes = children(&home.path("~/code/personal/panoptes"));
        assert_eq!(
            names(&nodes),
            [
                ".githooks",
                ".github",
                "crates",
                "docs",
                "packages",
                "scripts",
                "src-tauri"
            ]
        );
        let with_children: Vec<&str> = nodes
            .iter()
            .filter(|node| node.has_children)
            .map(|node| node.name.as_str())
            .collect();
        assert_eq!(with_children, [".github", "crates", "packages"]);
        assert!(nodes.iter().all(|node| !node.is_git));
        let crates = node(&nodes, "crates");
        assert_eq!(crates.path, home.path("~/code/personal/panoptes/crates"));
        assert_eq!(children(&crates.path).len(), 5);
    }

    #[test]
    fn brenock_marks_its_repositories() {
        let home = FixtureHome::new();
        let nodes = children(&home.path("~/code/brenock"));
        let git: Vec<&str> = nodes
            .iter()
            .filter(|node| node.is_git)
            .map(|node| node.name.as_str())
            .collect();
        assert_eq!(
            git,
            [
                "brenock.admin",
                "brenock.one.prototypes",
                "brenock.shared",
                "brenock.tenant",
                "brenock.vendor",
                "c4docs"
            ]
        );
        assert_eq!(nodes[0].name, ".agents");
        assert!(node(&nodes, "brenock.one.prototypes").has_children);
        assert!(!node(&nodes, "brenock.admin").has_children);
    }

    #[test]
    fn a_folder_lists_at_most_two_hundred_children() {
        let root = tempfile::tempdir().unwrap();
        for i in 0..250 {
            fs::create_dir(root.path().join(format!("d{i:03}"))).unwrap();
        }
        let nodes = children(root.path());
        assert_eq!(nodes.len(), MAX_CHILDREN);
        assert_eq!(nodes[0].name, "d000");
        assert_eq!(nodes[199].name, "d199");
    }

    #[test]
    fn a_git_file_marks_a_repository() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir(root.path().join("worktree")).unwrap();
        fs::write(root.path().join("worktree/.git"), "gitdir: elsewhere\n").unwrap();
        let nodes = children(root.path());
        assert!(nodes[0].is_git);
        assert!(!nodes[0].has_children);
    }

    #[test]
    fn skipped_names_and_files_are_left_out() {
        let root = tempfile::tempdir().unwrap();
        for dir in [
            ".git/objects",
            "node_modules/x",
            "target/debug",
            ".cache",
            "src",
        ] {
            fs::create_dir_all(root.path().join(dir)).unwrap();
        }
        fs::write(root.path().join("README.md"), "").unwrap();
        fs::create_dir_all(root.path().join("only-skipped/target")).unwrap();
        let nodes = children(root.path());
        assert_eq!(names(&nodes), [".cache", "only-skipped", "src"]);
        assert!(!node(&nodes, "only-skipped").has_children);
    }

    #[cfg(unix)]
    #[test]
    fn links_count_only_when_they_resolve_to_a_directory() {
        let root = tempfile::tempdir().unwrap();
        fs::create_dir_all(root.path().join("real/inner")).unwrap();
        std::os::unix::fs::symlink(root.path().join("real"), root.path().join("link")).unwrap();
        std::os::unix::fs::symlink(root.path().join("gone"), root.path().join("broken")).unwrap();
        let nodes = children(root.path());
        assert_eq!(names(&nodes), ["link", "real"]);
        assert!(node(&nodes, "link").has_children);
    }

    #[test]
    fn a_missing_folder_lists_nothing() {
        let root = tempfile::tempdir().unwrap();
        assert!(children(&root.path().join("missing")).is_empty());
    }
}
