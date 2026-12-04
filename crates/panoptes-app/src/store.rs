//! The app's state and every call to the backend.
//!
//! [`State`] is the plain data and the rules for changing it, testable
//! without a window or a backend. [`AppStore`] is the GPUI entity that owns
//! it, calls the service and applies the answers.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::Arc;

use gpui_kit::*;
use panoptes_core::cleanup::LaneCleanup;
use panoptes_core::features::{Feature, FeatureFlag};
use panoptes_core::files::Attachment;
use panoptes_core::lanes::{ArchiveStrategy, BranchRecovery};
use panoptes_core::service::{
    AdoptionOutcome, ArchiveLaneOutcome, DeleteLaneOutcome, ErrorKind, LaneNavigation, Listing,
    OpenedSession, Service, ServiceError, Session, SessionEvent, SessionUpdate,
};
use panoptes_core::store::{
    Lane, NotificationField, NotificationPreferences, Preferences, ProfileInput, Project,
};
use panoptes_harness::{
    Answer, CommandInfo, HarnessEvent, ImageAttachment, ModelInfo, PromptMode, PromptOutcome,
    SessionSettings, SessionStatus,
};

use crate::backend::Backend;
use crate::model::conversation::Conversation;
use crate::model::format::now_ms;
use crate::model::notify;
use crate::model::review::{HunkRequest, ReviewFileId, ReviewState};
use crate::model::sidebar::Folders;
use crate::model::turns::TurnCheckpoints;
use crate::model::undo::{self, TurnUndo, UndoDock, UndoOffer, UndoRemoval};

/// What a composer holds: its text, attachments and picked mentions.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub attachments: Vec<Attachment>,
    /// Paths picked from the mention list, to keep drawing them as chips.
    pub mentioned: Vec<String>,
}

/// How a new session is set up before its first prompt.
#[derive(Debug, Clone, Default)]
pub struct SessionOptions {
    pub model: Option<String>,
    pub thinking: Option<String>,
    /// Stored with a new session and appended again when its process resumes.
    pub instructions: Option<String>,
    pub prompt: Option<String>,
    pub images: Vec<ImageAttachment>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Startup {
    Loading,
    Ready,
    Error(String),
}

#[derive(Debug, Default)]
pub struct ArchiveLanesResult {
    pub archived: usize,
    pub failed: Vec<(i64, String)>,
}

/// Follow-up work an event asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    Refresh,
    RefreshReview(i64),
    RefreshTurns(String),
    ReloadHistory(String),
    LoadSettings(String),
}

pub struct State {
    pub startup: Startup,
    pub sessions: Vec<Session>,
    /// Registered projects, as the backend lists them.
    pub projects: Vec<Project>,
    /// Durable lanes, including archived ones.
    pub lanes: Vec<Lane>,
    /// Backend-owned session membership for each lane.
    pub navigation: Vec<LaneNavigation>,
    /// Canonical spellings of the folders the listing mentions, resolved once
    /// off the UI thread so a click never touches the filesystem.
    pub folders: Folders,
    pub conversations: HashMap<String, Conversation>,
    /// Whether each open session's writable tools have no approval guard.
    pub unguarded_tools: HashMap<String, bool>,
    /// Earlier lane sessions shown read-only until their next prompt.
    pub previews: HashSet<String>,
    /// Lane review data and presentation state, keyed by lane.
    pub reviews: HashMap<i64, ReviewState>,
    /// Which lane turn opened each prompt, keyed by session: what a
    /// transcript turn names its checkpoint by.
    pub turns: HashMap<String, TurnCheckpoints>,
    /// The undo dock of each session: what removing a turn would do, while it
    /// waits for a yes, and what it did.
    pub undo_docks: HashMap<String, UndoDock>,
    /// A failed first open, shown in its pane instead of loading forever.
    pub open_errors: HashMap<String, String>,
    /// Each open session's status, as the backend reports it.
    pub statuses: HashMap<String, SessionStatus>,
    /// Keys with a prompt on its way to the harness.
    pub sending: HashSet<String>,
    /// Model, thinking level and context use, per open session.
    pub settings: HashMap<String, SessionSettings>,
    /// Models each open session can switch to, once asked for.
    pub models: HashMap<String, Vec<ModelInfo>>,
    pub preferences: Preferences,
    /// Every feature flag with the value it resolves to, in Labs order.
    pub features: Vec<FeatureFlag>,
    pub active_key: Option<String>,
    /// Problems listing sessions, one line per harness.
    pub list_errors: Vec<String>,
    pub error: Option<String>,
    /// What each session's messages were last decided by: a run starting or
    /// a history request. A history reply is only applied if nothing newer
    /// happened while it was on its way.
    epochs: HashMap<String, u64>,
    /// Counts each session's undo requests, so an answer to an older one
    /// never replaces a newer dock.
    undo_epochs: HashMap<String, u64>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            startup: Startup::Loading,
            sessions: Vec::new(),
            projects: Vec::new(),
            lanes: Vec::new(),
            navigation: Vec::new(),
            folders: Folders::default(),
            conversations: HashMap::new(),
            unguarded_tools: HashMap::new(),
            previews: HashSet::new(),
            reviews: HashMap::new(),
            turns: HashMap::new(),
            undo_docks: HashMap::new(),
            open_errors: HashMap::new(),
            statuses: HashMap::new(),
            sending: HashSet::new(),
            settings: HashMap::new(),
            models: HashMap::new(),
            preferences: Preferences {
                profiles: Vec::new(),
                favorite_models: Vec::new(),
                hidden_models: Vec::new(),
                cleanup_idle_days: 4,
                permission_warning_dismissed: false,
                notifications: NotificationPreferences::default(),
                dark_mode: None,
                font_size: panoptes_core::store::DEFAULT_FONT_SIZE,
            },
            features: Vec::new(),
            active_key: None,
            list_errors: Vec::new(),
            error: None,
            epochs: HashMap::new(),
            undo_epochs: HashMap::new(),
        }
    }
}

impl State {
    /// Whether any session is Running or Waiting, which closing the window
    /// would stop.
    pub fn has_active_run(&self) -> bool {
        self.statuses
            .values()
            .any(|status| matches!(status, SessionStatus::Running | SessionStatus::Waiting))
    }

    pub fn status(&self, key: &str) -> SessionStatus {
        self.statuses
            .get(key)
            .copied()
            .unwrap_or(SessionStatus::Idle)
    }

    /// Whether a step of the revamp is switched on, as the service resolved
    /// it. A flag that is off must leave the app behaving as it did.
    pub fn feature(&self, feature: Feature) -> bool {
        self.features
            .iter()
            .any(|flag| flag.name == feature.name() && flag.enabled)
    }

