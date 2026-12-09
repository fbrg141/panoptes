//! The prototype's data as a [`Snapshot`], for view tests and screenshots
//! before the real sources are wired up. Built from the same files as the
//! core fixtures (`fixtures/home.json` and
//! `fixtures/boards/panoptes.json`), with `~` at [`HOME`].

use std::path::{Path, PathBuf};

use panoptes_core::model::{CheckBoard, Project, ProjectId, Snapshot, TreeNode};
use serde_json::Value;

const MANIFEST: &str = include_str!("../../../fixtures/home.json");
const PANOPTES_BOARD: &str = include_str!("../../../fixtures/boards/panoptes.json");

/// The home folder the fixture paths resolve against.
pub const HOME: &str = "/Users/uros";

/// The two folders the prototype's `#created` step puts in its project.
pub const PANOPTES: &str = "/Users/uros/code/personal/panoptes";
pub const PROTOTYPES: &str = "/Users/uros/code/brenock/brenock.one.prototypes";

fn manifest() -> Value {
    serde_json::from_str(MANIFEST).expect("the fixture manifest parses")
}

/// `~/x` as an absolute path under [`HOME`].
pub fn path(tilde: &str) -> PathBuf {
    match tilde.strip_prefix('~') {
        Some(rest) => Path::new(HOME).join(rest.trim_start_matches('/')),
        None => PathBuf::from(tilde),
    }
}

/// The board the prototype shows for the panoptes repository.
pub fn panoptes_board() -> CheckBoard {
    let mut board: CheckBoard = serde_json::from_str(PANOPTES_BOARD).expect("the board parses");
    board.repo = PathBuf::from(PANOPTES);
    board
}

/// The project the prototype's `#created` step makes.
pub fn project() -> Project {
    Project {
        id: ProjectId("p1".to_string()),
        name: "panoptes".to_string(),
        folders: vec![PathBuf::from(PANOPTES), PathBuf::from(PROTOTYPES)],
        created_at: 1_796_749_200_000,
    }
}

/// After creating the prototype's project (the `#created` screenshot).
pub fn snapshot() -> Snapshot {
    let mut snapshot = Snapshot::default();
    snapshot.projects.push(project());
    snapshot
        .boards
        .insert(PathBuf::from(PANOPTES), panoptes_board());
    snapshot
}

/// The child directories of a folder in the prototype's trees, as
/// `panoptes_core::tree` would list them; empty for any other folder.
pub fn children(folder: &Path) -> Vec<TreeNode> {
    let manifest = manifest();
    let Some((parent, dirs)) = manifest["dirs"]
        .as_object()
        .unwrap()
        .iter()
        .find(|(parent, _)| path(parent) == folder)
    else {
        return Vec::new();
    };
    let mut nodes: Vec<TreeNode> = Vec::new();
    for dir in dirs.as_array().unwrap() {
        let dir = dir.as_str().unwrap();
        let (dir, is_git) = match dir.strip_suffix('*') {
            Some(dir) => (dir, true),
            None => (dir, false),
        };
        let mut parts = dir.split('/');
        let name = parts.next().unwrap();
        let has_children = parts.next().is_some();
        if matches!(name, "node_modules" | "target") {
            continue;
        }
        match nodes.iter_mut().find(|node| node.name == name) {
            Some(node) => node.has_children |= has_children,
            None => nodes.push(TreeNode {
                path: path(parent).join(name),
                name: name.to_string(),
                is_git,
                has_children,
            }),
        }
    }
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    nodes
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snapshot_matches_the_prototype() {
        let snapshot = snapshot();
        assert_eq!(snapshot.projects[0].folders.len(), 2);
        assert_eq!(snapshot.boards[Path::new(PANOPTES)].summary.total, 11);
        let names: Vec<String> = children(Path::new(PANOPTES))
            .into_iter()
            .map(|node| node.name)
            .collect();
        assert_eq!(
            names,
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
        assert!(children(&path("~/code/brenock")).iter().any(|n| n.is_git));
    }
}
