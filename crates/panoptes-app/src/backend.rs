//! The bridge between GPUI and `panoptes-core`: a tokio runtime that runs
//! every [`Service`] call, and a channel that carries session events back
//! to the UI thread.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::Context as _;
use panoptes_core::eventlog::{self, EventLog, LogSnapshot};
use panoptes_core::features::{Feature, FeatureFlag};
use panoptes_core::service::{Service, ServiceError, SessionEvent};
use panoptes_core::store::{Preferences, Store};
use panoptes_harness::Harness;
use panoptes_pi::PiHarness;
use tokio::sync::{mpsc, oneshot};

/// The app's bundle identifier, which names its data folder. It is the one
/// the Tauri app used, so an update keeps the existing store and lanes.
const IDENTIFIER: &str = "dev.panoptes.app";

pub struct Backend {
    runtime: tokio::runtime::Runtime,
    service: Arc<Service>,
    /// Harnesses that could not be loaded, and why.
    pub harness_errors: Vec<String>,
    /// Set when the Pi found is a version Panoptes does not support.
    pub unsupported: Option<String>,
    /// Where the event log is written.
    pub logs_dir: PathBuf,
}

pub struct Started {
    pub backend: Arc<Backend>,
    pub events: mpsc::UnboundedReceiver<SessionEvent>,
    /// Loaded before the first frame so the saved appearance applies at once.
    pub preferences: Preferences,
}

impl Backend {
    /// Opens the store and loads the harnesses. A store that can't be read
    /// stops the app with an error, never a silent fresh start.
    pub fn start() -> anyhow::Result<Started> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .thread_name("panoptes-core")
            .build()
            .context("Could not start the backend runtime")?;
        let paths = Paths::resolve()?;
        let store = Store::open(&paths.data_dir)?;
        let preferences = store.preferences()?;

        let mut harnesses: Vec<Arc<dyn Harness>> = Vec::new();
        let mut harness_errors = Vec::new();
        let mut harness_info = Vec::new();
        let mut unsupported = None;
        match panoptes_pi::locate(bundled_pi().as_deref()) {
            Ok(install) => {
                harness_info.push(serde_json::json!({"id": "pi", "version": install.version}));
                if !install.is_supported() {
                    unsupported = Some(format!(
                        "Pi {} is not a supported version. Expect problems.",
                        install.version
                    ));
                }
                harnesses.push(Arc::new(PiHarness::new(install)));
            }
            Err(error) => harness_errors.push(format!("{error:#}")),
        }

        let (sender, events) = mpsc::unbounded_channel();
        let service = {
            let _runtime = runtime.enter();
            Service::new(
                harnesses,
                store,
                paths.lanes_root,
                Arc::new(move |event| {
                    let _ = sender.send(event);
                }),
            )
        };
        let logs_dir = paths.data_dir.join("logs");
        let log = EventLog::open(&logs_dir);
        log.record(
            "appStarted",
            serde_json::json!({
                "version": env!("CARGO_PKG_VERSION"),
                "shell": "gpui",
                "harnesses": harness_info,
                "harnessErrors": harness_errors,
            }),
        );
        let service = service.with_event_log(log);
        if let Err(error) = runtime.block_on(service.reconcile_turns()) {
            eprintln!("Could not reconcile turn checkpoints: {error:#}");
        }
        sweep_check_trees(&runtime, &service, &paths.checks_root);
        let service = Arc::new(service);
        Ok(Started {
            backend: Arc::new(Self {
                runtime,
                service,
                harness_errors,
                unsupported,
                logs_dir,
            }),
            events,
            preferences,
        })
    }

    /// Runs a service call on the backend runtime. The returned future can
    /// be awaited on any executor, GPUI's included.
    pub fn call<F, Fut, T>(
        &self,
        call: F,
    ) -> impl Future<Output = anyhow::Result<T>> + use<F, Fut, T>
    where
        F: FnOnce(Arc<Service>) -> Fut,
        Fut: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let (answer, answered) = oneshot::channel();
        let work = call(self.service.clone());
        self.runtime.spawn(async move {
            let _ = answer.send(work.await);
        });
        async move {
            answered
                .await
                .context("The backend stopped before answering")
        }
    }

    /// Reads retained diagnostics off the UI thread. The log remains local.
    pub fn read_logs(&self) -> impl Future<Output = LogSnapshot> + use<> {
        let (answer, answered) = oneshot::channel();
        let dir = self.logs_dir.clone();
        self.runtime.spawn(async move {
            let result = tokio::task::spawn_blocking(move || eventlog::read(&dir))
                .await
                .unwrap_or_else(|error| LogSnapshot {
                    events: Vec::new(),
                    errors: vec![format!("Could not read logs: {error}")],
                });
            let _ = answer.send(result);
        });
        async move { answered.await.unwrap_or_default() }
    }

    /// Runs a fallible service call, recording its error in the event log
    /// under `command`.
    pub fn run<F, Fut, T>(
        &self,
        command: &'static str,
        call: F,
    ) -> impl Future<Output = Result<T, ServiceError>> + use<F, Fut, T>
    where
        F: FnOnce(Arc<Service>) -> Fut,
        Fut: Future<Output = Result<T, ServiceError>> + Send + 'static,
        T: Send + 'static,
    {
        let service = self.service.clone();
        let answer = self.call(call);
        async move {
            let result = match answer.await {
                Ok(result) => result,
                Err(error) => Err(ServiceError::other(format!("{error:#}"))),
            };
            if let Err(error) = &result {
                service.record_error(command, error);
            }
            result
        }
    }

    /// Lets every agent process shut down cleanly. Blocks the caller.
    pub fn close_all(&self) {
        let service = self.service.clone();
        self.runtime
            .block_on(async move { service.close_all().await });
    }
}

