//! The backend loop: polls the injected sources on a worker thread and sends
//! the app a whole [`Snapshot`] each time. The poll itself lives in
//! [`Poller`], so it is tested without a thread.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, SystemTime};

use panoptes_core::model::{
    CheckBoard, KnownFolder, Project, SessionInfo, SessionSource, Snapshot,
};

/// Where projects are kept. The wire-up backs it with the project store.
pub trait ProjectRepo: Send {
    /// Every saved project.
    fn load(&mut self) -> Vec<Project>;
    /// Saves a new project and returns it.
    fn add(&mut self, name: &str, folders: Vec<PathBuf>) -> Result<Project, String>;
}

/// Builds the folder index from every session.
pub type FolderIndexer = Box<dyn Fn(&[SessionInfo]) -> Vec<KnownFolder> + Send>;

/// Builds one repository's check board.
pub type BoardBuilder = Box<dyn Fn(&Path) -> CheckBoard + Send>;

/// Everything the backend reads, injected so tests can fake it.
pub struct Sources {
    pub sessions: Box<dyn SessionSource>,
    pub folders: FolderIndexer,
    pub boards: BoardBuilder,
    pub projects: Box<dyn ProjectRepo>,
}

/// What the app asks the backend to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    CreateProject { name: String, folders: Vec<PathBuf> },
}

/// One message from the backend: the snapshot, and the outcome of a command
/// when this snapshot answers one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Update {
    pub snapshot: Snapshot,
    pub created: Option<Result<Project, String>>,
}

/// The app's end of a backend, so the store can be driven by a fake.
pub trait Link {
    fn send(&self, command: Command);
    /// The next waiting update, without blocking.
    fn try_recv(&self) -> Option<Update>;
}

/// A built board and the mtimes of the files it was built from.
struct CachedBoard {
    board: CheckBoard,
    mtimes: Vec<Option<SystemTime>>,
}

/// Polls the sources into snapshots, rebuilding a board only when one of
/// the files it was built from changed.
pub struct Poller {
    sources: Sources,
    projects: Vec<Project>,
    boards: BTreeMap<PathBuf, CachedBoard>,
}

impl Poller {
    /// Loads the projects once; they reload after every command.
    pub fn new(mut sources: Sources) -> Self {
        let projects = sources.projects.load();
        Self {
            sources,
            projects,
            boards: BTreeMap::new(),
        }
    }

    /// Runs a command against the sources.
    pub fn run(&mut self, command: Command) -> Result<Project, String> {
        match command {
            Command::CreateProject { name, folders } => {
                let project = self.sources.projects.add(&name, folders)?;
                self.projects = self.sources.projects.load();
                Ok(project)
            }
        }
    }

    /// Rescans everything and returns the whole snapshot.
    pub fn poll(&mut self) -> Snapshot {
        let sessions = self.sources.sessions.scan();
        let folders = (self.sources.folders)(&sessions);
        let repos = repos(&self.projects);
        self.boards.retain(|repo, _| repos.contains(repo));
        for repo in repos {
            let fresh = self
                .boards
                .get(&repo)
                .is_some_and(|cached| cached.mtimes == mtimes(&repo, &cached.board.scanned));
            if !fresh {
                let board = (self.sources.boards)(&repo);
                let mtimes = mtimes(&repo, &board.scanned);
                self.boards.insert(repo, CachedBoard { board, mtimes });
            }
        }
        Snapshot {
            folders,
            sessions,
            projects: self.projects.clone(),
            boards: self
                .boards
                .iter()
                .map(|(repo, cached)| (repo.clone(), cached.board.clone()))
                .collect(),
        }
    }
}

/// Every git folder among the projects' folders, without repeats.
fn repos(projects: &[Project]) -> Vec<PathBuf> {
    let mut repos: Vec<PathBuf> = projects
        .iter()
        .flat_map(|p| &p.folders)
        .filter(|folder| folder.join(".git").exists())
        .cloned()
        .collect();
    repos.sort();
    repos.dedup();
    repos
}

/// The mtime of each scanned file, `None` for one that is gone.
fn mtimes(repo: &Path, scanned: &[PathBuf]) -> Vec<Option<SystemTime>> {
    scanned
        .iter()
        .map(|file| repo.join(file).metadata().and_then(|m| m.modified()).ok())
        .collect()
}

/// A running backend: a worker thread that polls every interval, and at
/// once after a command. Dropping it stops the thread.
pub struct Backend {
    commands: Sender<Command>,
    updates: Receiver<Update>,
}

impl Backend {
    /// Starts the worker thread; its first snapshot comes at once.
    pub fn start(sources: Sources, interval: Duration) -> Self {
        let (commands, inbox) = mpsc::channel();
        let (outbox, updates) = mpsc::channel();
        thread::spawn(move || work(Poller::new(sources), &inbox, &outbox, interval));
        Self { commands, updates }
    }
}

impl Link for Backend {
    fn send(&self, command: Command) {
        let _ = self.commands.send(command);
    }

    fn try_recv(&self) -> Option<Update> {
        self.updates.try_recv().ok()
    }
}

