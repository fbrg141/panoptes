//! The app's shared contract, frozen like `panoptes_core::model`: what the
//! user can do ([`Action`]) and the plain data each view renders. The store
//! (task 16) handles actions; the wire-up (task 17) builds these models from
//! the store's state; the views (tasks 12 to 15) render them and dispatch
//! actions. A change goes through the integrator.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::{App, Window};
use panoptes_core::model::{CheckBoard, KnownFolder, ProjectId, SessionInfo, TreeNode};

/// Everything the user can ask for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// ⌘N or a New project button: show the new-project view.
    OpenNewProject,
    /// Esc or Back in the new-project view.
    LeaveNewProject,
    /// ⌘↵ in the new-project view. `name` is already defaulted and trimmed.
    CreateProject {
        name: String,
        folders: Vec<PathBuf>,
    },
    SelectProject(ProjectId),
    /// Expand or collapse a folder in the sidebar tree.
    ToggleTree(PathBuf),
}

/// How a view sends an [`Action`].
pub type Dispatch = Rc<dyn Fn(Action, &mut Window, &mut App)>;

/// What the main area shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Screen {
    /// No project selected: the welcome hero.
    Welcome,
    NewProject,
    Project(ProjectId),
}

/// The sidebar (task 14).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SidebarModel {
    pub projects: Vec<SidebarProject>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarProject {
    pub id: ProjectId,
    pub name: String,
    pub folder_count: u32,
    pub session_count: u32,
    /// The project the main area shows.
    pub current: bool,
    /// The project's folder trees, flattened in display order: each project
    /// folder at depth 0, then the children of every expanded row.
    pub tree: Vec<TreeRow>,
    /// The running sessions that belong to the project, newest first.
    pub sessions: Vec<SessionInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub node: TreeNode,
    pub depth: u32,
    pub expanded: bool,
}

/// Counts the sessions that ran inside a set of folders.
pub type SessionCounter = Rc<dyn Fn(&[PathBuf]) -> u32>;

/// The new-project view (task 13). The view keeps its own query, checked
/// folders and name, and dispatches [`Action::CreateProject`].
#[derive(Clone)]
pub struct NewProjectModel {
    /// Every folder a Pi session ran in, newest first.
    pub folders: Vec<KnownFolder>,
    /// Now, Unix milliseconds, for "today" and "yesterday".
    pub now: i64,
    /// How many sessions already ran inside these folders (the live line).
    pub count_sessions: SessionCounter,
}

/// The project page (task 15).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPage {
    pub name: String,
    pub folder_count: u32,
    pub repo_count: u32,
    /// One board per project folder, in the project's folder order.
    pub boards: Vec<FolderBoard>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderBoard {
    pub folder: PathBuf,
    /// `None` while the folder has not been scanned yet or is not a
    /// repository; an empty board means scanned with no checks found.
    pub board: Option<CheckBoard>,
}