struct Paths {
    data_dir: PathBuf,
    lanes_root: PathBuf,
    /// Where a claim check materialises the turn's tree, next to the store so a
    /// debug build never shares it with a release one.
    checks_root: PathBuf,
}

impl Paths {
    fn resolve() -> anyhow::Result<Self> {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .context("Could not find the home folder")?;
        Ok(Self::for_home(&home))
    }

    /// The folders this build uses for one home folder. Debug builds keep their
    /// own store, lane worktrees and check trees, so a schema step or a check
    /// can be reworked freely until it ships.
    fn for_home(home: &Path) -> Self {
        let data_dir = app_data_dir(home);
        let panoptes_home = home.join("Panoptes");
        if cfg!(debug_assertions) {
            let data_dir = data_dir.join("dev");
            Self {
                checks_root: data_dir.join("checks"),
                data_dir,
                lanes_root: panoptes_home.join("dev").join("lanes"),
            }
        } else {
            Self {
                checks_root: data_dir.join("checks"),
                data_dir,
                lanes_root: panoptes_home.join("lanes"),
            }
        }
    }
}

/// Removes the check trees an earlier run left behind, before any new check
/// names a folder of its own. A check tree is disposable, so whatever is there
/// now is nobody's.
fn sweep_check_trees(runtime: &tokio::runtime::Runtime, service: &Service, root: &Path) {
    let flags = match runtime.block_on(service.features()) {
        Ok(flags) => flags,
        Err(error) => {
            eprintln!("Could not read the feature flags: {error}");
            return;
        }
    };
    if !claim_checks_enabled(&flags) {
        return;
    }
    for failure in panoptes_core::checks::run::sweep(root).failures {
        eprintln!("{failure}");
    }
}

/// Whether claim checks are on for this run. They ship dark, and with the flag
/// off no check tree is ever made, so none is swept: the app starts exactly as
/// it did before the step.
fn claim_checks_enabled(flags: &[FeatureFlag]) -> bool {
    flags
        .iter()
        .any(|flag| flag.name == Feature::ClaimChecks.name() && flag.enabled)
}

/// The app data folder for [`IDENTIFIER`], where the Tauri app kept it too.
fn app_data_dir(home: &Path) -> PathBuf {
    if cfg!(target_os = "macos") {
        home.join("Library/Application Support").join(IDENTIFIER)
    } else {
        std::env::var_os("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|| home.join(".local/share"))
            .join(IDENTIFIER)
    }
}

/// A Pi bundled into the app's resources wins over an installed one.
fn bundled_pi() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // <App>.app/Contents/MacOS/<exe> -> <App>.app/Contents/Resources
    let resources = exe.parent()?.parent()?.join("Resources");
    Some(resources.join("pi/bin/pi"))
}

#[cfg(test)]
impl Backend {
    /// A backend with no harness and its own store in `dir`. With `stalled`
    /// no call ever answers, so a test sees the app while work is in flight;
    /// otherwise calls answer, and any that need a session fail.
    pub fn for_tests(dir: &Path, stalled: bool) -> Arc<Self> {
        let runtime = if stalled {
            // Nothing drives a current-thread runtime, so its tasks wait.
            tokio::runtime::Builder::new_current_thread()
        } else {
            tokio::runtime::Builder::new_multi_thread()
        }
        .enable_all()
        .build()
        .expect("a test runtime");
        let store = Store::open(dir).expect("a test store");
        let service = {
            let _runtime = runtime.enter();
            Service::new(Vec::new(), store, dir.join("lanes"), Arc::new(|_| {}))
        };
        Arc::new(Self {
            runtime,
            service: Arc::new(service),
            harness_errors: Vec::new(),
            unsupported: None,
            logs_dir: dir.join("logs"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_check_sweep_happens_only_with_claim_checks_on() {
        let stored = |enabled: bool| FeatureFlag {
            name: Feature::ClaimChecks.name(),
            label: Feature::ClaimChecks.label(),
            detail: Feature::ClaimChecks.detail(),
            enabled,
        };
        assert!(!claim_checks_enabled(&[]));
        assert!(!claim_checks_enabled(&[stored(false)]));
        assert!(claim_checks_enabled(&[stored(true)]));
    }

    #[test]
    fn check_trees_sit_in_the_data_folder_this_build_uses() {
        let home = Path::new("/Users/someone");
        let paths = Paths::for_home(home);
        let data_dir = app_data_dir(home);
        let expected = if cfg!(debug_assertions) {
            data_dir.join("dev/checks")
        } else {
            data_dir.join("checks")
        };
        assert_eq!(paths.checks_root, expected);
        assert_eq!(paths.data_dir, expected.parent().expect("a checks folder"));
    }

    #[test]
    fn the_data_folder_is_the_one_earlier_versions_used() {
        let dir = app_data_dir(Path::new("/Users/someone"));
        if cfg!(target_os = "macos") {
            assert_eq!(
                dir,
                Path::new("/Users/someone/Library/Application Support/dev.panoptes.app")
            );
        } else {
            assert!(dir.ends_with("dev.panoptes.app"));
        }
    }
}