/// The worker thread: poll, send, wait for a command or the interval.
fn work(mut poller: Poller, inbox: &Receiver<Command>, outbox: &Sender<Update>, every: Duration) {
    let mut created = None;
    loop {
        let snapshot = poller.poll();
        if outbox.send(Update { snapshot, created }).is_err() {
            return;
        }
        created = match inbox.recv_timeout(every) {
            Ok(command) => Some(poller.run(command)),
            Err(RecvTimeoutError::Timeout) => None,
            Err(RecvTimeoutError::Disconnected) => return,
        };
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs::File;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use panoptes_core::model::ProjectId;

    struct FakeSessions;

    impl SessionSource for FakeSessions {
        fn scan(&mut self) -> Vec<SessionInfo> {
            crate::fixtures::sessions()
        }
    }

    /// Projects kept in memory.
    struct MemoryProjects(Vec<Project>);

    impl ProjectRepo for MemoryProjects {
        fn load(&mut self) -> Vec<Project> {
            self.0.clone()
        }

        fn add(&mut self, name: &str, folders: Vec<PathBuf>) -> Result<Project, String> {
            if name.is_empty() {
                return Err("a project needs a name".into());
            }
            let project = Project {
                id: ProjectId(format!("p{}", self.0.len())),
                name: name.into(),
                folders,
                created_at: 0,
            };
            self.0.push(project.clone());
            Ok(project)
        }
    }

    /// Fake sources whose board builder counts its builds and reads the
    /// file `hook` in each repository.
    pub(crate) fn fake_sources(projects: Vec<Project>, builds: Arc<AtomicUsize>) -> Sources {
        Sources {
            sessions: Box::new(FakeSessions),
            folders: Box::new(|_| crate::fixtures::folders()),
            boards: Box::new(move |repo| {
                builds.fetch_add(1, Ordering::SeqCst);
                CheckBoard {
                    repo: repo.to_path_buf(),
                    columns: Vec::new(),
                    summary: Default::default(),
                    scanned: vec![PathBuf::from("hook")],
                }
            }),
            projects: Box::new(MemoryProjects(projects)),
        }
    }

    fn project(folders: Vec<PathBuf>) -> Project {
        Project {
            id: ProjectId("one".into()),
            name: "One".into(),
            folders,
            created_at: 0,
        }
    }

    #[test]
    fn a_board_is_rebuilt_only_when_a_scanned_file_changes() {
        let dir = tempfile::tempdir().unwrap();
        let repo = dir.path().join("repo");
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        std::fs::write(repo.join("hook"), "x").unwrap();
        let plain = dir.path().join("plain");
        std::fs::create_dir_all(&plain).unwrap();
        let builds = Arc::new(AtomicUsize::new(0));
        let projects = vec![project(vec![repo.clone(), plain])];
        let mut poller = Poller::new(fake_sources(projects, builds.clone()));

        let snapshot = poller.poll();
        assert_eq!(snapshot.boards.keys().collect::<Vec<_>>(), [&repo]);
        assert_eq!(snapshot.sessions, crate::fixtures::sessions());
        assert_eq!(snapshot.folders, crate::fixtures::folders());
        poller.poll();
        assert_eq!(builds.load(Ordering::SeqCst), 1, "nothing changed");

        let later = SystemTime::now() + Duration::from_secs(60);
        File::options()
            .write(true)
            .open(repo.join("hook"))
            .unwrap()
            .set_modified(later)
            .unwrap();
        poller.poll();
        assert_eq!(builds.load(Ordering::SeqCst), 2, "the hook changed");

        std::fs::remove_file(repo.join("hook")).unwrap();
        poller.poll();
        poller.poll();
        assert_eq!(builds.load(Ordering::SeqCst), 3, "the hook went away");
    }

    #[test]
    fn a_created_project_is_in_the_next_snapshot_and_its_repo_gets_a_board() {
        let dir = tempfile::tempdir().unwrap();
        File::create(dir.path().join(".git")).unwrap();
        let builds = Arc::new(AtomicUsize::new(0));
        let mut poller = Poller::new(fake_sources(Vec::new(), builds));
        assert!(poller.poll().projects.is_empty());
        let command = Command::CreateProject {
            name: "New".into(),
            folders: vec![dir.path().to_path_buf()],
        };
        let created = poller.run(command).unwrap();
        let snapshot = poller.poll();
        assert_eq!(snapshot.projects, [created]);
        assert!(snapshot.boards.contains_key(dir.path()));
    }

    #[test]
    fn the_thread_answers_a_command_with_a_snapshot() {
        let builds = Arc::new(AtomicUsize::new(0));
        let backend = Backend::start(fake_sources(Vec::new(), builds), Duration::from_secs(60));
        let first = backend.updates.recv().unwrap();
        assert_eq!(first.created, None);
        backend.send(Command::CreateProject {
            name: "New".into(),
            folders: Vec::new(),
        });
        let update = backend.updates.recv().unwrap();
        let project = update.created.unwrap().unwrap();
        assert_eq!(update.snapshot.projects, [project]);
    }
}