    pub fn session(&self, key: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.key == key)
    }

    /// How a session is named in a notification: its lane, and its title
    /// when it has one beyond the generic "New session".
    pub fn session_label(&self, key: &str) -> String {
        let Some(session) = self.session(key) else {
            return "A session".into();
        };
        let lane = session
            .lane_id
            .and_then(|id| self.lanes.iter().find(|lane| lane.id == id))
            .map(|lane| lane.name.clone());
        match (lane, session.title.as_str()) {
            (Some(lane), "New session") => lane,
            (Some(lane), title) => format!("{lane}: {title}"),
            (None, title) => title.to_string(),
        }
    }

    /// What a transcript turn offers for its checkpoint, when the flag lets
    /// it act: the hover action, the dimmed undone line, or nothing.
    pub fn turn_undo(&self, key: &str, message_id: &str) -> Option<TurnUndo> {
        let summary = self.turns.get(key).and_then(|turns| turns.turn(message_id));
        undo::turn_undo(self.feature(Feature::TurnUndo), self.status(key), summary)
    }

    /// The undo dock a session shows, when the flag lets it show one. A flag
    /// switched off hides the dock even before its state is dropped, so the
    /// transcript is what it was before undo existed.
    pub fn undo_dock(&self, key: &str) -> Option<&UndoDock> {
        if !self.feature(Feature::TurnUndo) {
            return None;
        }
        self.undo_docks.get(key)
    }

    /// Opens the dock on a turn whose removal is being read, and answers the
    /// generation that read belongs to.
    pub fn begin_undo(&mut self, key: &str, turn: u32) -> u64 {
        let next = self.undo_epochs.get(key).copied().unwrap_or(0) + 1;
        self.undo_epochs.insert(key.to_string(), next);
        self.undo_docks
            .insert(key.to_string(), UndoDock::Reading { turn });
        next
    }

    /// Takes the answer to an undo request if it still speaks for the dock.
    /// A dock closed, restarted or replaced meanwhile drops it.
    pub fn apply_undo(&mut self, key: &str, generation: u64, dock: UndoDock) -> bool {
        if self.undo_epochs.get(key) != Some(&generation) || !self.undo_docks.contains_key(key) {
            return false;
        }
        self.undo_docks.insert(key.to_string(), dock);
        true
    }

    /// The dock of a session, as the offer it is waiting on, if it is.
    pub fn undo_offer(&self, key: &str) -> Option<&UndoOffer> {
        self.undo_dock(key)?.offer()
    }

    /// Closes the dock; answers still in flight are dropped.
    pub fn cancel_undo(&mut self, key: &str) {
        self.undo_docks.remove(key);
    }

    /// The undo a ⌘Z in this session takes back, when the flag lets the key act.
    ///
    /// The lane's turns are the source: they carry their undo records as the
    /// store holds them, so a window that reloaded targets the same undo the
    /// window that undid the turn would. Its silence is trusted only while it
    /// reports no undo record at all, which lets the dock of a removal made a
    /// moment ago answer before the turn read does: once the read reports a
    /// record, that record says what is in force, and a restored one leaves
    /// nothing to take back.
    pub fn undo_restore_target(&self, key: &str) -> Option<i64> {
        if !self.feature(Feature::TurnUndo) {
            return None;
        }
        let turns = self.turns.get(key);
        let read = turns.and_then(|turns| undo::undo_target(turns.summaries()));
        if read.is_some() {
            return read;
        }
        let silent =
            turns.is_none_or(|turns| turns.summaries().iter().all(|turn| turn.undo.is_none()));
        match (silent, self.undo_docks.get(key)) {
            (true, Some(UndoDock::Removed(removal))) => Some(removal.undo_id),
            _ => None,
        }
    }

    /// A prompt left for the agent. The dock that reports a removal has said
    /// what it was for once the next prompt is sent, and only then: a prompt
    /// that never reached the agent leaves it in place.
    pub fn prompt_sent(&mut self, key: &str) {
        if matches!(self.undo_docks.get(key), Some(UndoDock::Removed(_))) {
            self.undo_docks.remove(key);
        }
    }

    /// Drops every undo offer, dock and checkpoint read: what a flag that was
    /// switched off may no longer show. The records themselves stay readable
    /// in the service, which is what a later run reads them with.
    pub fn forget_undo_ui(&mut self) {
        self.undo_docks.clear();
        for turns in self.turns.values_mut() {
            turns.clear();
        }
    }

    fn bump(&mut self, key: &str) -> u64 {
        let next = self.epochs.get(key).copied().unwrap_or(0) + 1;
        self.epochs.insert(key.to_string(), next);
        next
    }

    /// Whether a history fetched at `epoch` may still replace the messages.
    fn history_applies(&self, key: &str, epoch: u64) -> bool {
        // During a run the events build the transcript, and the fetched
        // history does not hold the message that is streaming.
        let streaming = self
            .conversations
            .get(key)
            .is_some_and(|c| c.busy && !c.messages.is_empty());
        self.epochs.get(key) == Some(&epoch) && !streaming
    }

    fn conversation(&mut self, key: &str) -> &mut Conversation {
        self.conversations
            .entry(key.to_string())
            .or_insert_with(|| Conversation::new(Vec::new()))
    }

    pub fn apply_listing(&mut self, listing: Listing, folders: Folders) {
        self.sessions = listing.sessions;
        self.projects = listing.projects;
        self.lanes = listing.lanes;
        self.navigation = listing.navigation;
        self.list_errors = listing.errors;
        self.folders = folders;
        self.reviews
            .retain(|id, _| self.lanes.iter().any(|lane| &lane.id == id));
        self.turns
            .retain(|key, _| self.sessions.iter().any(|session| &session.key == key));
        self.undo_docks
            .retain(|key, _| self.sessions.iter().any(|session| &session.key == key));
    }

    /// Takes an opened session as the active one. `epoch` is the one its
    /// open was started at; `None` bumps a new one.
    pub fn adopt_opened(&mut self, opened: OpenedSession, epoch: Option<u64>) {
        let key = opened.key.clone();
        let epoch = epoch.unwrap_or_else(|| self.bump(&key));
        self.active_key = Some(key.clone());
        self.unguarded_tools
            .insert(key.clone(), opened.unguarded_tools);
        if opened.preview {
            self.previews.insert(key.clone());
        } else {
            self.previews.remove(&key);
        }
        let applies = self.history_applies(&key, epoch);
        let now = now_ms();
        let conversation = self.conversation(&key);
        // Keep anything the session already said (questions, notices) and
        // take the history as the authoritative message list.
        if applies {
            conversation.messages = opened.history;
        }
        conversation.exited = None;
        // A reloaded window catches up on the run and on what is still
        // waiting for an answer.
        for event in &opened.replay {
            conversation.apply(event, now);
        }
        // A status that arrived while opening is newer than this one.
        self.statuses.entry(key).or_insert(opened.status);
    }

    /// Drops everything kept about a session that is no longer open.
    pub fn forget(&mut self, key: &str) {
        self.conversations.remove(key);
        self.turns.remove(key);
        self.undo_docks.remove(key);
        self.undo_epochs.remove(key);
        self.unguarded_tools.remove(key);
        self.previews.remove(key);
        self.open_errors.remove(key);
        self.statuses.remove(key);
        self.settings.remove(key);
        self.models.remove(key);
        self.epochs.remove(key);
        if self.active_key.as_deref() == Some(key) {
            self.active_key = None;
        }
    }

    pub fn on_event(&mut self, event: SessionEvent) -> Vec<Effect> {
        let key = event.key;
        // Only the review on screen follows a run: refreshing hidden ones
        // would rewrite merge-preview objects nobody is looking at, and the
        // next opening refreshes anyway.
        let review_lane = self
            .session(&key)
            .and_then(|session| session.lane_id)
            .filter(|lane_id| {
                self.reviews
                    .get(lane_id)
                    .is_some_and(|review| review.visible)
            });
        let event = match event.event {
            SessionUpdate::Status(changed) => {
                self.statuses.insert(key, changed.status);
                return Vec::new();
            }
            // A session was first seen editing another lane: hold that lane back now.
            SessionUpdate::LaneWrites(_) => return vec![Effect::Refresh],
            SessionUpdate::Harness(event) => event,
        };
        if matches!(event, HarnessEvent::RunStarted) {
            self.bump(&key);
        }
        self.conversation(&key).apply(&event, now_ms());
        match event {
            // The history is authoritative; it keeps the ids the run streamed
            // under. The run also moved the context use.
            HarnessEvent::RunSettled { .. } => {
                // A run that settled is what gives its turn its after
                // snapshot, so the transcript's checkpoints are read again.
                // A conversation with no lane has no turns to name.
                let turns = self
                    .session(&key)
                    .and_then(|session| session.lane_id)
                    .filter(|_| self.feature(Feature::TurnUndo))
                    .map(|_| Effect::RefreshTurns(key.clone()));
                let mut effects = vec![
                    Effect::ReloadHistory(key.clone()),
                    Effect::LoadSettings(key),
                    Effect::Refresh,
                ];
                effects.extend(review_lane.map(Effect::RefreshReview));
                effects.extend(turns);
                effects
            }
            HarnessEvent::Exited { .. } | HarnessEvent::TitleChanged { .. } => {
                vec![Effect::Refresh]
            }
            _ => Vec::new(),
        }
    }

    /// The prompt mode a message takes now.
    pub fn prompt_mode(&self, key: &str, queue: bool) -> PromptMode {
        let busy = self.conversations.get(key).is_some_and(|c| c.busy);
        match (busy, queue) {
            (false, _) => PromptMode::Start,
            (true, true) => PromptMode::FollowUp,
            (true, false) => PromptMode::Steer,
        }
    }

    /// The conversation waiting on `question_id`, if any.
    fn asker_of(&self, question_id: &str) -> Option<String> {
        self.conversations.iter().find_map(|(key, c)| {
            (c.questions.iter().any(|q| q.id == question_id)
                || c.approvals.iter().any(|a| a.id == question_id))
            .then(|| key.clone())
        })
    }
}

/// Canonicalizes the folders a listing mentions. Filesystem work, so it runs
/// with the listing fetch rather than inside a click.
async fn listed_folders(listing: &Listing) -> Folders {
    let paths = Folders::mentioned(listing);
    tokio::task::spawn_blocking(move || {
        Folders::from_resolved(paths.into_iter().map(|path| {
            let canonical = std::fs::canonicalize(&path).unwrap_or_else(|_| path.clone().into());
            (path, canonical)
        }))
    })
    .await
    .unwrap_or_default()
}

/// The session's process is gone; opening it again starts a new one.
fn needs_reopen(error: &ServiceError) -> bool {
    matches!(error.kind, ErrorKind::NotOpen | ErrorKind::Exited)
}

pub struct AppStore {
    backend: Arc<Backend>,
    pub state: State,
}

/// Opens a listed session by its harness locator.
type Opening = std::pin::Pin<Box<dyn Future<Output = Result<OpenedSession, ServiceError>> + Send>>;

fn open_call(session: &Session) -> impl FnOnce(Arc<Service>) -> Opening + use<> {
    let harness = session.harness.clone();
    let key = session.key.clone();
    let locator = session
        .harness_ref
        .as_ref()
        .map(|r| r.locator.clone())
        .unwrap_or_default();
    let cwd = session.cwd.clone();
    move |service| Box::pin(async move { service.open(&harness, &key, locator, cwd).await })
}

impl AppStore {
    pub fn new(backend: Arc<Backend>, cx: &mut Context<Self>) -> Self {
        let mut store = Self {
            backend,
            state: State::default(),
        };
        store.init(cx);
        store
    }

    pub fn backend(&self) -> &Arc<Backend> {
        &self.backend
    }

    fn fail(&mut self, error: ServiceError, cx: &mut Context<Self>) {
        self.state.error = Some(error.message);
        cx.notify();
    }

