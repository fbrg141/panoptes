//! The window's root view: it owns the store and the views, derives each
//! view's model from the store's state and sends the views' actions to the
//! store. The derivations are pure functions, tested without a window.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::checks::scan_repo;
use panoptes_core::counts::counts;
use panoptes_core::model::{Project, ProjectId, Snapshot, TreeNode};
use panoptes_core::store::ProjectStore;
use panoptes_core::tree;

use crate::backend::{Link, ProjectRepo, Sources};
use crate::state::{
    Action, Dispatch, FolderBoard, ProjectPage, Screen, SidebarModel, SidebarProject, TreeRow,
};
use crate::store::{AppStore, State, TreeLister};
use crate::ui;
use crate::views::board::project_page;
use crate::views::new_project::NewProjectView;
use crate::views::sidebar::Sidebar;
use crate::views::welcome::welcome;

/// How often the backend polls the sources.
pub const POLL_EVERY: Duration = Duration::from_secs(2);

/// The project store as the backend's [`ProjectRepo`].
pub struct StoredProjects(pub ProjectStore);

impl ProjectRepo for StoredProjects {
    fn load(&mut self) -> Vec<Project> {
        self.0.projects().to_vec()
    }

    fn add(&mut self, name: &str, folders: Vec<PathBuf>) -> Result<Project, String> {
        self.0
            .add(name, folders, now_ms())
            .map_err(|error| format!("{error:#}"))
    }

    fn remove(&mut self, id: &ProjectId) -> Result<(), String> {
        self.0.remove(id).map_err(|error| format!("{error:#}"))
    }
}

/// The real sources: the check scanners and the project store saved at
/// `store`.
pub fn sources(store: PathBuf) -> Sources {
    Sources {
        boards: Box::new(scan_repo),
        projects: Box::new(StoredProjects(ProjectStore::open(store))),
    }
}

/// Now, Unix milliseconds.
fn now_ms() -> i64 {
    let since = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(since.as_millis()).unwrap_or(i64::MAX)
}

/// The title bar's crumb: the screen, or the shown project's name.
pub fn crumb(state: &State) -> String {
    match &state.screen {
        Screen::Welcome => "projects".into(),
        Screen::NewProject => "new project".into(),
        Screen::Project(id) => state
            .snapshot
            .projects
            .iter()
            .find(|p| &p.id == id)
            .map_or_else(|| "projects".into(), |p| p.name.clone()),
    }
}

/// The action that shows the first project when the app is still on the
/// welcome screen and projects exist.
pub fn first_selection(state: &State) -> Option<Action> {
    let first = state.snapshot.projects.first()?;
    (state.screen == Screen::Welcome).then(|| Action::SelectProject(first.id.clone()))
}

/// `root` and, under every expanded folder, its listed children, in
/// display order starting at `depth`.
pub fn tree_rows(
    root: TreeNode,
    depth: u32,
    expanded: &BTreeSet<PathBuf>,
    children: &BTreeMap<PathBuf, Vec<TreeNode>>,
) -> Vec<TreeRow> {
    let open = expanded.contains(&root.path);
    let kids = children.get(&root.path).filter(|_| open).cloned();
    let mut rows = vec![TreeRow {
        node: root,
        depth,
        expanded: open,
    }];
    for child in kids.into_iter().flatten() {
        rows.extend(tree_rows(child, depth + 1, expanded, children));
    }
    rows
}

/// A project folder as its tree's top node, read from the disk.
pub fn root_node(path: &Path) -> TreeNode {
    TreeNode {
        path: path.to_path_buf(),
        name: path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        ),
        is_git: path.join(".git").exists(),
        has_children: !tree::children(path).is_empty(),
    }
}

