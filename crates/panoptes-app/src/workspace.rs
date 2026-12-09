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
use panoptes_core::model::{Project, ProjectId, SessionSource, SessionState, Snapshot, TreeNode};
use panoptes_core::ownership::{counts, sessions_of};
use panoptes_core::store::ProjectStore;
use panoptes_core::{folders, tree};

use crate::backend::{Link, ProjectRepo, Sources};
use crate::state::{
    Action, Dispatch, FolderBoard, NewProjectModel, ProjectPage, Screen, SidebarModel,
    SidebarProject, TreeRow,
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

/// The real sources: `sessions`, the folder index, the check scanners and
/// the project store saved at `store`.
pub fn sources(sessions: Box<dyn SessionSource>, store: PathBuf) -> Sources {
    Sources {
        sessions,
        folders: Box::new(folders::index),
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

/// The sidebar: every project with its counts, its folder trees and the
/// running sessions it owns. The count still covers every owned session. `root` gives each project folder's top node.
pub fn sidebar_model(state: &State, home: &Path, root: &dyn Fn(&Path) -> TreeNode) -> SidebarModel {
    let snapshot = &state.snapshot;
    let projects = snapshot
        .projects
        .iter()
        .map(|project| {
            let owned = sessions_of(&snapshot.sessions, &project.folders, home);
            let session_count = count(owned.len());
            let sessions = owned
                .into_iter()
                .filter(|s| s.state == SessionState::Running)
                .cloned()
                .collect();
            SidebarProject {
                id: project.id.clone(),
                name: project.name.clone(),
                folder_count: count(project.folders.len()),
                session_count,
                current: state.screen == Screen::Project(project.id.clone()),
                tree: project
                    .folders
                    .iter()
                    .flat_map(|f| tree_rows(root(f), 0, &state.expanded, &state.children))
                    .collect(),
                sessions,
            }
        })
        .collect();
    SidebarModel { projects }
}

/// The new-project view over the snapshot's folders. Its live line counts
/// the snapshot's sessions the checked folders own.
pub fn new_project_model(snapshot: &Snapshot, home: &Path, now: i64) -> NewProjectModel {
    let sessions = snapshot.sessions.clone();
    let home = home.to_path_buf();
    NewProjectModel {
        folders: snapshot.folders.clone(),
        now,
        count_sessions: Rc::new(move |folders| count(sessions_of(&sessions, folders, &home).len())),
    }
}

/// A project's page: its counts and one board per folder, `None` for a
/// folder the backend has no board for.
pub fn page_model(project: &Project, snapshot: &Snapshot, home: &Path) -> ProjectPage {
    let counts = counts(project, &snapshot.sessions, home);
    ProjectPage {
        id: project.id.clone(),
        name: project.name.clone(),
        folder_count: counts.folders,
        repo_count: counts.repos,
        boards: project
            .folders
            .iter()
            .map(|folder| FolderBoard {
                folder: folder.clone(),
                board: snapshot.boards.get(folder).cloned(),
            })
            .collect(),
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
    home: PathBuf,
    /// Each project folder's top tree node, read once.
    roots: HashMap<PathBuf, TreeNode>,
    sidebar_model: SidebarModel,
    page: Option<ProjectPage>,
    /// Whether a snapshot with projects has arrived yet.
    picked: bool,
    _observe: Subscription,
}

impl Workspace {
    /// The root over a backend `link`, listing trees with `list`. `home` is
    /// the home folder, which owns only the sessions started in it.
    pub fn new(
        link: Box<dyn Link>,
        list: TreeLister,
        home: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = cx.new(|cx| AppStore::new(link, list, cx));
        let target = store.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, cx| {
            target.update(cx, |store, cx| store.dispatch(action, cx));
        });
        let sidebar = cx.new(|cx| Sidebar::new(dispatch.clone(), cx));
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
            home,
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
        self.sidebar_model = sidebar_model(&state, &self.home, &root);
        let model = self.sidebar_model.clone();
        self.sidebar
            .update(cx, |sidebar, cx| sidebar.set_model(model, cx));
        self.page = match &state.screen {
            Screen::Project(id) => state
                .snapshot
                .projects
                .iter()
                .find(|p| &p.id == id)
                .map(|p| ProjectPage {
                    confirm_remove: state.confirm_remove.as_ref() == Some(&p.id),
                    ..page_model(p, &state.snapshot, &self.home)
                }),
            _ => None,
        };
        if state.screen == Screen::NewProject {
            self.show_new_project(&state.snapshot, window, cx);
        } else if self.new_project.take().is_some() {
            window.focus(&self.focus, cx);
        }
        cx.notify();
    }

    /// Opens the new-project view, or hands the open one a newer model.
    fn show_new_project(
        &mut self,
        snapshot: &Snapshot,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let model = new_project_model(snapshot, &self.home, now_ms());
        match &self.new_project {
            Some(view) => view.update(cx, |view, cx| view.set_model(model, cx)),
            None => {
                let dispatch = self.dispatch.clone();
                let view = cx.new(|cx| NewProjectView::new(model, dispatch, window, cx));
                self.new_project = Some(view);
            }
        }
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
    use std::time::Instant;

    use panoptes_core::model::{ProjectId, SessionInfo, SessionState};
    use panoptes_harness::fixtures::FixtureHome;
    use panoptes_pi::PiSource;

    use super::*;
    use crate::backend::{Backend, Command, Poller, Update};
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

    fn ids(sessions: &[SessionInfo]) -> Vec<&str> {
        sessions.iter().map(|s| s.id.as_str()).collect()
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
    fn the_sidebar_shows_each_projects_trees_and_owned_sessions() {
        let home = Path::new(fixtures::HOME);
        let model = sidebar_model(&state(p1()), home, &fixture_root);
        let [project] = model.projects.as_slice() else {
            panic!("one project");
        };
        assert!(project.current);
        assert_eq!((project.folder_count, project.session_count), (2, 3));
        assert_eq!(ids(&project.sessions), ["01a255d6"]);
        let paths: Vec<_> = project.tree.iter().map(|r| r.node.path.clone()).collect();
        assert_eq!(paths, [PathBuf::from(PANOPTES), PathBuf::from(PROTOTYPES)]);
        let other = sidebar_model(&state(Screen::Welcome), home, &fixture_root);
        assert!(!other.projects[0].current);
    }

    #[::core::prelude::v1::test]
    fn the_new_project_model_counts_sessions_the_checked_folders_own() {
        let model = new_project_model(&fixtures::snapshot(), Path::new(fixtures::HOME), 7);
        assert_eq!(model.folders, fixtures::folders());
        assert_eq!(model.now, 7);
        let count = |paths: &[&str]| {
            (model.count_sessions)(&paths.iter().map(PathBuf::from).collect::<Vec<_>>())
        };
        assert_eq!(count(&[PANOPTES]), 2);
        assert_eq!(count(&[PANOPTES, PROTOTYPES]), 3);
        assert_eq!(
            count(&[fixtures::HOME]),
            3,
            "home owns only its own sessions"
        );
        assert_eq!(count(&[]), 0);
    }

    #[::core::prelude::v1::test]
    fn the_page_has_a_board_per_folder_when_one_was_built() {
        let snapshot = fixtures::snapshot();
        let page = page_model(&snapshot.projects[0], &snapshot, Path::new(fixtures::HOME));
        assert_eq!((page.name.as_str(), page.folder_count), ("panoptes", 2));
        assert_eq!(page.boards[0].board, Some(fixtures::panoptes_board()));
        assert_eq!(page.boards[1].folder, PathBuf::from(PROTOTYPES));
        assert_eq!(page.boards[1].board, None);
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

    /// The real sources over a fixture home, with projects in `dir`.
    fn real_sources(home: &FixtureHome, dir: &Path) -> Sources {
        let sessions = Box::new(PiSource::new(home.sessions_dir()));
        sources(sessions, dir.join("projects.json"))
    }

    /// Writes a new one-prompt Pi session started in `cwd`.
    fn new_session(home: &FixtureHome, id: &str, cwd: &Path) {
        let folder = home
            .session_file("01a2510f")
            .parent()
            .unwrap()
            .to_path_buf();
        let header = serde_json::json!({
            "type": "session", "version": 3, "id": id,
            "timestamp": "2026-12-09T10:00:00.000Z", "cwd": cwd,
        });
        let prompt = serde_json::json!({
            "type": "message", "id": format!("{id}-u0"), "parentId": null,
            "timestamp": "2026-12-09T10:00:00.000Z",
            "message": {"role": "user", "content": [{"type": "text", "text": "new work"}]},
        });
        let file = folder.join(format!("2026-12-09T10-00-00-000Z_{id}.jsonl"));
        std::fs::write(file, format!("{header}\n{prompt}\n")).unwrap();
    }

    fn state_of(sessions: &[SessionInfo], id: &str) -> Option<SessionState> {
        sessions.iter().find(|s| s.id == id).map(|s| s.state)
    }

    struct Harness {
        ws: Entity<Workspace>,
        cx: VisualTestContext,
        link: SyncLink,
    }

    impl Harness {
        fn open(home: &FixtureHome, dir: &Path) -> Self {
            let link = SyncLink {
                poller: Rc::new(RefCell::new(Poller::new(real_sources(home, dir)))),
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
            let path = home.home().to_path_buf();
            let (ws, cx) = app.add_window_view(|window, cx| {
                Workspace::new(boxed, Box::new(tree::children), path, window, cx)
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
    fn a_project_from_two_folders_shows_trees_sessions_and_the_board() {
        let home = FixtureHome::new();
        let dir = tempfile::tempdir().unwrap();
        let mut w = Harness::open(&home, dir.path());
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
        assert_eq!(project.session_count, 28);
        assert!(
            project
                .sessions
                .iter()
                .all(|s| s.state == SessionState::Running)
        );

        let page = page.unwrap();
        assert_eq!((page.folder_count, page.repo_count), (2, 2));
        let text = std::fs::read_to_string(
            panoptes_harness::fixtures::fixtures_dir().join("boards/panoptes.json"),
        )
        .unwrap();
        let mut board: panoptes_core::model::CheckBoard = serde_json::from_str(&text).unwrap();
        board.repo = panoptes;
        assert_eq!(page.boards[0].board, Some(board));
    }

    #[::core::prelude::v1::test]
    fn a_confirmed_remove_forgets_the_project_and_shows_the_next() {
        let home = FixtureHome::new();
        let dir = tempfile::tempdir().unwrap();
        let panoptes = home.path("~/code/personal/panoptes");
        let mut w = Harness::open(&home, dir.path());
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

    #[::core::prelude::v1::test]
    fn the_next_poll_shows_a_touched_or_new_session_and_hides_idle_ones() {
        let home = FixtureHome::new();
        let dir = tempfile::tempdir().unwrap();
        let panoptes = home.path("~/code/personal/panoptes");
        let mut w = Harness::open(&home, dir.path());
        w.act(Action::CreateProject {
            name: "panoptes".into(),
            folders: vec![panoptes.clone()],
        });
        let sessions =
            |w: &mut Harness| w.read(|ws, _| ws.sidebar_model.projects[0].sessions.clone());
        assert_eq!(state_of(&sessions(&mut w), "01a2510f"), None);

        home.touch("01a2510f");
        new_session(&home, "feedbeef", &panoptes.join("crates"));
        w.link.poll();
        w.settle();
        let now = sessions(&mut w);
        assert_eq!(state_of(&now, "01a2510f"), Some(SessionState::Running));
        assert_eq!(state_of(&now, "feedbeef"), Some(SessionState::Running));
    }

    #[::core::prelude::v1::test]
    fn the_running_backend_shows_a_new_session_within_four_seconds() {
        let home = FixtureHome::new();
        let dir = tempfile::tempdir().unwrap();
        let backend = Backend::start(real_sources(&home, dir.path()), POLL_EVERY);
        let next = |deadline: Instant| loop {
            if let Some(update) = backend.try_recv() {
                return Some(update.snapshot);
            }
            if Instant::now() > deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        assert!(next(Instant::now() + Duration::from_secs(4)).is_some());
        new_session(&home, "feedbeef", &home.path("~/code/personal/panoptes"));
        let written = Instant::now();
        let deadline = written + Duration::from_secs(4);
        let seen = std::iter::from_fn(|| next(deadline))
            .any(|s| state_of(&s.sessions, "feedbeef") == Some(SessionState::Running));
        assert!(seen, "the new session appeared");
        assert!(written.elapsed() < Duration::from_secs(4));
    }
}
