//! The app's shared contract, frozen like `panoptes_core::model`: what the
//! user can do ([`Action`]) and the plain data each view renders. The store
//! handles actions; the wire-up builds these models from
//! the store's state; the views render them and dispatch
//! actions. A change goes through the integrator.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::{App, Window};
use panoptes_core::model::{CheckBoard, ProjectId, TreeNode};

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
    /// Show only this repository's checks on its project's page.
    SelectRepository {
        project: ProjectId,
        repo: PathBuf,
    },
    /// Expand or collapse a folder in the sidebar tree.
    ToggleTree(PathBuf),
    /// Remove project on the project page: ask to confirm first.
    AskRemoveProject(ProjectId),
    /// Cancel on the confirm, or Esc.
    CancelRemoveProject,
    /// Remove on the confirm: Panoptes forgets the project. Its folders are
    /// left as they are.
    RemoveProject(ProjectId),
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

/// The sidebar.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SidebarModel {
    pub projects: Vec<SidebarProject>,
    /// The repository whose checks the project page shows, if one is
    /// selected.
    pub selected_repo: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SidebarProject {
    pub id: ProjectId,
    pub name: String,
    pub folder_count: u32,
    /// The project the main area shows.
    pub current: bool,
    /// The project's folder trees, flattened in display order: each project
    /// folder at depth 0, then the children of every expanded row.
    pub tree: Vec<TreeRow>,
    /// The git repositories inside the project's folders, for the
    /// sidebar's repository filter. `name` is the path relative to the
    /// project folder, or the folder's own name when it is the repository.
    pub repositories: Vec<TreeNode>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeRow {
    pub node: TreeNode,
    pub depth: u32,
    pub expanded: bool,
}

/// The project page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectPage {
    pub id: ProjectId,
    pub name: String,
    pub folder_count: u32,
    pub repo_count: u32,
    /// One board per repository inside the project, in the project's
    /// folder order, or only the selected repository's board.
    pub boards: Vec<FolderBoard>,
    /// The selected repository whose board is shown, or `None` for every
    /// repository.
    pub selected_repo: Option<PathBuf>,
    /// The user asked to remove the project and has not confirmed yet.
    pub confirm_remove: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderBoard {
    /// The repository path.
    pub folder: PathBuf,
    /// `None` while the repository has not been scanned yet; an empty board
    /// means scanned with no checks found.
    pub board: Option<CheckBoard>,
}