/// The sidebar: every project with its folder count and its folder trees.
/// `root` gives each project folder's top node; `repositories` gives the
/// git repositories inside a project.
pub fn sidebar_model(
    state: &State,
    root: &dyn Fn(&Path) -> TreeNode,
    repositories: &dyn Fn(&Project) -> Vec<PathBuf>,
) -> SidebarModel {
    let projects = state
        .snapshot
        .projects
        .iter()
        .map(|project| SidebarProject {
            id: project.id.clone(),
            name: project.name.clone(),
            folder_count: count(project.folders.len()),
            current: state.screen == Screen::Project(project.id.clone()),
            tree: project
                .folders
                .iter()
                .flat_map(|f| tree_rows(root(f), 0, &state.expanded, &state.children))
                .collect(),
            repositories: repository_nodes(project, &repositories(project)),
        })
        .collect();
    SidebarModel {
        projects,
        selected_repo: state.selected_repo.clone(),
    }
}

/// `repos` as tree nodes named by their path relative to a project folder.
fn repository_nodes(project: &Project, repos: &[PathBuf]) -> Vec<TreeNode> {
    repos
        .iter()
        .map(|repo| {
            let relative = project
                .folders
                .iter()
                .filter_map(|folder| repo.strip_prefix(folder).ok())
                .filter(|rel| !rel.as_os_str().is_empty())
                .min_by_key(|rel| rel.components().count());
            let name = relative.map_or_else(
                || {
                    repo.file_name().map_or_else(
                        || repo.display().to_string(),
                        |name| name.to_string_lossy().into_owned(),
                    )
                },
                |rel| rel.display().to_string(),
            );
            TreeNode {
                path: repo.clone(),
                name,
                is_git: true,
                has_children: false,
            }
        })
        .collect()
}

