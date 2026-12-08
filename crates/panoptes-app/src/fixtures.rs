//! The prototype's data as a [`Snapshot`], for view tests and screenshots
//! before the real sources are wired up. Built from the same files as the
//! core fixtures (`fixtures/pi-sessions/manifest.json` and
//! `fixtures/boards/panoptes.json`), with `~` at [`HOME`].

use std::path::{Path, PathBuf};

use panoptes_core::model::{
    CheckBoard, KnownFolder, Project, ProjectId, SessionInfo, SessionState, Snapshot, TreeNode,
};
use serde_json::Value;

const MANIFEST: &str = include_str!("../../../fixtures/pi-sessions/manifest.json");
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

/// The 26 folders of the new-project list, newest first.
pub fn folders() -> Vec<KnownFolder> {
    manifest()["folders"]
        .as_array()
        .unwrap()
        .iter()
        .map(|folder| KnownFolder {
            path: path(folder["path"].as_str().unwrap()),
            session_count: folder["sessions"].as_u64().unwrap() as u32,
            last_active: folder["last_active"].as_i64().unwrap(),
            is_git: folder["git"].as_bool().unwrap(),
        })
        .collect()
}

/// The prototype's eight recent sessions; the first one is running.
pub fn sessions() -> Vec<SessionInfo> {
    let manifest = manifest();
    let running: Vec<&str> = manifest["running_in_prototype"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap())
        .collect();
    manifest["recent"]
        .as_array()
        .unwrap()
        .iter()
        .map(|session| {
            let id = session["id"].as_str().unwrap();
            SessionInfo {
                id: id.to_string(),
                cwd: path(session["cwd"].as_str().unwrap()),
                title: session["title"].as_str().unwrap().to_string(),
                prompt_count: session["prompts"].as_u64().unwrap() as u32,
                updated_at: session["last_active"].as_i64().unwrap(),
                state: if running.contains(&id) {
                    SessionState::Running
                } else {
                    SessionState::Idle
                },
            }
        })
        .collect()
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

/// Before any project: folders and sessions only (the welcome screen).
pub fn empty_snapshot() -> Snapshot {
    Snapshot {
        folders: folders(),
        sessions: sessions(),
        projects: Vec::new(),
        boards: Default::default(),
    }
}

/// After creating the prototype's project (the `#created` screenshot).
pub fn snapshot() -> Snapshot {
    let mut snapshot = empty_snapshot();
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
        assert_eq!(snapshot.folders.len(), 26);
        assert_eq!(snapshot.sessions.len(), 8);
        let running: Vec<&str> = snapshot
            .sessions
            .iter()
            .filter(|s| s.state == SessionState::Running)
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(running, ["01a255d6"]);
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
