//! App state: the latest snapshot and the user's actions. [`State`] holds
//! the pure transitions; [`AppStore`] is the GPUI entity that feeds it the
//! backend's updates and sends it the user's actions.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui_kit::{Context, Task};
use panoptes_core::model::{ProjectId, Snapshot, TreeNode};

use crate::backend::{Command, Link, Outcome, Update};
use crate::state::{Action, Screen};

/// Lists a folder's children for the sidebar tree.
pub type TreeLister = Box<dyn Fn(&Path) -> Vec<TreeNode>>;

/// How often the store takes the backend's waiting updates.
const PULL_EVERY: Duration = Duration::from_millis(100);

/// How long a toast stays.
pub const TOAST_FOR: Duration = Duration::from_millis(2200);

/// A short message at the bottom of the window. `id` tells toasts apart, so
/// an old one's timer never clears a newer one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Toast {
    pub text: String,
    pub id: u64,
}

/// Everything the app shows, apart from what views keep themselves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct State {
    pub snapshot: Snapshot,
    pub screen: Screen,
    /// Expanded folders in the sidebar tree.
    pub expanded: BTreeSet<PathBuf>,
    /// Children of each folder listed so far.
    pub children: BTreeMap<PathBuf, Vec<TreeNode>>,
    /// The project waiting for the user to confirm its removal.
    pub confirm_remove: Option<ProjectId>,
    /// The repository whose checks the project page shows, if one is
    /// selected.
    pub selected_repo: Option<PathBuf>,
    pub toast: Option<Toast>,
    toasts: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            snapshot: Snapshot::default(),
            screen: Screen::Welcome,
            expanded: BTreeSet::new(),
            children: BTreeMap::new(),
            confirm_remove: None,
            selected_repo: None,
            toast: None,
            toasts: 0,
        }
    }
}

impl State {
    /// Applies an action; returns the command it sends the backend, if any.
    pub fn apply(
        &mut self,
        action: Action,
        list: &dyn Fn(&Path) -> Vec<TreeNode>,
    ) -> Option<Command> {
        if !matches!(action, Action::ToggleTree(_)) {
            self.confirm_remove = None;
        }
        match action {
            Action::OpenNewProject => self.screen = Screen::NewProject,
            Action::LeaveNewProject => self.screen = self.home(),
            Action::CreateProject { name, folders } => {
                return Some(Command::CreateProject { name, folders });
            }
            Action::SelectProject(id) => {
                self.screen = Screen::Project(id);
                self.selected_repo = None;
            }
            Action::SelectRepository { project, repo } => {
                self.screen = Screen::Project(project);
                self.selected_repo = Some(repo);
            }
            Action::ToggleTree(folder) => {
                if !self.expanded.remove(&folder) {
                    if !self.children.contains_key(&folder) {
                        self.children.insert(folder.clone(), list(&folder));
                    }
                    self.expanded.insert(folder);
                }
            }
            Action::AskRemoveProject(id) => self.confirm_remove = Some(id),
            Action::CancelRemoveProject => {}
            Action::RemoveProject(id) => return Some(Command::RemoveProject(id)),
        }
        None
    }

    /// Takes in a backend update: a created project is selected and
    /// toasted, a removed one toasted. When the shown project is gone, the
    /// first remaining one is shown. Returns the id of the toast it showed,
    /// if any.
    pub fn receive(&mut self, update: Update) -> Option<u64> {
        self.snapshot = update.snapshot;
        if let Screen::Project(id) = &self.screen
            && !self.snapshot.projects.iter().any(|p| &p.id == id)
        {
            self.screen = self.home();
            self.selected_repo = None;
        }
        let text = match update.outcome? {
            Outcome::Created(Ok(project)) => {
                let text = format!("Created {}", project.name);
                self.screen = Screen::Project(project.id);
                self.selected_repo = None;
                text
            }
            Outcome::Created(Err(error)) => format!("Could not create the project: {error}"),
            Outcome::Removed(Ok(name)) => format!("Removed {name}"),
            Outcome::Removed(Err(error)) => format!("Could not remove the project: {error}"),
        };
        self.toasts += 1;
        self.toast = Some(Toast {
            text,
            id: self.toasts,
        });
        Some(self.toasts)
    }

    /// Clears the toast if it is still the one with `id`.
    pub fn clear_toast(&mut self, id: u64) -> bool {
        let current = self.toast.as_ref().is_some_and(|t| t.id == id);
        if current {
            self.toast = None;
        }
        current
    }

    /// Where Back goes: the first project, or the welcome screen.
    fn home(&self) -> Screen {
        self.snapshot
            .projects
            .first()
            .map_or(Screen::Welcome, |p| Screen::Project(p.id.clone()))
    }
}