/// A project's page: its counts and one board per repository inside the
/// project, or only `selected_repo`'s board when one is selected. A
/// repository the backend has no board for yet shows as not scanned.
pub fn page_model(
    project: &Project,
    snapshot: &Snapshot,
    selected_repo: Option<&Path>,
    repositories: &[PathBuf],
) -> ProjectPage {
    let counts = counts(project);
    let board_for = |repo: &PathBuf| FolderBoard {
        folder: repo.clone(),
        board: snapshot.boards.get(repo).cloned(),
    };
    let boards = match selected_repo {
        Some(repo) => vec![board_for(&repo.to_path_buf())],
        None => repositories.iter().map(board_for).collect(),
    };
    ProjectPage {
        id: project.id.clone(),
        name: project.name.clone(),
        folder_count: counts.folders,
        repo_count: counts.repos,
        boards,
        selected_repo: selected_repo.map(Path::to_path_buf),
        confirm_remove: false,
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// The root view. Every store change rebuilds the views' models.
pub struct Workspace {
    store: Entity<AppStore>,
    sidebar: Entity<Sidebar>,
    new_project: Option<Entity<NewProjectView>>,
    focus: FocusHandle,
    dispatch: Dispatch,
    /// Each project folder's top tree node, read once.
    roots: HashMap<PathBuf, TreeNode>,
    sidebar_model: SidebarModel,
    page: Option<ProjectPage>,
    /// Whether a snapshot with projects has arrived yet.
    picked: bool,
    _observe: Subscription,
}

impl Workspace {
    /// The root over a backend `link`, listing trees with `list`.
    pub fn new(
        link: Box<dyn Link>,
        list: TreeLister,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = cx.new(|cx| AppStore::new(link, list, cx));
        let target = store.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, cx| {
            target.update(cx, |store, cx| store.dispatch(action, cx));
        });
        let sidebar = cx.new(|cx| Sidebar::new(dispatch.clone(), window, cx));
        let observe = cx.observe_in(&store, window, |this, _, window, cx| {
            this.refresh(window, cx)
        });
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let mut this = Self {
            store,
            sidebar,
            new_project: None,
            focus,
            dispatch,
            roots: HashMap::new(),
            sidebar_model: SidebarModel::default(),
            page: None,
            picked: false,
            _observe: observe,
        };
        this.refresh(window, cx);
        this
    }

    /// Rebuilds every model from the store's state.
    fn refresh(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = self.store.read(cx).state.clone();
        if !self.picked && !state.snapshot.projects.is_empty() {
            self.picked = true;
            if let Some(action) = first_selection(&state) {
                self.store
                    .update(cx, |store, cx| store.dispatch(action, cx));
                return;
            }
        }
        for folder in state.snapshot.projects.iter().flat_map(|p| &p.folders) {
            if !self.roots.contains_key(folder) {
                self.roots.insert(folder.clone(), root_node(folder));
            }
        }
        let roots = &self.roots;
        let root = |path: &Path| roots.get(path).cloned().unwrap_or_else(|| root_node(path));
        let repositories =
            |project: &Project| panoptes_core::counts::repositories(&project.folders);
        self.sidebar_model = sidebar_model(&state, &root, &repositories);
        let model = self.sidebar_model.clone();
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_model(model, cx));
        self.page = match &state.screen {
            Screen::Project(id) => state
                .snapshot
                .projects
                .iter()
                .find(|p| &p.id == id)
                .map(|p| {
                    let repos = repositories(p);
                    let selected = state
                        .selected_repo
                        .as_deref()
                        .filter(|repo| repos.iter().any(|candidate| candidate == repo));
                    ProjectPage {
                        confirm_remove: state.confirm_remove.as_ref() == Some(&p.id),
                        ..page_model(p, &state.snapshot, selected, &repos)
                    }
                }),
            _ => None,
        };
        if state.screen == Screen::NewProject {
            if self.new_project.is_none() {
                let dispatch = self.dispatch.clone();
                let view = cx.new(|cx| NewProjectView::new(dispatch, window, cx));
                self.new_project = Some(view);
            }
        } else if self.new_project.take().is_some() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let state = &self.store.read(cx).state;
        let crumb = crumb(state);
        let toast = state
            .toast
            .as_ref()
            .map(|t| SharedString::from(t.text.clone()));
        let has_projects = !state.snapshot.projects.is_empty();
        let main = match (&self.new_project, &self.page) {
            (Some(view), _) => view.clone().into_any_element(),
            (None, Some(page)) => project_page(page, self.dispatch.clone(), cx).into_any_element(),
            (None, None) => welcome(has_projects, self.dispatch.clone(), cx).into_any_element(),
        };
        ui::shell(
            crumb,
            self.sidebar.clone(),
            main,
            toast,
            self.dispatch.clone(),
            cx,
        )
        .track_focus(&self.focus)
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::VecDeque;

    use panoptes_core::model::ProjectId;
    use panoptes_fixtures::FixtureHome;

    use super::*;
    use crate::backend::{Command, Poller, Update};
    use crate::fixtures::{self, PANOPTES, PROTOTYPES};

    fn state(screen: Screen) -> State {
        let mut state = State::default();
        state.snapshot = fixtures::snapshot();
        state.screen = screen;
        state
    }

    fn p1() -> Screen {
        Screen::Project(ProjectId("p1".into()))
    }

    fn fixture_root(path: &Path) -> TreeNode {
        TreeNode {
            path: path.to_path_buf(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            is_git: true,
            has_children: true,
        }
    }

    #[::core::prelude::v1::test]
    fn the_crumb_names_the_screen_or_the_project() {
        assert_eq!(crumb(&state(Screen::Welcome)), "projects");
        assert_eq!(crumb(&state(Screen::NewProject)), "new project");
        assert_eq!(crumb(&state(p1())), "panoptes");
        assert_eq!(
            crumb(&state(Screen::Project(ProjectId("x".into())))),
            "projects"
        );
    }

    #[::core::prelude::v1::test]
    fn the_first_project_is_selected_only_from_the_welcome_screen() {
        let select = Action::SelectProject(ProjectId("p1".into()));
        assert_eq!(first_selection(&state(Screen::Welcome)), Some(select));
        assert_eq!(first_selection(&state(Screen::NewProject)), None);
        assert_eq!(first_selection(&State::default()), None);
    }

    #[::core::prelude::v1::test]
    fn tree_rows_follow_expanded_folders_only() {
        let root = fixture_root(Path::new(PANOPTES));
        let children: BTreeMap<_, _> = [(root.path.clone(), fixtures::children(&root.path))].into();
        let closed = tree_rows(root.clone(), 0, &BTreeSet::new(), &children);
        assert_eq!(closed.len(), 1);
        assert!(!closed[0].expanded);
        let expanded = [root.path.clone()].into();
        let open = tree_rows(root.clone(), 0, &expanded, &children);
        assert_eq!(open.len(), 1 + fixtures::children(&root.path).len());
        assert!(open[0].expanded);
        assert!(open[1..].iter().all(|row| row.depth == 1 && !row.expanded));
        let unlisted = tree_rows(root, 0, &expanded, &BTreeMap::new());
        assert_eq!(unlisted.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn the_sidebar_shows_each_projects_trees() {
        let no_repos = |_: &Project| Vec::new();
        let model = sidebar_model(&state(p1()), &fixture_root, &no_repos);
        let [project] = model.projects.as_slice() else {
            panic!("one project");
        };
        assert!(project.current);
        assert_eq!(project.folder_count, 2);
        let paths: Vec<_> = project.tree.iter().map(|r| r.node.path.clone()).collect();
        assert_eq!(paths, [PathBuf::from(PANOPTES), PathBuf::from(PROTOTYPES)]);
        let other = sidebar_model(&state(Screen::Welcome), &fixture_root, &no_repos);
        assert!(!other.projects[0].current);
    }

    #[::core::prelude::v1::test]
    fn the_sidebar_lists_the_repositories_inside_each_project() {
        let home = FixtureHome::new();
        let mut project = fixtures::project();
        project.folders = vec![home.path("~/code/brenock")];
        let mut state = state(p1());
        state.snapshot.projects = vec![project];
        let repos = |project: &Project| panoptes_core::counts::repositories(&project.folders);
        let model = sidebar_model(&state, &fixture_root, &repos);
        let names: Vec<&str> = model.projects[0]
            .repositories
            .iter()
            .map(|node| node.name.as_str())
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
        assert!(
            model.projects[0]
                .repositories
                .iter()
                .all(|node| node.is_git && !node.has_children)
        );
        assert_eq!(
            model.projects[0].repositories[1].path,
            home.path("~/code/brenock/brenock.one.prototypes")
        );
    }

    #[::core::prelude::v1::test]
    fn the_page_has_a_board_per_repository_when_one_was_built() {
        let snapshot = fixtures::snapshot();
        let repos = vec![PathBuf::from(PANOPTES), PathBuf::from(PROTOTYPES)];
        let page = page_model(&snapshot.projects[0], &snapshot, None, &repos);
        assert_eq!((page.name.as_str(), page.folder_count), ("panoptes", 2));
        assert_eq!(page.selected_repo, None);
        assert_eq!(page.boards[0].board, Some(fixtures::panoptes_board()));
        assert_eq!(page.boards[1].folder, PathBuf::from(PROTOTYPES));
        assert_eq!(page.boards[1].board, None);
    }

    #[::core::prelude::v1::test]
    fn selecting_a_repository_shows_only_its_board() {
        let snapshot = fixtures::snapshot();
        let repos = vec![PathBuf::from(PANOPTES), PathBuf::from(PROTOTYPES)];
        let page = page_model(
            &snapshot.projects[0],
            &snapshot,
            Some(Path::new(PROTOTYPES)),
            &repos,
        );
        assert_eq!(page.selected_repo, Some(PathBuf::from(PROTOTYPES)));
        assert_eq!(page.boards.len(), 1);
        assert_eq!(page.boards[0].folder, PathBuf::from(PROTOTYPES));
        assert_eq!(page.boards[0].board, None);
    }

    #[::core::prelude::v1::test]
    fn stored_projects_save_and_reload() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("projects.json");
        let mut repo = StoredProjects(ProjectStore::open(path.clone()));
        let project = repo.add("One", vec![PathBuf::from(PANOPTES)]).unwrap();
        assert!(repo.add("  ", Vec::new()).is_err());
        assert_eq!(
            StoredProjects(ProjectStore::open(path.clone())).load(),
            std::slice::from_ref(&project)
        );
        repo.remove(&project.id).unwrap();
        assert!(repo.remove(&project.id).is_err());
        assert!(StoredProjects(ProjectStore::open(path)).load().is_empty());
    }

    /// A backend that polls on the test's thread, when the test asks.
    #[derive(Clone)]
    struct SyncLink {
        poller: Rc<RefCell<Poller>>,
        waiting: Rc<RefCell<VecDeque<Update>>>,
    }

    impl SyncLink {
        fn poll(&self) {
            let snapshot = self.poller.borrow_mut().poll();
            let update = Update {
                snapshot,
                outcome: None,
            };
            self.waiting.borrow_mut().push_back(update);
        }
    }

    impl Link for SyncLink {
        fn send(&self, command: Command) {
            let outcome = Some(self.poller.borrow_mut().run(command));
            let snapshot = self.poller.borrow_mut().poll();
            self.waiting
                .borrow_mut()
                .push_back(Update { snapshot, outcome });
        }

        fn try_recv(&self) -> Option<Update> {
            self.waiting.borrow_mut().pop_front()
        }
    }

    /// The real sources, with projects in `dir`.
    fn real_sources(dir: &Path) -> Sources {
        sources(dir.join("projects.json"))
    }

    struct Harness {
        ws: Entity<Workspace>,
        cx: VisualTestContext,
        link: SyncLink,
    }

    impl Harness {
        fn open(dir: &Path) -> Self {
            let link = SyncLink {
                poller: Rc::new(RefCell::new(Poller::new(real_sources(dir)))),
                waiting: Rc::default(),
            };
            let mut app = TestAppContext::single();
            app.update(|cx| {
                gpui_kit::init(cx);
                crate::theme::init(cx, None);
                ui::init(cx);
                crate::views::new_project::init(cx);
            });
            let boxed = Box::new(link.clone());
            let (ws, cx) = app.add_window_view(|window, cx| {
                Workspace::new(boxed, Box::new(tree::children), window, cx)
            });
            let mut harness = Self {
                ws,
                cx: cx.clone(),
                link,
            };
            harness.link.poll();
            harness.settle();
            harness
        }

        /// Lets the store take every waiting update.
        fn settle(&mut self) {
            self.cx.executor().advance_clock(Duration::from_millis(100));
            self.cx.run_until_parked();
        }

        fn act(&mut self, action: Action) {
            self.ws.update_in(&mut self.cx, |ws, window, cx| {
                (ws.dispatch.clone())(action, window, cx)
            });
            self.settle();
        }

        fn read<R>(&mut self, f: impl FnOnce(&Workspace, &App) -> R) -> R {
            self.ws.read_with(&self.cx, f)
        }
    }

    #[::core::prelude::v1::test]
    fn a_project_from_two_folders_shows_trees_and_the_board() {
        let home = FixtureHome::new();
        let dir = tempfile::tempdir().unwrap();
        let mut w = Harness::open(dir.path());
        assert_eq!(w.read(|ws, _| ws.sidebar_model.projects.len()), 0);

        w.act(Action::OpenNewProject);
        assert!(w.read(|ws, _| ws.new_project.is_some()));
        let panoptes = home.path("~/code/personal/panoptes");
        let prototypes = home.path("~/code/brenock/brenock.one.prototypes");
        let folders = vec![panoptes.clone(), prototypes.clone()];
        w.act(Action::CreateProject {
            name: "panoptes".into(),
            folders: folders.clone(),
        });
        w.act(Action::ToggleTree(panoptes.clone()));
        w.act(Action::ToggleTree(prototypes.clone()));

        let (model, page, open) = w.read(|ws, cx| {
            let crumb = crumb(&ws.store.read(cx).state);
            assert_eq!(crumb, "panoptes");
            (
                ws.sidebar_model.clone(),
                ws.page.clone(),
                ws.new_project.is_some(),
            )
        });
        assert!(!open);
        let project = &model.projects[0];
        assert!(project.current);
        let mut expected = Vec::new();
        for folder in &folders {
            expected.push((folder.clone(), 0));
            expected.extend(tree::children(folder).into_iter().map(|n| (n.path, 1)));
        }
        let rows: Vec<_> = project
            .tree
            .iter()
            .map(|r| (r.node.path.clone(), r.depth))
            .collect();
        assert_eq!(rows, expected);
        assert!(rows.iter().any(|(p, _)| p.ends_with("crates")));
        assert!(
            rows.iter()
                .any(|(p, _)| p.ends_with("brenock.one.prototypes/prototypes"))
        );

        let page = page.unwrap();
        assert_eq!((page.folder_count, page.repo_count), (2, 2));
        let text =
            std::fs::read_to_string(panoptes_fixtures::fixtures_dir().join("boards/panoptes.json"))
                .unwrap();
        let mut board: panoptes_core::model::CheckBoard = serde_json::from_str(&text).unwrap();
        board.repo = panoptes;
        assert_eq!(page.boards[0].board, Some(board));

        let project_id = w.read(|ws, cx| ws.store.read(cx).state.snapshot.projects[0].id.clone());
        w.act(Action::SelectRepository {
            project: project_id,
            repo: prototypes.clone(),
        });
        let (page, selected) = w.read(|ws, _| {
            (
                ws.page.clone().unwrap(),
                ws.sidebar_model.selected_repo.clone(),
            )
        });
        assert_eq!(selected, Some(prototypes.clone()));
        assert_eq!(page.selected_repo, Some(prototypes.clone()));
        assert_eq!(page.boards.len(), 1);
        assert_eq!(page.boards[0].folder, prototypes);
    }

    #[::core::prelude::v1::test]
    fn a_confirmed_remove_forgets_the_project_and_shows_the_next() {
        let home = FixtureHome::new();
        let dir = tempfile::tempdir().unwrap();
        let panoptes = home.path("~/code/personal/panoptes");
        let mut w = Harness::open(dir.path());
        for name in ["first", "second"] {
            w.act(Action::CreateProject {
                name: name.into(),
                folders: vec![panoptes.clone()],
            });
        }
        let ids = |w: &mut Harness| {
            w.read(|ws, cx| {
                let state = &ws.store.read(cx).state;
                state
                    .snapshot
                    .projects
                    .iter()
                    .map(|p| p.id.clone())
                    .collect::<Vec<_>>()
            })
        };
        let second = ids(&mut w)[1].clone();
        w.act(Action::AskRemoveProject(second.clone()));
        assert!(w.read(|ws, _| ws.page.as_ref().unwrap().confirm_remove));
        w.act(Action::RemoveProject(second));
        let first = ids(&mut w);
        assert_eq!(first.len(), 1);
        let (page, toast) = w.read(|ws, cx| {
            let toast = ws.store.read(cx).state.toast.clone().unwrap().text;
            (ws.page.clone().unwrap(), toast)
        });
        assert_eq!((page.name.as_str(), page.confirm_remove), ("first", false));
        assert_eq!(toast, "Removed second");
        assert!(panoptes.exists(), "the folder is left alone");
        let saved = ProjectStore::open(dir.path().join("projects.json"));
        assert_eq!(saved.projects().len(), 1);
    }
}