    /// Spawns `work`, then hands its answer to `then` on the UI thread.
    fn spawn<T: 'static, R: 'static>(
        &self,
        cx: &mut Context<Self>,
        work: impl Future<Output = T> + 'static,
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) -> R + 'static,
    ) -> Task<Option<R>> {
        cx.spawn(async move |this, cx| {
            let answer = work.await;
            this.update(cx, |this, cx| {
                let result = then(this, answer, cx);
                cx.notify();
                result
            })
            .ok()
        })
    }

    pub fn init(&mut self, cx: &mut Context<Self>) {
        self.state.startup = Startup::Loading;
        let listing = self.backend.call(|s| async move {
            let listing = s.list().await;
            let folders = listed_folders(&listing).await;
            (listing, folders)
        });
        let preferences = self
            .backend
            .run("preferences", |s| async move { s.preferences().await });
        let features = self
            .backend
            .run("features", |s| async move { s.features().await });
        self.spawn(
            cx,
            async move { (listing.await, preferences.await, features.await) },
            |this, (listing, preferences, features), cx| {
                match listing {
                    Ok((listing, folders)) => {
                        this.state.apply_listing(listing, folders);
                        this.state.startup = Startup::Ready;
                    }
                    Err(error) => this.state.startup = Startup::Error(format!("{error:#}")),
                }
                match preferences {
                    Ok(preferences) => this.state.preferences = preferences,
                    Err(error) => this.fail(error, cx),
                }
                match features {
                    Ok(features) => this.state.features = features,
                    Err(error) => this.fail(error, cx),
                }
            },
        )
        .detach();
    }

    pub fn refresh(&mut self, cx: &mut Context<Self>) -> Task<Option<()>> {
        let listing = self.backend.call(|s| async move {
            let listing = s.list().await;
            let folders = listed_folders(&listing).await;
            (listing, folders)
        });
        self.spawn(cx, listing, |this, listing, cx| match listing {
            Ok((listing, folders)) => this.state.apply_listing(listing, folders),
            Err(error) => this.fail(ServiceError::other(format!("{error:#}")), cx),
        })
    }

    /// Makes one lane the visible review and starts a fresh tree comparison.
    pub fn open_review(&mut self, lane_id: i64, cx: &mut Context<Self>) {
        for review in self.state.reviews.values_mut() {
            review.visible = false;
        }
        self.state
            .reviews
            .entry(lane_id)
            .or_insert_with(|| ReviewState::new(lane_id))
            .visible = true;
        self.refresh_review(lane_id, cx).detach();
    }

    pub fn close_review(&mut self, cx: &mut Context<Self>) {
        for review in self.state.reviews.values_mut() {
            review.visible = false;
        }
        cx.notify();
    }

    pub fn refresh_review(&mut self, lane_id: i64, cx: &mut Context<Self>) -> Task<Option<()>> {
        let generation = self
            .state
            .reviews
            .entry(lane_id)
            .or_insert_with(|| ReviewState::new(lane_id))
            .begin_refresh();
        cx.notify();
        let changes = self.backend.run("lane_changes", move |s| async move {
            s.lane_changes(lane_id).await
        });
        self.spawn(cx, changes, move |this, result, cx| {
            // A lane dropped while this was in flight must not come back: the
            // entry is gone, so the answer is dropped with it.
            let Some(review) = this.state.reviews.get_mut(&lane_id) else {
                return;
            };
            let applied = match result {
                Ok(changes) => review.apply_refresh(generation, changes),
                Err(error) => review.fail_refresh(generation, error.message),
            };
            if applied {
                let requests = this
                    .state
                    .reviews
                    .get_mut(&lane_id)
                    .map(ReviewState::expanded_requests)
                    .unwrap_or_default();
                for request in requests {
                    this.fetch_hunks(request, cx).detach();
                }
            }
        })
    }

    fn fetch_hunks(&mut self, request: HunkRequest, cx: &mut Context<Self>) -> Task<Option<()>> {
        let file = request.file.clone();
        let range = request.range.clone();
        let work = self.backend.run("file_hunks", move |s| async move {
            s.file_hunks(file.lane_id, file.project_id, file.path, range)
                .await
        });
        self.spawn(cx, work, move |this, result, _| {
            if let Some(review) = this.state.reviews.get_mut(&request.file.lane_id) {
                match result {
                    Ok(hunks) => {
                        review.apply_hunks(request, hunks);
                    }
                    Err(error) => {
                        review.fail_hunks(request, error.message);
                    }
                }
            }
        })
    }

    fn start_file_request(&mut self, request: Option<HunkRequest>, cx: &mut Context<Self>) {
        if let Some(request) = request {
            self.fetch_hunks(request, cx).detach();
        }
        cx.notify();
    }

    pub fn select_review_file(&mut self, id: ReviewFileId, cx: &mut Context<Self>) {
        let request = self
            .state
            .reviews
            .get_mut(&id.lane_id)
            .and_then(|review| review.select_file(id));
        self.start_file_request(request, cx);
    }

    pub fn toggle_review_file(&mut self, id: ReviewFileId, cx: &mut Context<Self>) {
        let request = self
            .state
            .reviews
            .get_mut(&id.lane_id)
            .and_then(|review| review.toggle_file(id));
        self.start_file_request(request, cx);
    }

    pub fn retry_review_file(&mut self, id: ReviewFileId, cx: &mut Context<Self>) {
        let request = self
            .state
            .reviews
            .get_mut(&id.lane_id)
            .and_then(|review| review.begin_hunks(&id));
        self.start_file_request(request, cx);
    }

    pub fn move_review_file(&mut self, lane_id: i64, by: isize, cx: &mut Context<Self>) {
        let request = self
            .state
            .reviews
            .get_mut(&lane_id)
            .and_then(|review| review.move_file(by));
        self.start_file_request(request, cx);
    }

    pub fn move_review_hunk(&mut self, lane_id: i64, by: isize, cx: &mut Context<Self>) {
        if let Some(review) = self.state.reviews.get_mut(&lane_id) {
            review.move_hunk(by);
        }
        cx.notify();
    }

    /// Opens a reviewed file with macOS's configured default editor.
    pub fn open_path(&mut self, path: std::path::PathBuf, cx: &mut Context<Self>) {
        if let Err(error) = std::process::Command::new("open").arg(&path).spawn() {
            self.state.error = Some(format!("Could not open {}: {error}", path.display()));
        }
        cx.notify();
    }

    fn run_effects(&mut self, effects: Vec<Effect>, cx: &mut Context<Self>) {
        for effect in effects {
            match effect {
                Effect::Refresh => self.refresh(cx).detach(),
                Effect::RefreshReview(lane_id) => self.refresh_review(lane_id, cx).detach(),
                Effect::RefreshTurns(key) => self.refresh_turns(key, cx).detach(),
                Effect::ReloadHistory(key) => self.reload_history(key, cx),
                Effect::LoadSettings(key) => self.load_settings(key, cx),
            }
        }
    }

    /// Reads the session's lane turns, so each transcript turn can name its
    /// checkpoint. Only the undo flag asks for them, and nothing else changes
    /// while it is off.
    pub fn refresh_turns(&mut self, key: String, cx: &mut Context<Self>) -> Task<Option<()>> {
        let generation = self
            .state
            .turns
            .entry(key.clone())
            .or_default()
            .begin_refresh();
        cx.notify();
        let call_key = key.clone();
        let turns = self
            .backend
            .run("turns", move |s| async move { s.turns(&call_key).await });
        self.spawn(cx, turns, move |this, result, cx| {
            let Ok(turns) = result else {
                return;
            };
            if let Some(checkpoints) = this.state.turns.get_mut(&key)
                && checkpoints.apply_refresh(generation, &turns)
            {
                cx.notify();
            }
        })
    }

    /// Asks what removing `turn` would do and opens it in the dock above the
    /// composer. Nothing is written: the answer is the offer, and the user
    /// answers it there.
    pub fn preview_undo(&mut self, key: String, turn: u32, cx: &mut Context<Self>) {
        if !self.state.feature(Feature::TurnUndo) {
            return;
        }
        let generation = self.state.begin_undo(&key, turn);
        cx.notify();
        let call_key = key.clone();
        let preview = self.backend.run("previewUndo", move |service| async move {
            service.preview_undo(&call_key, turn).await
        });
        self.spawn(cx, preview, move |this, result, _| {
            let dock = match result {
                Ok(preview) => UndoDock::Offer(UndoOffer::from_preview(&preview)),
                Err(error) => UndoDock::Refused {
                    turn,
                    message: error.message,
                },
            };
            this.state.apply_undo(&key, generation, dock);
        })
        .detach();
    }

    /// Removes the turn the dock offers. The write is the service's; the dock
    /// only shows what it did.
    pub fn confirm_undo(&mut self, key: String, cx: &mut Context<Self>) {
        let Some(turn) = self
            .state
            .undo_offer(&key)
            .filter(|offer| offer.can_remove())
            .map(|offer| offer.turn)
        else {
            return;
        };
        let generation = self.state.begin_undo(&key, turn);
        self.state
            .apply_undo(&key, generation, UndoDock::Removing { turn });
        cx.notify();
        let call_key = key.clone();
        let undo = self.backend.run("undoTurn", move |service| async move {
            service.undo_turn(&call_key, turn).await
        });
        self.spawn(cx, undo, move |this, result, cx| match result {
            Ok(outcome) => {
                this.state.apply_undo(
                    &key,
                    generation,
                    UndoDock::Removed(UndoRemoval::from_outcome(outcome)),
                );
                // The worktrees moved on disk, and the lane's turns now carry
                // the record that says the turn is undone.
                this.refresh_after_undo(&key, cx);
            }
            Err(error) => {
                this.state.apply_undo(
                    &key,
                    generation,
                    UndoDock::Refused {
                        turn,
                        message: error.message,
                    },
                );
            }
        })
        .detach();
    }

    /// Closes the dock without touching the worktree.
    pub fn cancel_undo(&mut self, key: String, cx: &mut Context<Self>) {
        self.state.cancel_undo(&key);
        cx.notify();
    }

    /// Puts back what the undo `id` removed, keeping everything written since.
    pub fn restore_undo(&mut self, key: String, id: i64, cx: &mut Context<Self>) {
        cx.notify();
        // The click shows at once; the answer either refreshes the lane or
        // puts its reason in the error banner, as every other refusal does.
        self.state.cancel_undo(&key);
        let restore = self.backend.run("restoreUndo", move |service| async move {
            service.restore_undo(id).await
        });
        self.spawn(cx, restore, move |this, result, cx| match result {
            Ok(()) => this.refresh_after_undo(&key, cx),
            Err(error) => this.fail(error, cx),
        })
        .detach();
    }

    /// Takes back the newest undo the session's lane still has in place, the way
    /// ⌘Z does, and answers whether there was one to take back: with none the
    /// key belongs to whatever else wants it and nothing happens here.
    pub fn restore_last_undo(&mut self, key: String, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.state.undo_restore_target(&key) else {
            return false;
        };
        self.restore_undo(key, id, cx);
        true
    }

    /// The worktrees moved: the lane's turns, the listing and the review on
    /// screen are read again.
    fn refresh_after_undo(&mut self, key: &str, cx: &mut Context<Self>) {
        let lane_id = self
            .state
            .sessions
            .iter()
            .find(|session| session.key == key)
            .and_then(|session| session.lane_id);
        let review = lane_id.filter(|lane_id| {
            self.state
                .reviews
                .get(lane_id)
                .is_some_and(|review| review.visible)
        });
        let mut effects = vec![Effect::Refresh, Effect::RefreshTurns(key.to_string())];
        effects.extend(review.map(Effect::RefreshReview));
        self.run_effects(effects, cx);
    }

    pub fn on_event(&mut self, event: SessionEvent, cx: &mut Context<Self>) {
        let key = event.key.clone();
        let status = match &event.event {
            SessionUpdate::Status(changed) => Some(changed.status),
            _ => None,
        };
        let previous = self.state.statuses.get(&key).copied();
        let effects = self.state.on_event(event);
        self.run_effects(effects, cx);
        if let Some(status) = status {
            self.notify_session(&key, previous, status, cx);
        }
        cx.notify();
    }

    /// Tells the user about a session, when their notification settings ask
    /// for it and they are not already looking at that session.
    fn notify_session(
        &self,
        key: &str,
        previous: Option<SessionStatus>,
        status: SessionStatus,
        cx: &mut Context<Self>,
    ) {
        // A backgrounded app's main window is not necessarily key/active.
        let window_active = cx
            .active_window()
            .map(|window| {
                window
                    .update(cx, |_, window, _| window.is_window_active())
                    .unwrap_or(false)
            })
            .unwrap_or(false);
        let attended = notify::attended(self.state.active_key.as_deref(), key, window_active);
        let label = self.state.session_label(key);
        if let Some(notice) = notify::notice(
            previous,
            status,
            &self.state.preferences.notifications,
            attended,
            &label,
        ) {
            if notice.sound {
                crate::notify::play_sound();
            }
            crate::notify::post(key, &notice, cx);
        }
    }

    fn load_settings(&mut self, key: String, cx: &mut Context<Self>) {
        let for_key = key.clone();
        let settings = self
            .backend
            .call(move |s| async move { s.settings(&for_key).await });
        self.spawn(cx, settings, move |this, settings, _| {
            // Settings are a nicety; the composer works without them.
            if let Ok(Ok(settings)) = settings {
                this.state.settings.insert(key, settings);
            }
        })
        .detach();
    }

    fn reload_history(&mut self, key: String, cx: &mut Context<Self>) {
        let epoch = self.state.bump(&key);
        let for_key = key.clone();
        let history = self.backend.run("session_history", move |s| async move {
            s.history(&for_key).await
        });
        self.spawn(cx, history, move |this, history, cx| match history {
            Ok(messages) => {
                if this.state.conversations.contains_key(&key)
                    && this.state.history_applies(&key, epoch)
                {
                    this.state.conversation(&key).messages = messages;
                }
            }
            Err(error) => this.fail(error, cx),
        })
        .detach();
    }

    fn opened(&mut self, opened: OpenedSession, epoch: Option<u64>, cx: &mut Context<Self>) {
        let key = opened.key.clone();
        self.state.adopt_opened(opened, epoch);
        // A window that opens onto a lane with settled turns catches up on
        // their checkpoints without waiting for the next run.
        if self.state.feature(Feature::TurnUndo) {
            self.refresh_turns(key.clone(), cx).detach();
        }
        self.load_settings(key, cx);
    }

    pub fn open(&mut self, session: &Session, cx: &mut Context<Self>) -> Task<Option<()>> {
        let opened = self.backend.run("open_session", open_call(session));
        self.open_with(session, opened, cx)
    }

    /// Shows earlier history without replacing the lane's live session.
    pub fn preview(&mut self, session: &Session, cx: &mut Context<Self>) -> Task<Option<()>> {
        let key = session.key.clone();
        let opened = self.backend.run(
            "preview_session",
            move |s| async move { s.preview(&key).await },
        );
        self.open_with(session, opened, cx)
    }

    fn open_with(
        &mut self,
        session: &Session,
        opened: impl Future<Output = Result<OpenedSession, ServiceError>> + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Option<()>> {
        let key = session.key.clone();
        self.state.open_errors.remove(&key);
        self.state.active_key = Some(key.clone());
        let epoch = self.state.bump(&key);
        cx.notify();
        self.spawn(cx, opened, move |this, opened, cx| match opened {
            Ok(opened) => {
                // An adopted conversation answers with its lane key, which
                // has its own history of events.
                let epoch = (opened.key == key).then_some(epoch);
                this.opened(opened, epoch, cx);
                this.refresh(cx).detach();
            }
            Err(error) => {
                // A reopened session keeps its transcript. A first open needs
                // its own error state, or the pane would show "Starting" forever.
                if !this.state.conversations.contains_key(&key)
                    && this.state.epochs.get(&key) == Some(&epoch)
                {
                    this.state.open_errors.insert(key, error.message.clone());
                }
                this.fail(error, cx);
            }
        })
    }

    /// Starts a new session in a lane's worktree, configured and prompted, and
    /// returns its key once it is open.
    /// The key, not whatever is active by then: a failed start leaves the
    /// previously active session in place, and a click must not jump to it.
    pub fn create(
        &mut self,
        lane_id: i64,
        options: SessionOptions,
        cx: &mut Context<Self>,
    ) -> Task<Option<String>> {
        let instructions = options.instructions.clone();
        let opened = self.backend.run("new_session", move |s| async move {
            s.create_with(lane_id, "pi", instructions).await
        });
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let opened = opened.await;
            let key = this
                .update(cx, |this, cx| match opened {
                    Ok(opened) => {
                        let key = opened.key.clone();
                        this.opened(opened, None, cx);
                        this.refresh(cx).detach();
                        cx.notify();
                        Some(key)
                    }
                    Err(error) => {
                        this.fail(error, cx);
                        None
                    }
                })
                .ok()
                .flatten()?;
            // Everything the form chose is applied to the new session by its
            // own key, so it survives the user opening another session meanwhile.
            if let Some(model) = options.model {
                let k = key.clone();
                let settings = backend
                    .run(
                        "set_model",
                        move |s| async move { s.set_model(&k, model).await },
                    )
                    .await;
                this.update(cx, |this, cx| this.keep_settings(&key, settings, cx))
                    .ok()?;
            }
            if let Some(level) = options.thinking {
                let k = key.clone();
                let settings = backend
                    .run("set_thinking_level", move |s| async move {
                        s.set_thinking_level(&k, level).await
                    })
                    .await;
                this.update(cx, |this, cx| this.keep_settings(&key, settings, cx))
                    .ok()?;
            }
            if let Some(prompt) = options.prompt {
                let k = key.clone();
                let images = options.images;
                let outcome = backend
                    .run("send_prompt", move |s| async move {
                        s.prompt(&k, prompt, images, PromptMode::Start).await
                    })
                    .await;
                this.update(cx, |this, cx| match outcome {
                    Ok(outcome) => this.prompted(&key, outcome, cx),
                    Err(error) => this.fail(error, cx),
                })
                .ok()?;
            }
            Some(key)
        })
    }

    fn keep_settings(
        &mut self,
        key: &str,
        settings: Result<SessionSettings, ServiceError>,
        cx: &mut Context<Self>,
    ) {
        match settings {
            Ok(settings) => {
                self.state.settings.insert(key.to_string(), settings);
                cx.notify();
            }
            Err(error) => self.fail(error, cx),
        }
    }

    fn prompted(&mut self, key: &str, outcome: PromptOutcome, cx: &mut Context<Self>) {
        // The prompt the removal was for has been sent, so the dock that
        // reported it has done its work. A prompt that fails never gets here.
        self.state.prompt_sent(key);
        match outcome {
            PromptOutcome::Started => self.state.conversation(key).busy = true,
            PromptOutcome::Handled => self.reload_history(key.to_string(), cx),
            PromptOutcome::Queued => {}
        }
        cx.notify();
    }

    fn replaced_lane_session(
        &mut self,
        lane_id: i64,
        opened: impl Future<Output = Result<OpenedSession, ServiceError>> + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Option<bool>> {
        let previous = self
            .state
            .sessions
            .iter()
            .find(|s| s.lane_id == Some(lane_id) && s.open)
            .map(|s| s.key.clone());
        self.spawn(cx, opened, move |this, opened, cx| match opened {
            Ok(opened) => {
                if let Some(previous) = previous
                    && previous != opened.key
                {
                    this.state.forget(&previous);
                }
                this.opened(opened, None, cx);
                this.refresh(cx).detach();
                true
            }
            Err(error) => {
                this.fail(error, cx);
                false
            }
        })
    }

    /// Replaces the lane's live process with a fresh conversation record.
    pub fn new_lane_session(&mut self, lane_id: i64, cx: &mut Context<Self>) -> Task<Option<bool>> {
        let opened = self
            .backend
            .run("replace_lane_session", move |s| async move {
                s.replace_lane_session(lane_id).await
            });
        self.replaced_lane_session(lane_id, opened, cx)
    }

    /// Reopens one of the lane's own earlier conversation records.
    pub fn resume_lane_session(
        &mut self,
        lane_id: i64,
        session_id: i64,
        cx: &mut Context<Self>,
    ) -> Task<Option<bool>> {
        let opened = self
            .backend
            .run("resume_lane_session", move |s| async move {
                s.resume_lane_session(lane_id, session_id).await
            });
        self.replaced_lane_session(lane_id, opened, cx)
    }

    /// Adopts a discovered conversation into a matching or chosen lane.
    pub fn adopt(
        &mut self,
        session: &Session,
        lane_id: Option<i64>,
        cx: &mut Context<Self>,
    ) -> Task<Option<Option<AdoptionOutcome>>> {
        let harness = session.harness.clone();
        let key = session.key.clone();
        let locator = session
            .harness_ref
            .as_ref()
            .map(|r| r.locator.clone())
            .unwrap_or_default();
        let cwd = session.cwd.clone();
        let outcome = self.backend.run("adopt_session", move |s| async move {
            s.adopt(&harness, &key, locator, cwd, lane_id).await
        });
        self.spawn(cx, outcome, |this, outcome, cx| match outcome {
            Ok(outcome) => {
                if matches!(outcome, AdoptionOutcome::Adopted { .. }) {
                    this.refresh(cx).detach();
                }
                Some(outcome)
            }
            Err(error) => {
                this.fail(error, cx);
                None
            }
        })
    }

    /// Hides a lane session (closing it first) or brings it back.
    pub fn set_archived(&mut self, key: String, archived: bool, cx: &mut Context<Self>) {
        let k = key.clone();
        let done = self.backend.run("archive_session", move |s| async move {
            s.set_archived(&k, archived).await
        });
        self.spawn(cx, done, move |this, done, cx| match done {
            Ok(()) => {
                if archived {
                    this.state.forget(&key);
                }
                this.refresh(cx).detach();
            }
            Err(error) => this.fail(error, cx),
        })
        .detach();
    }

    /// Renames a lane session; an empty title falls back to the harness's.
    pub fn rename(&mut self, key: String, title: &str, cx: &mut Context<Self>) {
        let title = Some(title.trim().to_string()).filter(|t| !t.is_empty());
        let done = self.backend.run("rename_session", move |s| async move {
            s.rename(&key, title).await
        });
        self.spawn(cx, done, |this, done, cx| match done {
            Ok(()) => this.refresh(cx).detach(),
            Err(error) => this.fail(error, cx),
        })
        .detach();
    }

    /// Resolves to whether the harness took the prompt, so a caller can keep
    /// its draft.
    pub fn send(
        &mut self,
        key: String,
        text: String,
        images: Vec<ImageAttachment>,
        queue: bool,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        if self.state.sending.contains(&key) {
            return Task::ready(false);
        }
        self.state.sending.insert(key.clone());
        cx.notify();
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let prompt = |mode: PromptMode| {
                let (key, text, images) = (key.clone(), text.clone(), images.clone());
                backend.run("send_prompt", move |s| async move {
                    s.prompt(&key, text, images, mode).await
                })
            };
            let preview = this
                .update(cx, |this, _| this.state.previews.contains(&key))
                .unwrap_or(false);
            let resumed = if preview {
                let session = this
                    .update(cx, |this, _| this.state.session(&key).cloned())
                    .ok()
                    .flatten();
                match session.and_then(|s| s.lane_id.zip(s.id)) {
                    None => Err(ServiceError::other(
                        "This preview is no longer available in its lane.",
                    )),
                    Some((lane_id, session_id)) => match backend
                        .run("resume_lane_session", move |s| async move {
                            s.resume_lane_session(lane_id, session_id).await
                        })
                        .await
                    {
                        Err(error) => Err(error),
                        Ok(opened) => {
                            let Ok(()) = this.update(cx, |this, cx| {
                                let previous = this
                                    .state
                                    .sessions
                                    .iter()
                                    .find(|s| s.lane_id == Some(lane_id) && s.open && s.key != key)
                                    .map(|s| s.key.clone());
                                if let Some(previous) = previous {
                                    this.state.forget(&previous);
                                }
                                this.opened(opened, None, cx);
                                this.refresh(cx).detach();
                            }) else {
                                return false;
                            };
                            Ok(())
                        }
                    },
                }
            } else {
                Ok(())
            };
            let mut outcome = match resumed {
                Err(error) => Err(error),
                Ok(()) => {
                    let Ok(mode) = this.update(cx, |this, _| this.state.prompt_mode(&key, queue))
                    else {
                        return false;
                    };
                    prompt(mode).await
                }
            };
            // Retry once only when nothing was sent. If the process exited
            // after receiving the prompt, reopening and resending could
            // duplicate it.
            if let Err(error) = &outcome
                && error.kind == ErrorKind::NotOpen
            {
                let session = this
                    .update(cx, |this, _| this.state.session(&key).cloned())
                    .ok()
                    .flatten();
                outcome = match session {
                    None => Err(ServiceError::other("This session is no longer listed.")),
                    Some(session) => match backend.run("open_session", open_call(&session)).await {
                        Err(error) => Err(error),
                        Ok(opened) => {
                            let Ok(mode) = this.update(cx, |this, cx| {
                                this.opened(opened, None, cx);
                                this.state.prompt_mode(&key, queue)
                            }) else {
                                return false;
                            };
                            prompt(mode).await
                        }
                    },
                };
            }
            this.update(cx, |this, cx| {
                this.state.sending.remove(&key);
                let sent = match outcome {
                    Ok(outcome) => {
                        this.prompted(&key, outcome, cx);
                        true
                    }
                    // The prompt may have arrived before the process ended, so
                    // the person checks the conversation rather than resending.
                    Err(error) if error.kind == ErrorKind::Exited => {
                        this.state.error = Some(format!(
                            "{}. Check whether your prompt arrived before sending it again.",
                            error.message
                        ));
                        false
                    }
                    Err(error) => {
                        this.fail(error, cx);
                        false
                    }
                };
                cx.notify();
                sent
            })
            .unwrap_or(false)
        })
    }

    /// The harness commands a session offers, for the composer's `/` list.
    pub fn list_commands(
        &self,
        key: String,
    ) -> impl Future<Output = Option<Vec<CommandInfo>>> + use<> {
        let commands = self.backend.run(
            "list_commands",
            move |s| async move { s.commands(&key).await },
        );
        async move { commands.await.ok() }
    }

    /// The workspace's files, for the composer's `@` list.
    pub fn list_files(&self, cwd: String) -> impl Future<Output = Vec<String>> + use<> {
        let files = self.backend.call(move |_| async move {
            tokio::task::spawn_blocking(move || {
                panoptes_core::files::list(
                    std::path::Path::new(&cwd),
                    panoptes_core::files::MAX_FILES,
                )
            })
            .await
            .unwrap_or_default()
        });
        async move { files.await.unwrap_or_default() }
    }

    /// Reads files picked or dropped on the composer; a failure shows in the
    /// error banner.
    pub fn read_attachments(
        &mut self,
        paths: Vec<std::path::PathBuf>,
        cx: &mut Context<Self>,
    ) -> Task<Option<Vec<Attachment>>> {
        let read = self.backend.call(move |_| async move {
            tokio::task::spawn_blocking(move || {
                paths
                    .iter()
                    .map(|path| panoptes_core::files::attachment(path))
                    .collect::<anyhow::Result<Vec<_>>>()
            })
            .await
            .map_err(anyhow::Error::from)
            .and_then(|read| read)
        });
        self.spawn(
            cx,
            async move { read.await.and_then(|read| read) },
            |this, read, cx| match read {
                Ok(read) => read,
                Err(error) => {
                    this.fail(ServiceError::other(format!("{error:#}")), cx);
                    Vec::new()
                }
            },
        )
    }

    /// Shows a failure in the window's error banner.
    pub fn show_error(&mut self, message: impl Into<String>, cx: &mut Context<Self>) {
        self.state.error = Some(message.into());
        cx.notify();
    }

    pub fn load_models(&mut self, key: String, cx: &mut Context<Self>) -> Task<Option<bool>> {
        let k = key.clone();
        let models = self
            .backend
            .run("list_models", move |s| async move { s.models(&k).await });
        self.spawn(cx, models, move |this, models, cx| match models {
            Ok(models) => {
                this.state.models.insert(key, models);
                true
            }
            Err(error) => {
                this.fail(error, cx);
                false
            }
        })
    }

    fn set_preferences(
        &mut self,
        work: impl Future<Output = Result<Preferences, ServiceError>> + 'static,
        cx: &mut Context<Self>,
    ) -> Task<Option<bool>> {
        self.spawn(cx, work, |this, preferences, cx| match preferences {
            Ok(preferences) => {
                this.state.preferences = preferences;
                true
            }
            Err(error) => {
                this.fail(error, cx);
                false
            }
        })
    }

    pub fn dismiss_permission_warning(&mut self, cx: &mut Context<Self>) {
        let work = self
            .backend
            .run("dismiss_permission_warning", |s| async move {
                s.dismiss_permission_warning().await
            });
        self.set_preferences(work, cx).detach();
    }

    pub fn save_profile(
        &mut self,
        id: Option<i64>,
        input: ProfileInput,
        cx: &mut Context<Self>,
    ) -> Task<Option<bool>> {
        let work = self.backend.run("save_profile", move |s| async move {
            s.save_profile(id, input).await
        });
        self.set_preferences(work, cx)
    }

    pub fn delete_profile(&mut self, id: i64, cx: &mut Context<Self>) {
        let work = self.backend.run("delete_profile", move |s| async move {
            s.delete_profile(id).await
        });
        self.set_preferences(work, cx).detach();
    }

    pub fn set_model_favorite(&mut self, model_id: String, favorite: bool, cx: &mut Context<Self>) {
        let work = self.backend.run("set_model_favorite", move |s| async move {
            s.set_model_favorite(model_id, favorite).await
        });
        self.set_preferences(work, cx).detach();
    }

    pub fn set_model_hidden(&mut self, model_id: String, hidden: bool, cx: &mut Context<Self>) {
        let work = self.backend.run("set_model_hidden", move |s| async move {
            s.set_model_hidden(model_id, hidden).await
        });
        self.set_preferences(work, cx).detach();
    }

    pub fn set_notification(
        &mut self,
        field: NotificationField,
        value: bool,
        cx: &mut Context<Self>,
    ) {
        // Reflect the click at once. Each field has its own SQL update, so a
        // quick click on another switch cannot restore this one's old value.
        self.state.preferences.notifications.set(field, value);
        cx.notify();
        let work = self.backend.run("set_notification", move |s| async move {
            s.set_notification(field, value).await
        });
        self.spawn(cx, work, |this, result, cx| match result {
            Ok(()) => true,
            Err(error) => {
                this.fail(error, cx);
                false
            }
        })
        .detach();
    }

    /// Switches one flag. The click shows at once; the answer from the
    /// backend replaces every flag, because the environment can override the
    /// one that moved.
    pub fn set_feature(&mut self, name: String, enabled: bool, cx: &mut Context<Self>) {
        if let Some(flag) = self
            .state
            .features
            .iter_mut()
            .find(|flag| flag.name == name)
        {
            flag.enabled = enabled;
        }
        cx.notify();
        let work = self.backend.run("set_feature", move |s| async move {
            s.set_feature(name, enabled).await
        });
        self.spawn(cx, work, |this, result, cx| match result {
            Ok(features) => {
                this.state.features = features;
                // A step switched off mid-session leaves nothing of its
                // offers, docks or checkpoint reads on screen.
                if !this.state.feature(Feature::TurnUndo) {
                    this.state.forget_undo_ui();
                }
                true
            }
            Err(error) => {
                this.fail(error, cx);
                false
            }
        })
        .detach();
    }

    pub fn set_cleanup_idle_days(
        &mut self,
        days: u32,
        cx: &mut Context<Self>,
    ) -> Task<Option<bool>> {
        let work = self
            .backend
            .run("set_cleanup_idle_days", move |s| async move {
                s.set_cleanup_idle_days(days).await
            });
        self.set_preferences(work, cx)
    }

    pub fn set_dark_mode(&mut self, dark: bool, cx: &mut Context<Self>) {
        let work = self.backend.run("set_dark_mode", move |s| async move {
            s.set_dark_mode(dark).await
        });
        self.set_preferences(work, cx).detach();
    }

    pub fn set_font_size(&mut self, percent: u32, cx: &mut Context<Self>) {
        let work = self.backend.run("set_font_size", move |s| async move {
            s.set_font_size(percent).await
        });
        self.set_preferences(work, cx).detach();
    }

    pub fn set_model(&mut self, key: String, model_id: String, cx: &mut Context<Self>) {
        let k = key.clone();
        let work = self.backend.run("set_model", move |s| async move {
            s.set_model(&k, model_id).await
        });
        self.spawn(cx, work, move |this, settings, cx| {
            this.keep_settings(&key, settings, cx)
        })
        .detach();
    }

    pub fn set_thinking_level(&mut self, key: String, level: String, cx: &mut Context<Self>) {
        let k = key.clone();
        let work = self.backend.run("set_thinking_level", move |s| async move {
            s.set_thinking_level(&k, level).await
        });
        self.spawn(cx, work, move |this, settings, cx| {
            this.keep_settings(&key, settings, cx)
        })
        .detach();
    }

    pub fn set_toggle(
        &mut self,
        key: String,
        toggle_id: String,
        enabled: bool,
        cx: &mut Context<Self>,
    ) {
        let k = key.clone();
        let work = self.backend.run("set_session_toggle", move |s| async move {
            s.set_toggle(&k, toggle_id, enabled).await
        });
        self.spawn(cx, work, move |this, settings, cx| {
            this.keep_settings(&key, settings, cx)
        })
        .detach();
    }

    pub fn abort(&mut self, key: String, cx: &mut Context<Self>) {
        let work = self
            .backend
            .run("abort", move |s| async move { s.abort(&key).await });
        self.spawn(cx, work, |this, done, cx| {
            if let Err(error) = done {
                this.fail(error, cx);
            }
        })
        .detach();
    }

    /// Answers a question or approval. The card goes at once, and comes back
    /// if the harness did not take the answer.
    pub fn answer(
        &mut self,
        question_id: String,
        answer: Answer,
        key: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let Some(key) = key
            .or_else(|| self.state.asker_of(&question_id))
            .or_else(|| self.state.active_key.clone())
        else {
            return;
        };
        let before = self.state.conversations.get(&key);
        let question =
            before.and_then(|c| c.questions.iter().find(|q| q.id == question_id).cloned());
        let approval =
            before.and_then(|c| c.approvals.iter().find(|a| a.id == question_id).cloned());
        self.state.conversation(&key).remove_question(&question_id);
        cx.notify();
        let (k, id) = (key.clone(), question_id.clone());
        let work = self.backend.run(
            "answer",
            move |s| async move { s.answer(&k, id, answer).await },
        );
        self.spawn(cx, work, move |this, done, cx| {
            let Err(error) = done else { return };
            let reopen = needs_reopen(&error);
            this.fail(error, cx);
            // The harness is still waiting, so the card comes back. A process
            // that has gone asks nothing any more.
            let Some(c) = this.state.conversations.get_mut(&key).filter(|_| !reopen) else {
                return;
            };
            if let Some(q) = question
                && !c.questions.iter().any(|q| q.id == question_id)
            {
                c.questions.push(q);
            }
            if let Some(a) = approval
                && !c.approvals.iter().any(|a| a.id == question_id)
            {
                c.approvals.push(a);
            }
        })
        .detach();
    }

    pub fn close(&mut self, key: String, cx: &mut Context<Self>) {
        let k = key.clone();
        let work = self.backend.call(move |s| async move { s.close(&k).await });
        self.spawn(cx, work, move |this, _, cx| {
            this.state.forget(&key);
            this.refresh(cx).detach();
        })
        .detach();
    }

    /// Asks for a folder and registers it as a project.
    pub fn pick_project(&mut self, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Add project".into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let Some(folder) = paths.first() else { return };
            let folder = folder.to_string_lossy().to_string();
            let _ = this.update(cx, |store, cx| store.add_project(folder, cx));
        })
        .detach();
    }

    /// Registers the git repository `folder` is in.
    pub fn add_project(&mut self, folder: String, cx: &mut Context<Self>) {
        let work = self.backend.run("add_project", move |s| async move {
            s.add_project(folder).await
        });
        self.spawn(cx, work, |this, done, cx| match done {
            Ok(_) => this.refresh(cx).detach(),
            Err(error) => this.fail(error, cx),
        })
        .detach();
    }

    pub fn remove_project(&mut self, id: i64, cx: &mut Context<Self>) -> Task<Option<bool>> {
        let work = self.backend.run("remove_project", move |s| async move {
            s.remove_project(id).await
        });
        self.spawn(cx, work, |this, done, cx| match done {
            Ok(()) => {
                this.refresh(cx).detach();
                true
            }
            Err(error) => {
                this.fail(error, cx);
                false
            }
        })
    }

    pub fn create_lane(
        &mut self,
        project_id: i64,
        task: String,
        main_checkout: bool,
        cx: &mut Context<Self>,
    ) -> Task<Option<Option<Lane>>> {
        let work = self.backend.run("create_lane", move |s| async move {
            s.create_lane(project_id, task, main_checkout).await
        });
        self.spawn(cx, work, |this, lane, cx| match lane {
            Ok(lane) => {
                this.refresh(cx).detach();
                Some(lane)
            }
            Err(error) => {
                if error.kind != ErrorKind::Cancelled {
                    this.fail(error, cx);
                }
                None
            }
        })
    }

    /// Creates a lane named after `task` and starts its first session with
    /// `options.prompt`, or the task itself when there is none.
    pub fn create_from_prompt(
        &mut self,
        project_id: i64,
        task: String,
        main_checkout: bool,
        options: SessionOptions,
        cx: &mut Context<Self>,
    ) -> Task<bool> {
        let lane = self.create_lane(project_id, task.clone(), main_checkout, cx);
        cx.spawn(async move |this, cx| {
            let Some(Some(lane)) = lane.await else {
                return false;
            };
            let options = SessionOptions {
                prompt: options.prompt.or(Some(task)),
                ..options
            };
            let Ok(created) = this.update(cx, |this, cx| this.create(lane.id, options, cx)) else {
                return false;
            };
            created.await;
            true
        })
    }

    pub fn cancel_lane_creation(&mut self, project_id: i64) {
        // The call runs on the backend whether or not its answer is awaited.
        drop(
            self.backend
                .call(move |s| async move { s.cancel_lane_creation(project_id) }),
        );
    }

    pub fn archive_lane(
        &mut self,
        id: i64,
        strategy: Option<ArchiveStrategy>,
        recovery: BranchRecovery,
        cx: &mut Context<Self>,
    ) -> Task<Option<Option<ArchiveLaneOutcome>>> {
        let work = self.closing_lane_sessions(id, "archive_lane", move |s| async move {
            s.archive_lane_recovering(id, strategy, recovery).await
        });
        self.spawn(cx, work, |this, (closed, outcome), cx| {
            this.forget_closed(&closed, cx);
            match outcome {
                Ok(outcome) => {
                    if matches!(outcome, ArchiveLaneOutcome::Archived) {
                        this.refresh(cx).detach();
                    }
                    Some(outcome)
                }
                Err(error) => {
                    this.fail(error, cx);
                    None
                }
            }
        })
    }

    /// Closes lane `id`'s idle sessions, then runs `then`. Archiving or
    /// deleting a lane implies closing them; the service refuses a session
    /// that is starting, Running or Waiting. Answers with the closed keys,
    /// which the caller forgets whether or not `then` worked.
    fn closing_lane_sessions<F, Fut, T>(
        &self,
        id: i64,
        command: &'static str,
        then: F,
    ) -> impl Future<Output = (Vec<String>, Result<T, ServiceError>)> + use<F, Fut, T>
    where
        F: FnOnce(Arc<Service>) -> Fut,
        Fut: Future<Output = Result<T, ServiceError>> + Send + 'static,
        T: Send + 'static,
    {
        let backend = self.backend.clone();
        async move {
            let closed = backend
                .run(
                    command,
                    move |s| async move { s.close_lane_sessions(id).await },
                )
                .await;
            match closed {
                Ok(closed) => (closed, backend.run(command, then).await),
                Err(error) => (Vec::new(), Err(error)),
            }
        }
    }

    fn forget_closed(&mut self, closed: &[String], cx: &mut Context<Self>) {
        for key in closed {
            self.state.forget(key);
        }
        if !closed.is_empty() {
            self.refresh(cx).detach();
        }
    }

    /// Worktree usage and safe idle lanes for one project, measured now.
    pub fn lane_cleanup(
        &self,
        project_id: i64,
    ) -> impl Future<Output = Result<LaneCleanup, String>> + use<> {
        let work = self.backend.run("lane_cleanup", move |s| async move {
            s.lane_cleanup(project_id).await
        });
        async move { work.await.map_err(|e| e.message) }
    }

    /// Removes stale Git administrative records, never a live worktree. A
    /// repository that could not be pruned is reported without hiding the
    /// ones that were.
    pub fn prune_worktrees(&mut self, cx: &mut Context<Self>) -> Task<Option<bool>> {
        let work = self.backend.run(
            "prune_worktrees",
            |s| async move { s.prune_worktrees().await },
        );
        self.spawn(cx, work, |this, done, cx| match done {
            Ok(pruned) => {
                if !pruned.errors.is_empty() {
                    this.show_error(pruned.errors.join(" \u{b7} "), cx);
                }
                true
            }
            Err(error) => {
                this.fail(error, cx);
                false
            }
        })
    }

    /// Shows a worktree in Finder. `open -R` selects it there, and waiting on
    /// the child in a blocking task keeps it from being left a zombie.
    pub fn reveal_in_finder(&mut self, path: String, cx: &mut Context<Self>) -> Task<Option<()>> {
        let opened = self.backend.call(move |_| async move {
            tokio::task::spawn_blocking(move || {
                std::process::Command::new("open")
                    .arg("-R")
                    .arg(&path)
                    .status()
            })
            .await
            .map_err(anyhow::Error::from)
            .and_then(|status| status.map_err(anyhow::Error::from))
        });
        self.spawn(
            cx,
            async move { opened.await.and_then(|opened| opened) },
            |this, opened, cx| match opened {
                Ok(status) if status.success() => {}
                Ok(status) => {
                    this.show_error(format!("Finder could not show the worktree ({status})"), cx)
                }
                Err(error) => {
                    this.show_error(format!("Could not reveal the worktree: {error:#}"), cx)
                }
            },
        )
    }

    /// Archives independently, preserving any dirty lane as a checkpoint.
    pub fn archive_lanes(
        &mut self,
        ids: Vec<i64>,
        cx: &mut Context<Self>,
    ) -> Task<ArchiveLanesResult> {
        let backend = self.backend.clone();
        cx.spawn(async move |this, cx| {
            let mut result = ArchiveLanesResult::default();
            // Different lanes can share a repository. Archive one at a time
            // rather than racing their Git housekeeping and checkpoint writes.
            for lane_id in ids {
                let outcome = backend
                    .run("archive_lane", move |s| async move {
                        s.archive_lane_recovering(
                            lane_id,
                            Some(ArchiveStrategy::Checkpoint),
                            BranchRecovery::None,
                        )
                        .await
                    })
                    .await;
                match outcome {
                    Ok(ArchiveLaneOutcome::Archived) => result.archived += 1,
                    Ok(ArchiveLaneOutcome::DetachedHead { .. }) => result.failed.push((
                        lane_id,
                        "Needs branch recovery; archive it from its lane menu.".into(),
                    )),
                    Ok(ArchiveLaneOutcome::OtherBranch { .. }) => result.failed.push((
                        lane_id,
                        "Is on another branch; archive it from its lane menu.".into(),
                    )),
                    Ok(ArchiveLaneOutcome::Dirty { .. }) => result.failed.push((
                        lane_id,
                        "Its worktree changed. Scan again before archiving it.".into(),
                    )),
                    Err(error) => result.failed.push((lane_id, error.message)),
                }
            }
            if let Ok(refreshed) = this.update(cx, |this, cx| this.refresh(cx)) {
                refreshed.await;
            }
            result
        })
    }

    /// Saves a detached HEAD on the lane branch, leaving the worktree in place.
    pub fn create_lane_branch(&mut self, id: i64, cx: &mut Context<Self>) -> Task<Option<bool>> {
        let work = self.backend.run("create_lane_branch", move |s| async move {
            s.create_lane_branch(id).await
        });
        self.spawn(cx, work, |this, done, cx| match done {
            Ok(()) => {
                this.refresh(cx).detach();
                true
            }
            Err(error) => {
                this.fail(error, cx);
                false
            }
        })
    }

    pub fn restore_lane(&mut self, id: i64, cx: &mut Context<Self>) {
        let work = self.backend.run(
            "restore_lane",
            move |s| async move { s.restore_lane(id).await },
        );
        self.spawn(cx, work, |this, done, cx| match done {
            Ok(_) => this.refresh(cx).detach(),
            Err(error) => this.fail(error, cx),
        })
        .detach();
    }

    /// Permanently deletes a lane after explicit confirmation in the UI.
    pub fn delete_lane(
        &mut self,
        id: i64,
        confirmed: bool,
        cx: &mut Context<Self>,
    ) -> Task<Option<Option<DeleteLaneOutcome>>> {
        let work = self.closing_lane_sessions(id, "delete_lane", move |s| async move {
            s.delete_lane_confirmed(id, confirmed).await
        });
        self.spawn(cx, work, move |this, (closed, outcome), cx| {
            this.forget_closed(&closed, cx);
            match outcome {
                Ok(outcome) => {
                    if matches!(outcome, DeleteLaneOutcome::Deleted) {
                        let keys: Vec<String> = this
                            .state
                            .sessions
                            .iter()
                            .filter(|s| s.lane_id == Some(id))
                            .map(|s| s.key.clone())
                            .collect();
                        for key in keys {
                            this.state.forget(&key);
                        }
                        this.refresh(cx).detach();
                    }
                    Some(outcome)
                }
                Err(error) => {
                    this.fail(error, cx);
                    None
                }
            }
        })
    }

    /// Opens the event log folder in the file manager.
    pub fn show_logs(&mut self, cx: &mut Context<Self>) {
        let dir = self.backend.logs_dir.clone();
        cx.open_with_system(&dir);
    }

    pub fn dismiss_error(&mut self, cx: &mut Context<Self>) {
        self.state.error = None;
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::sidebar::tests::session;
    use panoptes_core::service::StatusChanged;
    use panoptes_core::store::{LaneState, UndoState};
    use panoptes_harness::{Message, Role};

    fn opened(key: &str, history: Vec<Message>) -> OpenedSession {
        OpenedSession {
            key: key.into(),
            history,
            unguarded_tools: false,
            preview: false,
            status: SessionStatus::Done,
            replay: Vec::new(),
        }
    }

    fn message(id: &str) -> Message {
        Message {
            id: id.into(),
            role: Role::User,
            blocks: Vec::new(),
            timestamp: None,
            error: None,
            stopped: false,
            usage: None,
        }
    }

    /// A settled turn as the lane reports it, with `files` counted in one
    /// worktree and the undo record it carries.
    fn turn_summary(
        turn: u32,
        files: Option<u64>,
        undo: Option<panoptes_core::service::TurnUndoSummary>,
    ) -> panoptes_core::service::TurnSummary {
        panoptes_core::service::TurnSummary {
            lane_id: 7,
            turn,
            message_id: Some(format!("u{turn}")),
            prompt_label: format!("prompt {turn}"),
            outcome: Some(panoptes_core::store::TurnOutcome::Done),
            started_at: 0,
            settled_at: Some(1),
            worktrees: vec![panoptes_core::service::TurnWorktreeSummary {
                project_id: 1,
                project_name: "web".into(),
                boundary: panoptes_core::store::Boundary::Exact,
                human_edits_before: false,
                files_changed: files,
                added: files,
                removed: Some(0),
                available: files.is_some(),
            }],
            undo,
        }
    }

    fn undo_flag(enabled: bool) -> FeatureFlag {
        FeatureFlag {
            name: Feature::TurnUndo.name(),
            label: Feature::TurnUndo.label(),
            detail: Feature::TurnUndo.detail(),
            enabled,
        }
    }

    fn event(key: &str, event: HarnessEvent) -> SessionEvent {
        SessionEvent {
            key: key.into(),
            event: SessionUpdate::Harness(event),
        }
    }

    #[::core::prelude::v1::test]
    fn only_running_or_waiting_sessions_count_as_an_active_run() {
        let mut state = State::default();
        assert!(!state.has_active_run());
        for (status, active) in [
            (SessionStatus::Idle, false),
            (SessionStatus::Done, false),
            (SessionStatus::Failed, false),
            (SessionStatus::Waiting, true),
            (SessionStatus::Running, true),
        ] {
            state.on_event(SessionEvent {
                key: "k".into(),
                event: SessionUpdate::Status(StatusChanged { status }),
            });
            assert_eq!(state.has_active_run(), active, "{status:?}");
        }
    }

    #[::core::prelude::v1::test]
    fn a_status_that_arrived_while_opening_wins() {
        let mut state = State::default();
        state.on_event(SessionEvent {
            key: "k".into(),
            event: SessionUpdate::Status(StatusChanged {
                status: SessionStatus::Running,
            }),
        });
        state.adopt_opened(opened("k", vec![message("a")]), None);
        assert_eq!(state.status("k"), SessionStatus::Running);
        assert_eq!(state.active_key.as_deref(), Some("k"));
        assert_eq!(state.conversations["k"].messages.len(), 1);
    }

    #[::core::prelude::v1::test]
    fn a_run_that_started_meanwhile_keeps_the_streamed_messages() {
        let mut state = State::default();
        let epoch = state.bump("k");
        state.on_event(event("k", HarnessEvent::RunStarted));
        state.adopt_opened(opened("k", vec![message("old")]), Some(epoch));
        assert!(state.conversations["k"].messages.is_empty());
    }

    #[::core::prelude::v1::test]
    fn a_settled_run_reloads_history_settings_and_the_listing() {
        let mut state = State::default();
        let effects = state.on_event(event("k", HarnessEvent::RunSettled { aborted: false }));
        assert_eq!(
            effects,
            [
                Effect::ReloadHistory("k".into()),
                Effect::LoadSettings("k".into()),
                Effect::Refresh
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn a_settled_run_refreshes_the_lane_review_on_screen() {
        let mut state = State::default();
        let mut lane_session = session("k");
        lane_session.lane_id = Some(7);
        state.sessions = vec![lane_session.clone()];
        state.reviews.insert(7, ReviewState::new(7));
        // A hidden review is not rewritten by a run: the next opening reads
        // it again, and the comparison costs Git objects nobody asked for.
        let effects = state.on_event(event("k", HarnessEvent::RunSettled { aborted: false }));
        assert!(!effects.contains(&Effect::RefreshReview(7)));
        state.reviews.get_mut(&7).unwrap().visible = true;
        let effects = state.on_event(event("k", HarnessEvent::RunSettled { aborted: false }));
        assert!(effects.contains(&Effect::RefreshReview(7)));
    }

    #[::core::prelude::v1::test]
    fn forgetting_a_session_clears_what_was_kept() {
        let mut state = State::default();
        state.adopt_opened(opened("k", Vec::new()), None);
        state.turns.insert("k".into(), TurnCheckpoints::default());
        state
            .undo_docks
            .insert("k".into(), UndoDock::Reading { turn: 4 });
        state.forget("k");
        assert!(state.active_key.is_none());
        assert!(state.conversations.is_empty());
        assert!(state.turns.is_empty());
        assert!(state.undo_docks.is_empty());
    }

    #[::core::prelude::v1::test]
    fn the_transcript_offers_undo_only_while_its_flag_is_on() {
        let mut state = State::default();
        let mut track = TurnCheckpoints::default();
        let generation = track.begin_refresh();
        assert!(track.apply_refresh(generation, &[turn_summary(4, Some(2), None)]));
        state.turns.insert("k".into(), track);

        // Off, the transcript is what it was before undo existed.
        assert_eq!(state.turn_undo("k", "u4"), None);
        assert_eq!(state.undo_dock("k"), None);

        state.features = vec![undo_flag(true)];
        assert_eq!(
            state.turn_undo("k", "u4"),
            Some(TurnUndo::Offer { turn: 4 })
        );
        state.statuses.insert("k".into(), SessionStatus::Running);
        assert_eq!(state.turn_undo("k", "u4"), None, "a run is going");
    }

    #[::core::prelude::v1::test]
    fn an_undo_answer_only_lands_on_the_dock_that_asked_for_it() {
        let mut state = State {
            features: vec![undo_flag(true)],
            ..State::default()
        };
        let first = state.begin_undo("k", 4);
        assert_eq!(state.undo_dock("k"), Some(&UndoDock::Reading { turn: 4 }));
        let second = state.begin_undo("k", 5);
        // The answer to the first request describes a dock nobody sees now.
        assert!(!state.apply_undo("k", first, UndoDock::Removing { turn: 4 }));
        assert!(state.apply_undo("k", second, UndoDock::Removing { turn: 5 }));

        // A dock closed by the user drops what is still in flight.
        state.cancel_undo("k");
        assert!(state.undo_dock("k").is_none());
        assert!(!state.apply_undo("k", second, UndoDock::Removing { turn: 5 }));
    }

    #[::core::prelude::v1::test]
    fn a_switched_off_flag_drops_every_offer_dock_and_checkpoint() {
        let mut state = State {
            features: vec![undo_flag(true)],
            ..State::default()
        };
        let mut track = TurnCheckpoints::default();
        let generation = track.begin_refresh();
        assert!(track.apply_refresh(generation, &[turn_summary(4, Some(2), None)]));
        state.turns.insert("k".into(), track);
        let generation = state.begin_undo("k", 4);
        assert!(state.apply_undo("k", generation, UndoDock::Removing { turn: 4 }));

        state.features = vec![undo_flag(false)];
        state.forget_undo_ui();

        assert!(state.undo_dock("k").is_none());
        assert!(state.turns["k"].turn("u4").is_none());
        assert_eq!(state.turn_undo("k", "u4"), None);
    }

    #[::core::prelude::v1::test]
    fn only_the_undo_flag_asks_a_settled_lane_run_for_its_turns() {
        let mut state = State::default();
        let mut lane_session = session("k");
        lane_session.lane_id = Some(7);
        state.sessions = vec![lane_session];
        // Off, a settled run asks for exactly what it asked for before.
        let effects = state.on_event(event("k", HarnessEvent::RunSettled { aborted: false }));
        assert!(!effects.contains(&Effect::RefreshTurns("k".into())));

        state.features = vec![FeatureFlag {
            name: Feature::TurnUndo.name(),
            label: Feature::TurnUndo.label(),
            detail: Feature::TurnUndo.detail(),
            enabled: true,
        }];
        let effects = state.on_event(event("k", HarnessEvent::RunSettled { aborted: false }));
        assert_eq!(effects.last(), Some(&Effect::RefreshTurns("k".into())));

        // A conversation with no lane has no turn to name, so nothing is read.
        state.sessions = vec![session("k")];
        let effects = state.on_event(event("k", HarnessEvent::RunSettled { aborted: false }));
        assert!(!effects.contains(&Effect::RefreshTurns("k".into())));
    }

    #[::core::prelude::v1::test]
    fn a_listing_drops_turns_of_sessions_it_no_longer_holds() {
        let mut state = State::default();
        state.turns.insert("k".into(), TurnCheckpoints::default());
        state.apply_listing(
            Listing {
                sessions: vec![session("other")],
                projects: Vec::new(),
                lanes: Vec::new(),
                navigation: Vec::new(),
                errors: Vec::new(),
            },
            Folders::default(),
        );
        assert!(state.turns.is_empty());
    }

    /// An undo record of one turn as the lane reports it.
    fn applied_undo(id: i64) -> panoptes_core::service::TurnUndoSummary {
        panoptes_core::service::TurnUndoSummary {
            id,
            group_id: format!("undo:7:4:{id}"),
            kind: panoptes_core::store::UndoKind::Undo,
            why: None,
            state: UndoState::Applied,
        }
    }

    /// The dock a finished removal shows, naming the record a restore takes.
    fn removal(turn: u32, undo_id: i64) -> UndoDock {
        UndoDock::Removed(UndoRemoval {
            turn,
            undo_id,
            worktrees: vec![panoptes_core::service::UndoWorktreeChange {
                project_id: 1,
                project_name: "web".into(),
                files: 1,
                paths: vec!["src/login.tsx".into()],
            }],
        })
    }

    #[::core::prelude::v1::test]
    fn the_key_targets_the_newest_undo_the_lane_still_has_in_place() {
        let mut state = State {
            features: vec![undo_flag(true)],
            ..State::default()
        };
        assert_eq!(state.undo_restore_target("k"), None, "nothing was undone");

        let mut track = TurnCheckpoints::default();
        let generation = track.begin_refresh();
        assert!(track.apply_refresh(
            generation,
            &[
                turn_summary(2, Some(1), Some(applied_undo(11))),
                turn_summary(4, Some(1), Some(applied_undo(12))),
            ]
        ));
        state.turns.insert("k".into(), track);
        assert_eq!(state.undo_restore_target("k"), Some(12), "the newest");

        // Once that undo is back, the key has nothing to take back: it does
        // not walk down to the older one.
        let track = state.turns.get_mut("k").unwrap();
        let generation = track.begin_refresh();
        assert!(track.apply_refresh(
            generation,
            &[
                turn_summary(2, Some(1), Some(applied_undo(11))),
                turn_summary(
                    4,
                    Some(1),
                    Some(panoptes_core::service::TurnUndoSummary {
                        state: UndoState::Restored,
                        ..applied_undo(12)
                    })
                ),
            ]
        ));
        assert_eq!(state.undo_restore_target("k"), None);

        // Off, the key changes nothing at all.
        state.features = vec![undo_flag(false)];
        state.undo_docks.insert("k".into(), removal(4, 12));
        assert_eq!(state.undo_restore_target("k"), None);
    }

    #[::core::prelude::v1::test]
    fn the_key_reads_the_removal_the_dock_still_reports() {
        // A window that undid a turn has its dock before its turn read has
        // answered, and the record the dock names is the newest by then.
        let mut state = State {
            features: vec![undo_flag(true)],
            ..State::default()
        };
        state.undo_docks.insert("k".into(), removal(4, 11));
        assert_eq!(state.undo_restore_target("k"), Some(11));

        // A dock that is not about a finished removal names no record.
        state
            .undo_docks
            .insert("k".into(), UndoDock::Reading { turn: 4 });
        assert_eq!(state.undo_restore_target("k"), None);

        // Once the turn read reports a record, the record decides: a restored
        // one leaves nothing to take back, even while a dock still names it.
        state.undo_docks.insert("k".into(), removal(4, 11));
        let mut track = TurnCheckpoints::default();
        let generation = track.begin_refresh();
        assert!(track.apply_refresh(
            generation,
            &[turn_summary(
                4,
                Some(1),
                Some(panoptes_core::service::TurnUndoSummary {
                    state: UndoState::Restored,
                    ..applied_undo(11)
                })
            )]
        ));
        state.turns.insert("k".into(), track);
        assert_eq!(state.undo_restore_target("k"), None);
    }

    #[::core::prelude::v1::test]
    fn the_dock_of_a_removal_waits_for_the_next_prompt() {
        let mut state = State {
            features: vec![undo_flag(true)],
            ..State::default()
        };
        state.undo_docks.insert("k".into(), removal(4, 11));
        state.prompt_sent("k");
        assert!(state.undo_dock("k").is_none(), "the prompt was sent");

        // An offer that a prompt interrupts is not the same thing: only the
        // report of a finished removal waits for the message.
        state
            .undo_docks
            .insert("k".into(), UndoDock::Reading { turn: 4 });
        state.prompt_sent("k");
        assert!(state.undo_dock("k").is_some());
    }

    #[::core::prelude::v1::test]
    fn a_preview_is_marked_until_the_session_is_resumed() {
        let mut state = State::default();
        let mut preview = opened("k", Vec::new());
        preview.preview = true;
        state.adopt_opened(preview, None);
        assert!(state.previews.contains("k"));
        state.adopt_opened(opened("k", Vec::new()), None);
        assert!(!state.previews.contains("k"));
    }

    #[::core::prelude::v1::test]
    fn notification_labels_name_lanes_titles_and_unknown_sessions() {
        let mut state = State::default();
        state.lanes.push(Lane {
            id: 7,
            project_id: 1,
            name: "Fix login".into(),
            task: "Fix login".into(),
            branch: "fix-login".into(),
            state: LaneState::Active,
            worktrees: Vec::new(),
        });
        let mut new = session("new");
        new.lane_id = Some(7);
        new.title = "New session".into();
        let mut titled = session("titled");
        titled.lane_id = Some(7);
        titled.title = "Retry the request".into();
        let mut loose = session("loose");
        loose.title = "A conversation".into();
        state.sessions = vec![new, titled, loose];

        assert_eq!(state.session_label("new"), "Fix login");
        assert_eq!(
            state.session_label("titled"),
            "Fix login: Retry the request"
        );
        assert_eq!(state.session_label("loose"), "A conversation");
        assert_eq!(state.session_label("missing"), "A session");
    }

    #[::core::prelude::v1::test]
    fn a_busy_session_steers_unless_queued() {
        let mut state = State::default();
        assert_eq!(state.prompt_mode("k", true), PromptMode::Start);
        state.conversation("k").busy = true;
        assert_eq!(state.prompt_mode("k", false), PromptMode::Steer);
        assert_eq!(state.prompt_mode("k", true), PromptMode::FollowUp);
        let _ = session("x");
    }
}