/// The app's state as a GPUI entity, connected to a backend.
pub struct AppStore {
    pub state: State,
    link: Box<dyn Link>,
    list: TreeLister,
    _pull: Task<()>,
}

impl AppStore {
    /// Starts taking the backend's updates every [`PULL_EVERY`].
    pub fn new(link: Box<dyn Link>, list: TreeLister, cx: &mut Context<Self>) -> Self {
        let pull = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PULL_EVERY).await;
                if this.update(cx, |store, cx| store.pull(cx)).is_err() {
                    return;
                }
            }
        });
        Self {
            state: State::default(),
            link,
            list,
            _pull: pull,
        }
    }

    /// Applies a user action.
    pub fn dispatch(&mut self, action: Action, cx: &mut Context<Self>) {
        if let Some(command) = self.state.apply(action, &self.list) {
            self.link.send(command);
        }
        cx.notify();
    }

    /// Applies every waiting update.
    fn pull(&mut self, cx: &mut Context<Self>) {
        let mut changed = false;
        while let Some(update) = self.link.try_recv() {
            changed = true;
            if let Some(id) = self.state.receive(update) {
                self.clear_toast_later(id, cx);
            }
        }
        if changed {
            cx.notify();
        }
    }

    fn clear_toast_later(&self, id: u64, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(TOAST_FOR).await;
            let _ = this.update(cx, |store, cx| {
                if store.state.clear_toast(id) {
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::AtomicUsize;

    use gpui_kit::{AppContext, TestAppContext};
    use panoptes_core::model::{Project, ProjectId};

    use crate::backend::Poller;
    use crate::backend::tests::fake_sources;

    fn no_children(_: &Path) -> Vec<TreeNode> {
        Vec::new()
    }

    fn project(id: &str, name: &str) -> Project {
        Project {
            id: ProjectId(id.into()),
            name: name.into(),
            folders: Vec::new(),
            created_at: 0,
        }
    }

    #[test]
    fn new_project_opens_and_back_goes_home() {
        let mut state = State::default();
        assert_eq!(state.apply(Action::OpenNewProject, &no_children), None);
        assert_eq!(state.screen, Screen::NewProject);
        state.apply(Action::LeaveNewProject, &no_children);
        assert_eq!(state.screen, Screen::Welcome);

        state.snapshot.projects = vec![project("a", "A"), project("b", "B")];
        state.apply(Action::OpenNewProject, &no_children);
        state.apply(Action::LeaveNewProject, &no_children);
        assert_eq!(state.screen, Screen::Project(ProjectId("a".into())));
        state.apply(Action::SelectProject(ProjectId("b".into())), &no_children);
        assert_eq!(state.screen, Screen::Project(ProjectId("b".into())));
    }

    #[test]
    fn selecting_a_repository_shows_its_project_and_checks() {
        let mut state = State::default();
        let a = ProjectId("a".into());
        let b = ProjectId("b".into());
        let repo = PathBuf::from("/b/child");
        state.snapshot.projects = vec![project("a", "A"), project("b", "B")];
        state.apply(Action::SelectProject(a.clone()), &no_children);
        state.apply(
            Action::SelectRepository {
                project: b.clone(),
                repo: repo.clone(),
            },
            &no_children,
        );
        assert_eq!(state.screen, Screen::Project(b));
        assert_eq!(state.selected_repo, Some(repo));
        state.apply(Action::SelectProject(a), &no_children);
        assert_eq!(state.selected_repo, None);
    }

    #[test]
    fn create_project_becomes_a_command() {
        let mut state = State::default();
        let folders = vec![PathBuf::from("/x")];
        let action = Action::CreateProject {
            name: "X".into(),
            folders: folders.clone(),
        };
        let command = Command::CreateProject {
            name: "X".into(),
            folders,
        };
        assert_eq!(state.apply(action, &no_children), Some(command));
    }

    #[test]
    fn a_folder_lists_its_children_on_first_expand_only() {
        let calls = RefCell::new(0);
        let list = |folder: &Path| {
            *calls.borrow_mut() += 1;
            crate::fixtures::children(folder)
        };
        let folder = crate::fixtures::path("~/code/panoptes");
        let mut state = State::default();
        state.apply(Action::ToggleTree(folder.clone()), &list);
        assert!(state.expanded.contains(&folder));
        assert_eq!(state.children[&folder], crate::fixtures::children(&folder));
        state.apply(Action::ToggleTree(folder.clone()), &list);
        assert!(state.expanded.is_empty());
        state.apply(Action::ToggleTree(folder.clone()), &list);
        assert_eq!(*calls.borrow(), 1);
    }

    #[test]
    fn a_created_project_is_selected_and_toasted_until_cleared() {
        let mut state = State::default();
        let created = project("n", "New");
        let snapshot = Snapshot {
            projects: vec![created.clone()],
            ..Snapshot::default()
        };
        let id = state.receive(Update {
            snapshot,
            outcome: Some(Outcome::Created(Ok(created))),
        });
        assert_eq!(state.screen, Screen::Project(ProjectId("n".into())));
        assert_eq!(state.toast.as_ref().unwrap().text, "Created New");
        let failed = Update {
            snapshot: state.snapshot.clone(),
            outcome: Some(Outcome::Created(Err("no".into()))),
        };
        state.receive(failed).unwrap();
        assert!(!state.clear_toast(id.unwrap()), "an old timer");
        assert!(state.toast.is_some());
    }

    #[test]
    fn a_selected_project_that_disappears_goes_back_to_welcome() {
        let mut state = State {
            screen: Screen::Project(ProjectId("gone".into())),
            ..State::default()
        };
        let update = Update {
            snapshot: Snapshot::default(),
            outcome: None,
        };
        assert_eq!(state.receive(update), None);
        assert_eq!(state.screen, Screen::Welcome);
    }

    #[test]
    fn remove_asks_first_and_any_other_action_cancels() {
        let mut state = State::default();
        let a = ProjectId("a".into());
        state.snapshot.projects = vec![project("a", "A"), project("b", "B")];
        state.apply(Action::SelectProject(a.clone()), &no_children);
        assert_eq!(
            state.apply(Action::AskRemoveProject(a.clone()), &no_children),
            None
        );
        assert_eq!(state.confirm_remove, Some(a.clone()));
        state.apply(Action::CancelRemoveProject, &no_children);
        assert_eq!(state.confirm_remove, None);
        state.apply(Action::AskRemoveProject(a.clone()), &no_children);
        state.apply(Action::OpenNewProject, &no_children);
        assert_eq!(state.confirm_remove, None);
        state.apply(Action::AskRemoveProject(a.clone()), &no_children);
        let command = state.apply(Action::RemoveProject(a.clone()), &no_children);
        assert_eq!(command, Some(Command::RemoveProject(a)));
        assert_eq!(state.confirm_remove, None);
    }

    #[test]
    fn a_removed_project_is_toasted_and_the_next_one_shown() {
        let mut state = State {
            screen: Screen::Project(ProjectId("a".into())),
            ..State::default()
        };
        let update = Update {
            snapshot: Snapshot {
                projects: vec![project("b", "B")],
                ..Snapshot::default()
            },
            outcome: Some(Outcome::Removed(Ok("A".into()))),
        };
        state.receive(update).unwrap();
        assert_eq!(state.screen, Screen::Project(ProjectId("b".into())));
        assert_eq!(state.toast.as_ref().unwrap().text, "Removed A");
    }

    /// A backend that runs the poller at once, on the test's thread.
    struct FakeLink {
        poller: RefCell<Poller>,
        waiting: RefCell<Vec<Update>>,
    }

    impl Link for FakeLink {
        fn send(&self, command: Command) {
            let outcome = Some(self.poller.borrow_mut().run(command));
            let snapshot = self.poller.borrow_mut().poll();
            self.waiting.borrow_mut().push(Update { snapshot, outcome });
        }

        fn try_recv(&self) -> Option<Update> {
            let mut waiting = self.waiting.borrow_mut();
            (!waiting.is_empty()).then(|| waiting.remove(0))
        }
    }

    #[test]
    fn create_project_through_the_store_shows_the_new_project() {
        let mut app = TestAppContext::single();
        let poller = Poller::new(fake_sources(Vec::new(), Arc::new(AtomicUsize::new(0))));
        let link = FakeLink {
            poller: RefCell::new(poller),
            waiting: RefCell::new(Vec::new()),
        };
        let store = app.new(|cx| AppStore::new(Box::new(link), Box::new(no_children), cx));
        let folders = vec![crate::fixtures::path("~/code/panoptes")];
        store.update(&mut app, |store, cx| {
            store.dispatch(Action::OpenNewProject, cx);
            let name = "Panoptes".to_string();
            let folders = folders.clone();
            store.dispatch(Action::CreateProject { name, folders }, cx);
        });
        app.executor().advance_clock(PULL_EVERY);
        app.run_until_parked();
        store.read_with(&app, |store, _| {
            let projects = &store.state.snapshot.projects;
            assert_eq!(projects.len(), 1);
            assert_eq!(projects[0].folders, folders);
            assert_eq!(store.state.screen, Screen::Project(projects[0].id.clone()));
            assert_eq!(store.state.toast.as_ref().unwrap().text, "Created Panoptes");
        });
        app.executor().advance_clock(TOAST_FOR);
        app.run_until_parked();
        store.read_with(&app, |store, _| assert_eq!(store.state.toast, None));
    }
}
