//! The project page: the project's name and counts, the page-wide search and
//! filters, and either a graph or a table of the checks its repositories run.
//!
//! Every repository shows as a graph of repositories and categories, or as a
//! table with a row per repository and a column per category. One repository
//! shows as three lanes of source files, checks and triggers, or as the
//! category columns themselves. Selecting a node, a cell or a card opens a
//! detail panel beside it.
//!
//! [`ProjectPageView`] is the page's single stateful view: it keeps the
//! view-local state (the mode, the search, the filters, the selection and the
//! boards whose file list is open) in one entity, so the state survives the
//! new page the store sends on every poll and is cleared only when the page
//! shows another project. The models the page shows come from
//! [`crate::project_graph`]; the copy and the layout live here.
//!
//! Every node, card and control is a tab stop: it takes the focus and Enter or
//! Space does what a click does, so nothing on the page is mouse-only.

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::model::{BoardSummary, Category, Check, CheckBoard, ProjectId, Trigger};

use crate::ds::{
    self, Button, FieldState, RADIUS_LG, RADIUS_MD, RADIUS_SM, RADIUS_XS, Tooltip, Type as _,
    input_frame,
};
use crate::project_graph::{
    CATEGORIES, CATEGORY_COUNT, CheckKey, Detail, Filters, GraphPoint, Matrix, MatrixCell,
    MatrixRow, NodeArea, OverviewGraph, OverviewNodeId, RepoGraph, RepoNodeId, TRIGGERS,
    any_scanned, base_name, card_selector, category_detail, category_id, category_node_selector,
    category_title, category_total, check_detail, check_graph, check_key, check_node_selector,
    count, edge_curve, filtered_line, matched_checks, matrix, matrix_cell_selector, overview_graph,
    plural, repository_caption, repository_detail, repository_node_selector, source_detail,
    source_line, source_node_selector, total_checks, trigger_counts, trigger_detail, trigger_id,
    trigger_label, trigger_node_selector, visible_checks, visible_columns,
};
use crate::state::{Action, Dispatch, FolderBoard, ProjectPage};
use crate::theme::{Palette, PaletteExt as _};
use crate::zoom::px;

/// The label above the page's checks, already upper-cased.
pub const LABEL: &str = "VERIFICATION SET UP IN THE REPOSITORIES";
/// The label above the checks of one selected repository.
pub const LABEL_ONE: &str = "VERIFICATION SET UP IN THE REPOSITORY";
/// What the page says when the search and filters keep no check.
pub const NO_MATCHES: &str = "No checks match the current search and filters.";
/// What a scanned repository with nothing to show says.
pub const NO_CHECKS: &str = "No checks discovered in scanned sources.";
/// What the page says when its project holds no repository at all.
pub const NO_REPOSITORIES: &str = "This project holds no git repository yet.";
/// What the detail panel says when the filters have hidden its selection.
pub const HIDDEN_SELECTION: &str = "The current search and filters hide this selection.";

/// The narrowest a category column gets before the columns scroll sideways.
pub const COLUMN_MIN_WIDTH: f32 = 180.;
/// The widest the page's body gets.
pub const PAGE_WIDTH: f32 = 1240.;
/// How much of a repository's graph is on show before it scrolls: 100 checks
/// would otherwise push the compact list thousands of pixels down.
pub const GRAPH_MAX_HEIGHT: f32 = 520.;

/// The box an edge's count is centred in: wide enough for a four-digit count.
const EDGE_LABEL_BOX: f32 = 40.;

/// A matrix cell's width, and the width of its row's name and count columns.
const CELL_WIDTH: f32 = 86.;
const ROW_NAME_WIDTH: f32 = 220.;
const ROW_COUNT_WIDTH: f32 = 120.;
/// The distance between two neighbours of a matrix row or heading.
const MATRIX_GAP: f32 = 2.;
/// The matrix's full width, so its columns stay put and scroll sideways
/// instead of squeezing.
const MATRIX_WIDTH: f32 = ROW_NAME_WIDTH
    + CELL_WIDTH * CATEGORY_COUNT as f32
    + ROW_COUNT_WIDTH
    + MATRIX_GAP * (CATEGORY_COUNT + 1) as f32;
/// A card's width in the selected repository's graph view.
const COMPACT_CARD_WIDTH: f32 = 300.;

/// What the confirm says before a project is removed.
pub fn confirm_line(name: &str) -> String {
    format!("Remove {name} from Panoptes? Its folders stay as they are.")
}

/// The line under the project's name: "2 folders · 2 git repos".
pub fn counts_line(folders: u32, repos: u32) -> String {
    format!(
        "{} · {}",
        plural(folders, "folder"),
        plural(repos, "git repo")
    )
}

/// A board's summary: "11 checks · 7 run before every push and again in CI
/// · 1 only by hand". The count is the subject, so one check runs and
/// several run; the by-hand part is left out when there are none.
pub fn summary_line(summary: &BoardSummary) -> String {
    let run = if summary.push_and_ci == 1 {
        "runs"
    } else {
        "run"
    };
    let mut line = format!(
        "{} · {} {run} before every push and again in CI",
        plural(summary.total, "check"),
        summary.push_and_ci
    );
    if summary.by_hand_only > 0 {
        line.push_str(&format!(" · {} only by hand", summary.by_hand_only));
    }
    line
}

/// A board's scanned files, as the count its header shows: "7 files".
pub fn files_label(scanned: usize) -> String {
    plural(count(scanned), "file")
}

/// A source's summary on a collapsed card: its only source's `file:line`,
/// how many sources it has when there are several, or nothing.
pub fn source_summary(check: &Check) -> String {
    match check.sources.as_slice() {
        [] => String::new(),
        [only] => source_line(only),
        several => plural(count(several.len()), "source"),
    }
}

/// What a matrix cell shows: a count, a dash for a category the repository
/// has no check in, or a question mark while it has not been scanned.
pub fn cell_text(cell: MatrixCell) -> String {
    match cell {
        MatrixCell::NotScanned => "?".to_string(),
        MatrixCell::Absent => "–".to_string(),
        MatrixCell::Present(n) => n.to_string(),
    }
}

/// Which of the page's two views is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Mode {
    /// The graphs: repositories and categories, or one repository's lanes.
    #[default]
    Graph,
    /// The tables: the matrix, or one repository's category columns.
    Table,
}

/// Both modes, in the order the toggle shows them.
pub const MODES: [Mode; 2] = [Mode::Graph, Mode::Table];

/// A mode's name in the toggle.
pub fn mode_label(mode: Mode) -> &'static str {
    match mode {
        Mode::Graph => "Graph",
        Mode::Table => "Table",
    }
}

/// A mode as a selector part.
pub fn mode_id(mode: Mode) -> &'static str {
    match mode {
        Mode::Graph => "graph",
        Mode::Table => "table",
    }
}

/// Every debug selector on a page that can take the keyboard focus: the two
/// mode chips, a chip per trigger, the graph's nodes, the matrix's rows, cells
/// and column headings, the compact repository list's rows and the check
/// cards. The set is a superset of what any filter draws, so the view can keep
/// a focus handle for every control it may show.
pub fn focus_selectors(page: &ProjectPage) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for mode in MODES {
        keys.insert(format!("mode-{}", mode_id(mode)));
    }
    for trigger in TRIGGERS {
        keys.insert(format!("trigger-chip-{}", trigger_id(trigger)));
    }
    for category in CATEGORIES {
        keys.insert(category_node_selector(category));
        keys.insert(format!("matrix-column:{}", category_id(category)));
    }
    for folder in &page.boards {
        let repo = &folder.folder;
        keys.insert(repository_node_selector(repo));
        keys.insert(format!("repo-row:{}", repo.display()));
        keys.insert(format!("matrix-name:{}", repo.display()));
        for category in CATEGORIES {
            keys.insert(matrix_cell_selector(repo, category));
            keys.insert(format!(
                "column-heading:{}:{}",
                repo.display(),
                category_title(category)
            ));
        }
        for trigger in TRIGGERS {
            keys.insert(trigger_node_selector(repo, trigger));
        }
        let Some(board) = &folder.board else {
            continue;
        };
        for check in board.columns.iter().flat_map(|(_, checks)| checks) {
            let key = check_key(repo, check);
            keys.insert(card_selector(&key));
            keys.insert(check_node_selector(&key));
            for source in &check.sources {
                keys.insert(source_node_selector(repo, &source.file));
            }
        }
    }
    keys
}

/// How many checks the page holds and how many the filters keep.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Counts {
    matched: u32,
    total: u32,
}

/// What the detail panel describes, if anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
enum Selection {
    #[default]
    None,
    Check(CheckKey),
    Source {
        repo: PathBuf,
        file: PathBuf,
    },
    Trigger(Trigger),
    Repository(PathBuf),
    Category(Category),
}

/// What activating a node, a card or a control does. A click and the Enter or
/// Space key both run it, so neither is the only way in.
type Activate = Rc<dyn Fn(&mut Window, &mut App)>;

/// One node to draw: its box, its labels and how it is drawn.
struct NodeView {
    selector: String,
    area: NodeArea,
    label: String,
    caption: String,
    /// What hovering says in full, when the box cuts the label short.
    tooltip: String,
    selected: bool,
    dimmed: bool,
}

/// A text node that tests can find by its content (`text:<content>`).
fn text(content: impl Into<SharedString>) -> Div {
    let content = content.into();
    let selector = format!("text:{content}");
    div().debug_selector(|| selector).child(content)
}

/// One painted edge: where it runs, and how it is drawn.
struct EdgeLine {
    from: GraphPoint,
    to: GraphPoint,
    highlighted: bool,
    dimmed: bool,
}

/// The canvas under a graph's nodes: every edge as a path, so nothing is a
/// clickable edge and no execution or dependency is implied.
fn edge_layer(width: f32, height: f32, lines: Vec<EdgeLine>, p: &Palette) -> Div {
    let (strong, normal, faint) = (p.line_strong, p.line, p.line_strong.opacity(0.25));
    div().absolute().top_0().left_0().child(
        canvas(
            |_, _, _| (),
            // `paint_path` draws in window coordinates and the graph's points
            // are the frame's own, so every edge starts from the canvas's
            // origin: wherever the page and its scroll put the frame.
            move |bounds, _, window, _| {
                for line in &lines {
                    let (color, weight) = if line.highlighted {
                        (strong, 1.5)
                    } else if line.dimmed {
                        (faint, 1.)
                    } else {
                        (normal, 1.)
                    };
                    if let Some(path) = edge_path(bounds.origin, line, weight) {
                        window.paint_path(path, color);
                    }
                }
            },
        )
        .w(px(width))
        .h(px(height)),
    )
}

/// One edge as a path in window coordinates: a curve that leaves its start
/// and enters its end horizontally, placed at `origin`, the canvas's corner.
fn edge_path(
    origin: Point<Pixels>,
    line: &EdgeLine,
    weight: f32,
) -> Option<gpui_kit::Path<Pixels>> {
    let at =
        |point_in_frame: GraphPoint| origin + point(px(point_in_frame.x), px(point_in_frame.y));
    let curve = edge_curve(line.from, line.to);
    let mut builder = PathBuilder::stroke(px(weight));
    builder.move_to(at(curve.start));
    builder.cubic_bezier_to(at(curve.end), at(curve.control_a), at(curve.control_b));
    builder.build().ok()
}

/// The middle of an edge: where its label sits.
fn edge_middle(edge: &EdgeLine) -> GraphPoint {
    GraphPoint {
        x: (edge.from.x + edge.to.x) / 2.,
        y: (edge.from.y + edge.to.y) / 2.,
    }
}

/// One edge's count, as a small label centred on the edge's middle. `index`
/// keeps two edges carrying the same count apart, so their element ids differ.
fn edge_label(index: usize, at: GraphPoint, label: String, p: &Palette) -> Stateful<Div> {
    let selector = format!("edge-count:{index}:{label}");
    let id = SharedString::from(selector.clone());
    // A box of fixed size centred on the point holds the label, so a count
    // of any width sits on the line rather than starting at it.
    div()
        .id(id)
        .debug_selector(move || selector)
        .absolute()
        .left(px(at.x - EDGE_LABEL_BOX / 2.))
        .top(px(at.y - EDGE_LABEL_BOX / 2.))
        .w(px(EDGE_LABEL_BOX))
        .h(px(EDGE_LABEL_BOX))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .px(px(4.))
                .rounded(px(RADIUS_XS))
                .bg(p.bg)
                .t_caption()
                .text_color(p.ink_muted)
                .child(label),
        )
}

/// The project page's stateful view. Make it once with
/// [`ProjectPageView::new`] and hand it every new page model with
/// [`ProjectPageView::set_page`].
pub struct ProjectPageView {
    dispatch: Dispatch,
    page: Option<ProjectPage>,
    /// The project the view-local state belongs to. Another project's page
    /// clears it.
    project: Option<ProjectId>,
    /// The repository the page showed, so another repository's page can drop
    /// the selection a check or a source was picked on.
    repo: Option<PathBuf>,
    /// The search field, whose text is the page's text query.
    query: Entity<InputState>,
    /// Keeps the page redrawing while the query changes.
    _query_changes: Subscription,
    mode: Mode,
    /// The triggers the filter keeps; empty keeps every check.
    triggers: BTreeSet<Trigger>,
    /// The category the filter keeps, if any.
    category: Option<Category>,
    selection: Selection,
    /// The boards whose scanned files are listed.
    files_open: BTreeSet<PathBuf>,
    /// The focus handle of every node and control, by its debug selector, so
    /// the keyboard can reach them and keeps them across the page's polls.
    focus: HashMap<String, FocusHandle>,
}

impl ProjectPageView {
    /// An empty page that sends what the user does through `dispatch`.
    pub fn new(dispatch: Dispatch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| {
            InputState::new(window, cx).placeholder("Search repositories, checks and sources")
        });
        let query_changes = cx.subscribe(&query, |_, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        });
        Self {
            dispatch,
            page: None,
            project: None,
            repo: None,
            query,
            _query_changes: query_changes,
            mode: Mode::Graph,
            triggers: BTreeSet::new(),
            category: None,
            selection: Selection::None,
            files_open: BTreeSet::new(),
            focus: HashMap::new(),
        }
    }

    /// Shows `page`, or nothing when no project is shown. The view-local
    /// state is kept while the page shows the same project and is cleared
    /// when it shows another one. On another repository's page a check or a
    /// source selection goes, while the category a matrix cell asked for
    /// stays.
    pub fn set_page(
        &mut self,
        page: Option<ProjectPage>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let keys = page.as_ref().map(focus_selectors).unwrap_or_default();
        self.focus.retain(|key, _| keys.contains(key));
        for key in keys {
            self.focus
                .entry(key)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        let mut changed = self.page != page;
        if let Some(id) = page.as_ref().map(|page| page.id.clone())
            && self.project.as_ref() != Some(&id)
        {
            self.mode = Mode::Graph;
            self.triggers.clear();
            self.category = None;
            self.selection = Selection::None;
            self.files_open.clear();
            self.query
                .update(cx, |state, cx| state.set_value("", window, cx));
            self.project = Some(id);
            changed = true;
        }
        let repo = page.as_ref().and_then(|page| page.selected_repo.clone());
        let repo_changed = self.repo != repo;
        if repo_changed {
            // A check or a source belongs to the page it was selected on. The
            // category a matrix cell opened its repository with stays, so the
            // detail it promised is on show on the page that lands.
            let kept_category = match self.selection {
                Selection::Category(category) => self.category == Some(category),
                _ => false,
            };
            if !kept_category {
                self.selection = Selection::None;
            }
            self.repo = repo;
            changed = true;
        }
        self.page = page;
        // Another repository's page replaces the controls the keyboard could
        // be on, even where the focus handle is still in this view's
        // superset (a matrix cell's selector stays on the page that lands).
        // Move the focus to the search, which every page draws, rather than
        // leave the window with no rendered control.
        if repo_changed && self.page.is_some() {
            let query = self.query.read(cx).focus_handle(cx);
            if !query.is_focused(window) {
                window.focus(&query, cx);
            }
        }
        if changed {
            cx.notify();
        }
    }

    /// The page's filters: the typed query, the trigger chips and the
    /// category, together.
    fn filters(&self, cx: &App) -> Filters {
        Filters {
            query: self.query.read(cx).value().to_string(),
            triggers: self.triggers.clone(),
            category: self.category,
        }
    }

    /// The check the selection points at, if it points at one.
    fn selected_check(&self) -> Option<&CheckKey> {
        match &self.selection {
            Selection::Check(key) => Some(key),
            _ => None,
        }
    }

    /// Shows one mode.
    fn set_mode(&mut self, mode: Mode, cx: &mut Context<Self>) {
        if self.mode != mode {
            self.mode = mode;
            cx.notify();
        }
    }

    /// Adds or removes one trigger from the filter.
    fn toggle_trigger(&mut self, trigger: Trigger, cx: &mut Context<Self>) {
        if !self.triggers.remove(&trigger) {
            self.triggers.insert(trigger);
        }
        cx.notify();
    }

    /// Goes back to keeping every trigger.
    fn clear_triggers(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.triggers.clear();
        self.recover_focus(&["trigger-clear"], window, cx);
        cx.notify();
    }

    /// Keeps one category, or drops the category filter when it is already
    /// the one kept.
    fn choose_category(&mut self, category: Category, cx: &mut Context<Self>) {
        if self.category == Some(category) {
            self.category = None;
            if self.selection == Selection::Category(category) {
                self.selection = Selection::None;
            }
        } else {
            self.category = Some(category);
            self.selection = Selection::Category(category);
        }
        cx.notify();
    }

    /// Drops the category filter, keeping the rest.
    fn clear_category(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.category = None;
        if matches!(self.selection, Selection::Category(_)) {
            self.selection = Selection::None;
        }
        self.recover_focus(&["category-clear"], window, cx);
        cx.notify();
    }

    /// Drops every filter: the text query, the triggers and the category.
    pub fn clear_filters(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.triggers.clear();
        self.category = None;
        if matches!(self.selection, Selection::Category(_)) {
            self.selection = Selection::None;
        }
        self.recover_focus(
            &["filter-clear", "no-match-clear", "search-clear"],
            window,
            cx,
        );
        cx.notify();
    }

    /// Whether the search or the chips narrow the page at all.
    pub fn has_filters(&self, cx: &App) -> bool {
        self.filters(cx).is_active()
    }

    /// Whether the detail panel is open.
    pub fn has_selection(&self) -> bool {
        !matches!(self.selection, Selection::None)
    }

    /// Whether a board's list of scanned files is open on the page on show.
    /// A board another page opened no longer counts, so the page never
    /// swallows Escape for a disclosure that is not drawn.
    pub fn has_disclosures(&self) -> bool {
        self.page
            .as_ref()
            .and_then(|page| page.selected_repo.as_ref())
            .is_some_and(|repo| self.files_open.contains(repo))
    }

    /// Whether the search field has the focus and text the query can drop.
    pub fn search_focused(&self, window: &Window, cx: &App) -> bool {
        let query = self.query.read(cx);
        !query.value().is_empty() && query.focus_handle(cx).is_focused(window)
    }

    /// Whether the search field has the keyboard focus, whether or not it
    /// has text.
    pub fn query_focused(&self, window: &Window, cx: &App) -> bool {
        self.query.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Puts the caret in the page's search field.
    pub fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.query.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Closes every board's list of scanned files.
    pub fn close_disclosures(&mut self, cx: &mut Context<Self>) {
        if !self.files_open.is_empty() {
            self.files_open.clear();
            cx.notify();
        }
    }

    /// Empties the search field, keeping the other filters.
    pub fn clear_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query
            .update(cx, |state, cx| state.set_value("", window, cx));
        self.recover_focus(&["search-clear"], window, cx);
        cx.notify();
    }

    /// Selects `selection`, or clears the selection when it is already
    /// selected.
    fn select(&mut self, selection: Selection, cx: &mut Context<Self>) {
        self.selection = if self.selection == selection {
            Selection::None
        } else {
            selection
        };
        cx.notify();
    }

    /// Closes the detail panel.
    pub fn clear_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.selection = Selection::None;
        self.recover_focus(&["detail-close"], window, cx);
        cx.notify();
    }

    /// Moves the focus to the page's search when one of the shared buttons
    /// in `removed` had it and the change took that button away. Without
    /// this the focus would stay on a handle nothing draws, and the window's
    /// shortcuts would stop reaching the page.
    fn recover_focus(&mut self, removed: &[&str], window: &mut Window, cx: &mut Context<Self>) {
        let Some(focused) = window.focused(cx) else {
            return;
        };
        let gone = removed.iter().any(|id| {
            ds::button_focus_handle((*id).to_string(), cx).is_some_and(|handle| handle == focused)
        });
        if gone {
            self.focus_search(window, cx);
        }
    }

    /// Opens or closes a board's list of scanned files.
    fn toggle_files(&mut self, repo: PathBuf, cx: &mut Context<Self>) {
        if !self.files_open.remove(&repo) {
            self.files_open.insert(repo);
        }
        cx.notify();
    }

    /// An activation that changes this view through its entity.
    fn activate(
        &self,
        cx: &Context<Self>,
        change: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Activate {
        let this = cx.entity().downgrade();
        Rc::new(move |window, cx| {
            let _ = this.update(cx, |view, cx| {
                change(view, window, cx);
                cx.notify();
            });
        })
    }

    /// Opens `repo` of `page` with [`Action::SelectRepository`].
    fn open_repository(&self, page: &ProjectPage, repo: &Path) -> Activate {
        let (dispatch, id, repo) = (self.dispatch.clone(), page.id.clone(), repo.to_path_buf());
        Rc::new(move |window, cx| {
            dispatch(
                Action::SelectRepository {
                    project: id.clone(),
                    repo: repo.clone(),
                },
                window,
                cx,
            )
        })
    }

    /// Opens `repo` with [`Action::SelectRepository`] and keeps `category`,
    /// so the page it lands on is focused on that column.
    fn open_cell(
        &self,
        page: &ProjectPage,
        repo: &Path,
        category: Category,
        cx: &Context<Self>,
    ) -> Activate {
        let (dispatch, id, path) = (self.dispatch.clone(), page.id.clone(), repo.to_path_buf());
        self.activate(cx, move |view, window, cx| {
            view.category = Some(category);
            view.selection = Selection::Category(category);
            dispatch(
                Action::SelectRepository {
                    project: id.clone(),
                    repo: path.clone(),
                },
                window,
                cx,
            );
        })
    }

    /// Selects `category`, or drops it when it is already kept.
    fn category_click(&self, category: Category, cx: &Context<Self>) -> Activate {
        self.activate(cx, move |view, _, cx| view.choose_category(category, cx))
    }

    /// Selects one of the shown repository's checks.
    fn check_click(&self, key: CheckKey, cx: &Context<Self>) -> Activate {
        self.activate(cx, move |view, _, cx| {
            view.select(Selection::Check(key.clone()), cx);
        })
    }

    /// Selects one of the shown repository's source files.
    fn source_click(&self, repo: &Path, file: &Path, cx: &Context<Self>) -> Activate {
        let (repo, file) = (repo.to_path_buf(), file.to_path_buf());
        self.activate(cx, move |view, _, cx| {
            view.select(
                Selection::Source {
                    repo: repo.clone(),
                    file: file.clone(),
                },
                cx,
            );
        })
    }

    /// Selects one of the shown repository's triggers.
    fn trigger_click(&self, trigger: Trigger, cx: &Context<Self>) -> Activate {
        self.activate(cx, move |view, _, cx| {
            view.select(Selection::Trigger(trigger), cx);
        })
    }

    /// Selects one row of the matrix, without opening its repository.
    fn row_click(&self, repo: &Path, cx: &Context<Self>) -> Activate {
        let repo = repo.to_path_buf();
        self.activate(cx, move |view, _, cx| {
            view.select(Selection::Repository(repo.clone()), cx);
        })
    }

    /// Whether the filters still keep what the selection points at. A check
    /// the text, category or trigger filters drop, a source whose checks are
    /// all dropped, a trigger no kept check carries, a repository the text
    /// drops and a category no kept check uses are hidden by the filters.
    fn selection_kept(&self, page: &ProjectPage, table: &Matrix, filters: &Filters) -> bool {
        match &self.selection {
            Selection::None => true,
            Selection::Check(key) => page
                .boards
                .iter()
                .find(|folder| folder.folder == key.repo)
                .and_then(|folder| folder.board.as_ref())
                .is_some_and(|board| {
                    visible_checks(&key.repo, board, filters)
                        .iter()
                        .any(|check| check.command == key.command)
                }),
            Selection::Source { repo, file } => page
                .boards
                .iter()
                .find(|folder| &folder.folder == repo)
                .and_then(|folder| folder.board.as_ref())
                .is_some_and(|board| {
                    visible_checks(repo, board, filters)
                        .iter()
                        .any(|check| check.sources.iter().any(|source| &source.file == file))
                }),
            // A trigger node belongs to the one repository's graph, so the
            // detail and this check both read that repository's board.
            Selection::Trigger(trigger) => trigger_board(page).is_some_and(|(repo, board)| {
                visible_checks(repo, board, filters)
                    .iter()
                    .any(|check| check.triggers.contains(trigger))
            }),
            Selection::Repository(repo) => table.rows.iter().any(|row| &row.repo == repo),
            Selection::Category(category) => {
                // A category with no kept checks is a legitimate selection:
                // its detail says it holds nothing, rather than claiming the
                // filters hid it.
                filters.category.is_none_or(|kept| kept == *category)
            }
        }
    }

    /// The detail panel's content for the current selection. A repository's
    /// detail comes from the unfiltered rows, so a filter that hides the row
    /// still describes the selection it hid.
    fn detail(
        &self,
        page: &ProjectPage,
        table: &Matrix,
        all: &Matrix,
        filters: &Filters,
    ) -> Option<Detail> {
        match &self.selection {
            Selection::None => None,
            Selection::Check(key) => {
                let board = page
                    .boards
                    .iter()
                    .find(|folder| folder.folder == key.repo)?
                    .board
                    .as_ref()?;
                let check = board
                    .columns
                    .iter()
                    .flat_map(|(_, checks)| checks)
                    .find(|check| check.command == key.command)?;
                Some(check_detail(check))
            }
            Selection::Source { repo, file } => {
                let board = page
                    .boards
                    .iter()
                    .find(|folder| &folder.folder == repo)?
                    .board
                    .as_ref()?;
                Some(source_detail(file, &visible_checks(repo, board, filters)))
            }
            Selection::Trigger(trigger) => {
                let (repo, board) = trigger_board(page)?;
                Some(trigger_detail(
                    *trigger,
                    &visible_checks(repo, board, filters),
                ))
            }
            Selection::Repository(repo) => {
                let row = all.rows.iter().find(|row| &row.repo == repo)?;
                Some(repository_detail(row))
            }
            Selection::Category(category) => Some(category_detail(
                *category,
                table.category_matched(*category),
                category_total(&page.boards, *category),
                table.category_repositories(*category),
            )),
        }
    }

    /// The whole page, scrolling down when it is taller than the main area.
    fn page_element(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let p = *cx.palette();
        let Some(page) = &self.page else {
            return div().id("project-page");
        };
        let filters = self.filters(cx);
        let table = matrix(&page.boards, &filters);
        let all = matrix(&page.boards, &Filters::default());
        let counts = Counts {
            matched: matched_checks(&page.boards, &filters),
            total: total_checks(&page.boards),
        };
        let label = if page.selected_repo.is_some() {
            LABEL_ONE
        } else {
            LABEL
        };
        let mut body = div()
            .max_w(px(PAGE_WIDTH))
            .px(px(26.))
            .py(px(22.))
            .flex()
            .flex_col()
            .child(self.title_row(page, &p))
            .child(
                text(counts_line(page.folder_count, page.repo_count))
                    .mt(px(6.))
                    .t_small()
                    .text_color(p.ink_muted),
            )
            .when(page.confirm_remove, |col| {
                col.child(confirm_remove(page, self.dispatch.clone(), &p))
            })
            .child(self.filter_bar(&filters, counts, &p, window, cx))
            .child(
                text(label)
                    .mt(px(24.))
                    .mb(px(8.))
                    .t_caption()
                    .text_color(p.ink_faint),
            )
            .child(self.trigger_filter(page, &p, cx))
            .when(self.category.is_some(), |col| {
                col.child(self.category_banner(&p, cx))
            })
            .child(div().h(px(6.)));
        if let Some(detail) = self.detail(page, &table, &all, &filters) {
            let hidden = !self.selection_kept(page, &table, &filters);
            body = body.child(self.detail_panel(detail, hidden, &p, cx));
        }
        body = body.child(self.content(page, &table, &filters, counts, &p, cx));
        div()
            .id("project-page")
            .debug_selector(|| "project-page".into())
            .size_full()
            .overflow_y_scroll()
            .child(body)
    }

    /// The project's name, then the way back to every repository and the
    /// way to remove the project.
    fn title_row(&self, page: &ProjectPage, p: &Palette) -> Div {
        div()
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                text(page.name.clone())
                    .flex_1()
                    .t_page_title()
                    .text_color(p.ink),
            )
            .when(page.selected_repo.is_some(), |row| {
                row.child(all_repositories_button(page, self.dispatch.clone()))
            })
            .when(!page.confirm_remove, |row| {
                row.child(remove_button(page, self.dispatch.clone()))
            })
    }

    /// The page-wide search, the graph or table toggle, and the "N of M
    /// checks" line with the way back to every check.
    fn filter_bar(
        &self,
        filters: &Filters,
        counts: Counts,
        p: &Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = div()
            .debug_selector(|| "project-filters".into())
            .mt(px(16.))
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(8.))
            .child(self.search_field(p, window, cx))
            .child(
                div()
                    .debug_selector(|| "project-modes".into())
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .children(MODES.map(|mode| self.mode_chip(mode, p, cx))),
            )
            .child(div().flex_1());
        if filters.is_active() {
            row = row.child(
                div()
                    .debug_selector(|| "project-filter-count".into())
                    .child(
                        text(filtered_line(counts.matched, counts.total))
                            .t_small()
                            .text_color(p.ink_muted),
                    ),
            );
            row = row.child(
                div().debug_selector(|| "filter-clear".into()).child(
                    Button::new("filter-clear")
                        .ghost()
                        .small()
                        .label("Clear filters")
                        .on_click(cx.listener(|view, _: &ClickEvent, window, cx| {
                            view.clear_filters(window, cx)
                        })),
                ),
            );
        }
        row
    }

    /// The page's text search: the query field and its clear button.
    fn search_field(&self, p: &Palette, window: &mut Window, cx: &Context<Self>) -> Div {
        let focused = self.query.read(cx).focus_handle(cx).is_focused(window);
        let typed = !self.query.read(cx).value().is_empty();
        let mut frame = input_frame(
            FieldState {
                focused,
                error: false,
            },
            p,
        )
        .child(
            div()
                .flex_1()
                .child(Input::new(&self.query).appearance(false).t_body()),
        );
        if typed {
            let clear =
                cx.listener(|view, _: &ClickEvent, window, cx| view.clear_query(window, cx));
            frame = frame.child(
                div().debug_selector(|| "search-clear".into()).child(
                    Button::new("search-clear")
                        .ghost()
                        .small()
                        .label("Clear")
                        .on_click(clear),
                ),
            );
        }
        div()
            .debug_selector(|| "project-search".into())
            .w(px(280.))
            .child(frame)
    }

    /// One of the two mode chips: whether the page shows graphs or tables.
    fn mode_chip(&self, mode: Mode, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let key = format!("mode-{}", mode_id(mode));
        let selector = key.clone();
        let id = SharedString::from(selector.clone());
        let selected = self.mode == mode;
        let (bg, border, ink) = if selected {
            (p.surface_raised, p.ink_faint, p.ink)
        } else {
            (transparent_black(), p.line, p.ink_muted)
        };
        let (hover_border, hover_ink) = (p.line_strong, p.ink);
        let focus = p.focus;
        let choose = self.activate(cx, move |view, _, cx| view.set_mode(mode, cx));
        let chip = div()
            .id(id)
            .debug_selector(move || selector)
            .flex()
            .items_center()
            .h(px(24.))
            .px(px(8.))
            .border_1()
            .border_color(border)
            .rounded(px(RADIUS_SM))
            .bg(bg)
            .text_color(ink)
            .hover(move |s| s.border_color(hover_border).text_color(hover_ink))
            .child(div().t_small().child(text(mode_label(mode))));
        interactive(
            chip,
            self.focus.get(&key),
            format!("{} view", mode_label(mode)),
            choose,
            move |s| s.border_color(focus),
        )
    }

    /// The page-wide trigger filter: a chip per trigger with how many checks
    /// carry it, and the way back to every trigger.
    fn trigger_filter(&self, page: &ProjectPage, p: &Palette, cx: &Context<Self>) -> Div {
        let mut row = div()
            .debug_selector(|| "project-triggers".into())
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(6.))
            .child(
                text("TRIGGERS")
                    .mr(px(4.))
                    .t_caption()
                    .text_color(p.ink_faint),
            );
        for (trigger, count) in trigger_counts(&page.boards, &self.filters(cx)) {
            row = row.child(self.chip(trigger, count, p, cx));
        }
        if !self.triggers.is_empty() {
            let clear =
                cx.listener(|view, _: &ClickEvent, window, cx| view.clear_triggers(window, cx));
            row = row.child(
                div().debug_selector(|| "trigger-clear".into()).child(
                    Button::new("trigger-clear")
                        .ghost()
                        .small()
                        .label("Clear")
                        .on_click(clear),
                ),
            );
        }
        row
    }

    /// One trigger's chip: its name, how many checks carry it, and whether
    /// the filter keeps it.
    fn chip(&self, trigger: Trigger, count: u32, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let key = format!("trigger-chip-{}", trigger_id(trigger));
        let selector = key.clone();
        let id = SharedString::from(selector.clone());
        let selected = self.triggers.contains(&trigger);
        let (bg, border, ink) = if selected {
            (p.surface_raised, p.ink_faint, p.ink)
        } else {
            (transparent_black(), p.line, p.ink_muted)
        };
        let (hover_border, hover_ink) = (p.line_strong, p.ink);
        let focus = p.focus;
        let toggle = self.activate(cx, move |view, _, cx| view.toggle_trigger(trigger, cx));
        let chip = div()
            .id(id)
            .debug_selector(move || selector)
            .flex()
            .items_center()
            .gap(px(4.))
            .h(px(24.))
            .px(px(8.))
            .border_1()
            .border_color(border)
            .rounded(px(RADIUS_SM))
            .bg(bg)
            .text_color(ink)
            .hover(move |s| s.border_color(hover_border).text_color(hover_ink))
            .child(div().t_small().child(text(trigger_label(trigger))))
            .child(
                div()
                    .t_caption()
                    .text_color(p.ink_faint)
                    .child(count.to_string()),
            );
        interactive(
            chip,
            self.focus.get(&key),
            format!("{} trigger", trigger_label(trigger)),
            toggle,
            move |s| s.border_color(focus),
        )
    }

    /// "Category: TESTS" and the way back to every category.
    fn category_banner(&self, p: &Palette, cx: &Context<Self>) -> Div {
        let Some(category) = self.category else {
            return div();
        };
        let clear = cx.listener(|view, _: &ClickEvent, window, cx| view.clear_category(window, cx));
        div()
            .debug_selector(|| "category-filter".into())
            .mt(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .child(
                text(format!("Category: {}", category_title(category)))
                    .t_small()
                    .text_color(p.ink_muted),
            )
            .child(
                div().debug_selector(|| "category-clear".into()).child(
                    Button::new("category-clear")
                        .ghost()
                        .small()
                        .label("Clear")
                        .on_click(clear),
                ),
            )
    }

    /// Everything under the filter row: the two graphs or the two tables,
    /// with the notes that keep unscanned, empty and filtered-apart states
    /// distinct.
    fn content(
        &self,
        page: &ProjectPage,
        table: &Matrix,
        filters: &Filters,
        counts: Counts,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut col = div().flex().flex_col();
        if page.boards.is_empty() {
            return col.child(note(NO_REPOSITORIES, "project-no-repositories", p));
        }
        let selected = page.selected_repo.is_some();
        let first = page.boards.first();
        if selected
            && let Some(folder) = first
            && folder.board.is_none()
        {
            return col.child(missing(&base_name(&folder.folder), "not scanned yet", p));
        }
        if filters.is_active() && counts.matched == 0 && table.rows.is_empty() {
            return col.child(no_match(p, cx));
        }
        if selected
            && let Some(board) = first.and_then(|folder| folder.board.as_ref())
            && board.columns.is_empty()
        {
            return col.child(scanned_empty(p));
        }
        col = match (selected, self.mode) {
            (false, Mode::Graph) => col.child(self.overview(page, table, p, cx)),
            (false, Mode::Table) => col.child(self.matrix_table(page, table, p, cx)),
            (true, Mode::Graph) => col.child(self.repository_graph(page, filters, p, cx)),
            (true, Mode::Table) => col.child(self.repository_table(page, filters, p, cx)),
        };
        if !selected && counts.total == 0 && any_scanned(&page.boards) {
            col = col.child(scanned_empty(p));
        }
        col
    }

    // --- Every repository ---------------------------------------------------

    /// The repositories and categories graph, then the compact repository
    /// list it belongs with.
    fn overview(
        &self,
        page: &ProjectPage,
        table: &Matrix,
        p: &Palette,
        cx: &mut Context<Self>,
    ) -> Div {
        let graph = overview_graph(table);
        let mut col = div().flex().flex_col().gap(px(14.));
        if graph.nodes.is_empty() {
            return col;
        }
        col = col.child(self.overview_frame(page, &graph, p, cx));
        col = col.child(self.repository_list(page, table, p));
        col
    }

    /// The graph itself: one node per repository and category, one edge and
    /// one count label per category a repository has checks in.
    fn overview_frame(
        &self,
        page: &ProjectPage,
        graph: &OverviewGraph,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut lines = Vec::new();
        let mut labels = Vec::new();
        for (index, edge) in graph.edges.iter().enumerate() {
            let line = EdgeLine {
                from: edge.from,
                to: edge.to,
                highlighted: self.category == Some(edge.category),
                dimmed: false,
            };
            labels.push((index, edge_middle(&line), edge.count.to_string()));
            lines.push(line);
        }
        let mut frame = div()
            .debug_selector(|| "graph-overview".into())
            .relative()
            .w(px(graph.width))
            .h(px(graph.height))
            .child(edge_layer(graph.width, graph.height, lines, p));
        for (index, at, label) in labels {
            frame = frame.child(edge_label(index, at, label, p));
        }
        for node in &graph.nodes {
            let selector = overview_selector(&node.id);
            let (selected, activate): (bool, Activate) = match &node.id {
                OverviewNodeId::Repository(repo) => (
                    self.selection == Selection::Repository(repo.clone()),
                    self.open_repository(page, repo),
                ),
                OverviewNodeId::Category(category) => (
                    self.category == Some(*category),
                    self.category_click(*category, cx),
                ),
            };
            frame = frame.child(graph_node(
                NodeView {
                    selector: selector.clone(),
                    area: node.area,
                    label: node.label.clone(),
                    caption: node.caption.clone(),
                    tooltip: node.label.clone(),
                    selected,
                    dimmed: false,
                },
                self.focus.get(&selector),
                p,
                activate,
            ));
        }
        div()
            .id("project-overview-scroll")
            .overflow_x_scroll()
            .pb(px(4.))
            .child(frame)
    }

    /// The compact list of the repositories the graph shows.
    fn repository_list(&self, page: &ProjectPage, table: &Matrix, p: &Palette) -> Div {
        let hover = p.surface_raised;
        let mut list = div()
            .debug_selector(|| "project-repositories".into())
            .flex()
            .flex_col()
            .gap(px(2.));
        for row in &table.rows {
            let key = format!("repo-row:{}", row.repo.display());
            let selector = key.clone();
            let open = self.open_repository(page, &row.repo);
            let el = div()
                .id(SharedString::from(selector.clone()))
                .debug_selector(move || selector)
                .flex()
                .items_center()
                .gap(px(10.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(RADIUS_SM))
                .hover(move |s| s.bg(hover))
                .child(text(row.name.clone()).t_body_strong().text_color(p.ink))
                .child(
                    text(repository_caption(row))
                        .t_small()
                        .text_color(p.ink_faint),
                )
                .child(div().flex_1());
            let label = row.name.clone();
            list = list.child(interactive(
                el,
                self.focus.get(&key),
                format!("{label} repository"),
                open,
                move |s| s.bg(hover),
            ));
        }
        list
    }

    /// The matrix: a row per repository, a column per category.
    fn matrix_table(
        &self,
        page: &ProjectPage,
        rows: &Matrix,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let mut table = div()
            .debug_selector(|| "project-matrix".into())
            .w(px(MATRIX_WIDTH))
            .flex_none()
            .flex()
            .flex_col();
        let mut header = div()
            .w_full()
            .flex()
            .flex_none()
            .items_end()
            .gap(px(MATRIX_GAP))
            .pb(px(4.))
            .border_b_1()
            .border_color(p.line)
            .child(
                div()
                    .w(px(ROW_NAME_WIDTH))
                    .flex_none()
                    .child(text("REPOSITORY").t_caption().text_color(p.ink_faint)),
            );
        for category in CATEGORIES {
            header = header.child(self.matrix_column_header(category, p, cx));
        }
        header = header.child(
            div()
                .w(px(ROW_COUNT_WIDTH))
                .flex_none()
                .child(text("CHECKS").t_caption().text_color(p.ink_faint)),
        );
        table = table.child(header);
        for row in &rows.rows {
            table = table.child(self.matrix_row(page, row, p, cx));
        }
        // The columns keep their width, so the matrix scrolls sideways
        // rather than squeezing seven categories into the page.
        div()
            .id("project-matrix-scroll")
            .debug_selector(|| "project-matrix-scroll".into())
            .overflow_x_scroll()
            .pb(px(4.))
            .child(table)
    }

    /// One category's heading, which keeps only that category.
    fn matrix_column_header(
        &self,
        category: Category,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let key = format!("matrix-column:{}", category_id(category));
        let selector = key.clone();
        let id = SharedString::from(selector.clone());
        let selected = self.category == Some(category);
        let (ink, bg) = if selected {
            (p.ink, p.surface_raised)
        } else {
            (p.ink_faint, transparent_black())
        };
        let hover = (p.line_strong, p.ink);
        let choose = self.category_click(category, cx);
        let el = div()
            .id(id)
            .debug_selector(move || selector)
            .w(px(CELL_WIDTH))
            .flex_none()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(RADIUS_XS))
            .bg(bg)
            .text_color(ink)
            .t_caption()
            .hover(move |s| s.bg(hover.0).text_color(hover.1))
            .child(text(category_title(category)));
        interactive(
            el,
            self.focus.get(&key),
            format!("{} column", category_title(category)),
            choose,
            move |s| s.bg(hover.0).text_color(hover.1),
        )
    }

    /// One repository's row: its name, one cell per category, then its
    /// counts.
    fn matrix_row(
        &self,
        page: &ProjectPage,
        row: &MatrixRow,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let selector = format!("matrix-row:{}", row.repo.display());
        let name_key = format!("matrix-name:{}", row.repo.display());
        let name_selector = name_key.clone();
        let hover = p.surface_raised;
        let name_click = self.row_click(&row.repo, cx);
        let name = div()
            .id(SharedString::from(name_selector.clone()))
            .debug_selector(move || name_selector)
            .w(px(ROW_NAME_WIDTH))
            .flex_none()
            .flex()
            .flex_col()
            .px(px(6.))
            .py(px(2.))
            .rounded(px(RADIUS_XS))
            .hover(move |s| s.bg(hover))
            .child(
                div()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .t_body_strong()
                    .text_color(p.ink)
                    .child(text(row.name.clone())),
            )
            .child(
                div()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .t_caption()
                    .text_color(p.ink_faint)
                    .child(text(if row.scanned {
                        row.repo.display().to_string()
                    } else {
                        "not scanned yet".to_string()
                    })),
            );
        let mut line = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .w_full()
            .flex_none()
            .flex()
            .items_center()
            .gap(px(MATRIX_GAP))
            .py(px(4.))
            .border_b_1()
            .border_color(p.line)
            .child(interactive(
                name,
                self.focus.get(&name_key),
                format!("{} repository", row.name),
                name_click,
                move |s| s.bg(hover),
            ));
        for category in CATEGORIES {
            line = line.child(self.matrix_cell(page, row, category, p, cx));
        }
        line.child(
            div()
                .w(px(ROW_COUNT_WIDTH))
                .flex_none()
                .px(px(6.))
                .flex()
                .flex_col()
                .child(
                    text(if !row.scanned {
                        "not scanned yet".to_string()
                    } else if row.total == 0 {
                        "no checks discovered".to_string()
                    } else {
                        filtered_line(row.matched, row.total)
                    })
                    .t_caption()
                    .text_color(p.ink_muted),
                )
                .child(
                    text(if row.ci > 0 {
                        format!("{} in CI", row.ci)
                    } else {
                        String::new()
                    })
                    .t_caption()
                    .text_color(p.ink_faint),
                ),
        )
    }

    /// One cell: a count that opens its repository focused on the category,
    /// or the mark saying the category is empty or unscanned.
    fn matrix_cell(
        &self,
        page: &ProjectPage,
        row: &MatrixRow,
        category: Category,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let cell = row.cell(category);
        let selector = matrix_cell_selector(&row.repo, category);
        let selected = self.category == Some(category);
        let bg = if selected {
            p.surface_raised
        } else {
            transparent_black()
        };
        let base = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .w(px(CELL_WIDTH))
            .flex_none()
            .px(px(6.))
            .py(px(6.))
            .rounded(px(RADIUS_XS))
            .bg(bg)
            .t_small();
        match cell {
            MatrixCell::Present(_) => {
                let hover = p.surface_raised;
                let open = self.open_cell(page, &row.repo, category, cx);
                let key = matrix_cell_selector(&row.repo, category);
                let el = base
                    .text_color(p.ink)
                    .hover(move |s| s.bg(hover))
                    .child(text(cell_text(cell)));
                interactive(
                    el,
                    self.focus.get(&key),
                    format!(
                        "{} · {}: {}",
                        row.name,
                        category_title(category),
                        cell_text(cell)
                    ),
                    open,
                    move |s| s.bg(hover),
                )
            }
            MatrixCell::NotScanned | MatrixCell::Absent => {
                base.text_color(p.ink_faint).child(text(cell_text(cell)))
            }
        }
    }

    // --- One repository ----------------------------------------------------

    /// One repository's three lanes: sources, checks and triggers.
    fn repository_graph(
        &self,
        page: &ProjectPage,
        filters: &Filters,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let mut col = div().flex().flex_col();
        let Some(folder) = page.boards.first() else {
            return col;
        };
        let Some(board) = &folder.board else {
            return col.child(missing(&base_name(&folder.folder), "not scanned yet", p));
        };
        col = col.child(self.board_header(folder, board, p, cx));
        let graph = check_graph(&folder.folder, board, filters);
        if !graph.nodes.is_empty() {
            col = col.child(self.repository_frame(&graph, p, cx));
        }
        col.child(self.compact_checks(folder, board, filters, p, cx))
    }

    /// The graph itself: a node per source file, check and trigger, and the
    /// edges between them. The selected check's own nodes and edges stay
    /// lit; the rest dim.
    fn repository_frame(
        &self,
        graph: &RepoGraph,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.selected_check();
        let touched = |id: &RepoNodeId| selected.is_some_and(|check| graph.touches(id, check));
        let mut lines = Vec::new();
        for edge in &graph.edges {
            let lit = touched(&edge.from) && touched(&edge.to);
            let dimmed = selected.is_some() && !lit;
            lines.push(EdgeLine {
                from: edge.from_point,
                to: edge.to_point,
                highlighted: lit,
                dimmed,
            });
        }
        let mut frame = div()
            .debug_selector(|| "graph-repository".into())
            .relative()
            .w(px(graph.width))
            .h(px(graph.height))
            .child(edge_layer(graph.width, graph.height, lines, p));
        for node in &graph.nodes {
            let selector = repo_node_selector(graph, &node.id);
            let (selected_node, activate): (bool, Activate) = match &node.id {
                RepoNodeId::Source(file) => (
                    self.selection
                        == (Selection::Source {
                            repo: graph.repo.clone(),
                            file: file.clone(),
                        }),
                    self.source_click(&graph.repo, file, cx),
                ),
                RepoNodeId::Check(key) => {
                    (selected == Some(key), self.check_click(key.clone(), cx))
                }
                RepoNodeId::Trigger(trigger) => (
                    self.selection == Selection::Trigger(*trigger),
                    self.trigger_click(*trigger, cx),
                ),
            };
            frame = frame.child(graph_node(
                NodeView {
                    selector: selector.clone(),
                    area: node.area,
                    label: node.label.clone(),
                    caption: node.caption.clone(),
                    tooltip: node.tooltip.clone(),
                    selected: selected_node,
                    dimmed: selected.is_some() && !touched(&node.id),
                },
                self.focus.get(&selector),
                p,
                activate,
            ));
        }
        // The graph's geometry is fixed, so a repository with a hundred
        // checks would otherwise push the compact list thousands of pixels
        // down. The frame keeps its size and the window scrolls inside it.
        div()
            .id("project-repository-graph-scroll")
            .debug_selector(|| "project-repository-graph-scroll".into())
            .overflow_x_scroll()
            .overflow_y_scroll()
            .max_h(px(GRAPH_MAX_HEIGHT))
            .pb(px(4.))
            .child(frame)
    }

    /// The compact list of the checks the graph shows, which selects what a
    /// check node selects.
    fn compact_checks(
        &self,
        folder: &FolderBoard,
        board: &CheckBoard,
        filters: &Filters,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let mut list = div()
            .debug_selector(|| "project-checks".into())
            .mt(px(14.))
            .flex()
            .flex_wrap()
            .gap(px(8.));
        for check in visible_checks(&folder.folder, board, filters) {
            list = list.child(
                div()
                    .w(px(COMPACT_CARD_WIDTH))
                    .flex_shrink_0()
                    .child(self.card(&folder.folder, check, p, cx)),
            );
        }
        list
    }

    /// One repository's category columns, scrolling sideways when they
    /// overflow.
    fn repository_table(
        &self,
        page: &ProjectPage,
        filters: &Filters,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let mut col = div().flex().flex_col();
        let Some(folder) = page.boards.first() else {
            return col;
        };
        let Some(board) = &folder.board else {
            return col.child(missing(&base_name(&folder.folder), "not scanned yet", p));
        };
        col = col.child(self.board_header(folder, board, p, cx));
        let columns = visible_columns(&folder.folder, board, filters);
        let selector = format!("board-columns:{}", folder.folder.display());
        let id = SharedString::from(selector.clone());
        let mut row = div()
            .id(id)
            .debug_selector(move || selector)
            .overflow_x_scroll()
            .pb(px(4.))
            .flex()
            .items_start()
            .gap(px(10.));
        for (category, checks) in &columns {
            row = row.child(self.column(&folder.folder, *category, checks, p, cx));
        }
        col.child(row)
    }

    // --- Shared pieces -----------------------------------------------------

    /// The line above a board: name, summary and the scanned-file
    /// disclosure; then, when open, every scanned path.
    fn board_header(
        &self,
        folder: &FolderBoard,
        board: &CheckBoard,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let selector = format!("board-files:{}", folder.folder.display());
        let id = SharedString::from(selector.clone());
        let open = self.files_open.contains(&folder.folder);
        let repo = folder.folder.clone();
        let toggle =
            cx.listener(move |view, _: &ClickEvent, _, cx| view.toggle_files(repo.clone(), cx));
        let row = div()
            .mb(px(10.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(
                text(base_name(&folder.folder))
                    .t_body_strong()
                    .text_color(p.ink),
            )
            .child(
                text(summary_line(&board.summary))
                    .t_small()
                    .text_color(p.ink_faint),
            )
            .child(div().flex_1())
            .child(
                div().debug_selector(move || selector).child(
                    Button::new(id)
                        .ghost()
                        .small()
                        .label(files_label(board.scanned.len()))
                        .on_click(toggle),
                ),
            );
        let mut header = div().flex().flex_col().child(row);
        if open {
            header = header.child(files_list(&folder.folder, board, p));
        }
        header
    }

    /// One column: its heading, count and the way to keep only it, then a
    /// card per check.
    fn column(
        &self,
        repo: &Path,
        category: Category,
        checks: &[&Check],
        p: &Palette,
        cx: &Context<Self>,
    ) -> Div {
        let title = category_title(category);
        let selector = format!("column:{}:{title}", repo.display());
        let heading_selector = format!("column-heading:{}:{title}", repo.display());
        let chosen = self.category == Some(category);
        let choose = self.category_click(category, cx);
        let hover = p.surface_raised;
        let heading_key = format!("column-heading:{}:{title}", repo.display());
        let heading = div()
            .id(SharedString::from(heading_selector.clone()))
            .debug_selector(move || heading_selector)
            .px(px(4.))
            .pt(px(2.))
            .flex()
            .justify_between()
            .t_caption()
            .text_color(p.ink_muted)
            .hover(move |s| s.bg(hover))
            .child(text(title))
            .child(
                div()
                    .text_color(p.ink_faint)
                    .child(checks.len().to_string()),
            );
        div()
            .debug_selector(move || selector)
            .flex_1()
            .flex_shrink_0()
            .min_w(px(COLUMN_MIN_WIDTH))
            .p(px(8.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .bg(p.surface)
            .border_1()
            .border_color(if chosen { p.line_strong } else { p.line })
            .rounded(px(RADIUS_LG))
            .child(interactive(
                heading,
                self.focus.get(&heading_key),
                format!("{title} column"),
                choose,
                move |s| s.bg(hover),
            ))
            .children(checks.iter().map(|check| self.card(repo, check, p, cx)))
    }

    /// One check: its name, command and trigger badges, where it was seen
    /// and what it does; clicking it selects it and opens the detail panel.
    fn card(&self, repo: &Path, check: &Check, p: &Palette, cx: &Context<Self>) -> Stateful<Div> {
        let key = check_key(repo, check);
        let selected = self.selection == Selection::Check(key.clone());
        let dimmed = self.selected_check().is_some_and(|chosen| chosen != &key);
        let selector = card_selector(&key);
        let id = SharedString::from(selector.clone());
        let click = self.check_click(key.clone(), cx);
        let (border, hover, focus) = (
            if selected { p.ink_muted } else { p.line },
            p.surface_raised,
            p.focus,
        );
        let summary = source_summary(check);
        let card = div()
            .id(id)
            .debug_selector(move || selector)
            .px(px(11.))
            .py(px(10.))
            .flex()
            .flex_col()
            .gap(px(5.))
            .bg(p.bg)
            .border_1()
            .border_color(border)
            .rounded(px(RADIUS_MD))
            .when(dimmed, |card_el| card_el.opacity(0.55))
            .hover(move |s| s.bg(hover))
            .child(text(check.name.clone()).t_body_strong().text_color(p.ink))
            .child(
                text(check.command.clone())
                    .t_code_sm()
                    .text_color(p.ink_muted),
            )
            .child(badges(&check.triggers, p))
            .when(!summary.is_empty(), |card_el| {
                card_el.child(text(summary).t_code_sm().text_color(p.ink_faint))
            })
            .when(!check.what.is_empty(), |card_el| {
                card_el.child(
                    text(check.what.clone())
                        .t_prose_sm()
                        .text_color(p.ink_muted),
                )
            });
        interactive(
            card,
            self.focus.get(&card_selector(&check_key(repo, check))),
            format!("{}: {}", check.name, check.command),
            click,
            move |s| s.border_color(focus),
        )
    }

    /// What the selection holds: a check's sources and note, a source's
    /// checks, a trigger's checks, or a repository's and category's counts.
    fn detail_panel(&self, detail: Detail, hidden: bool, p: &Palette, cx: &Context<Self>) -> Div {
        let close =
            cx.listener(|view, _: &ClickEvent, window, cx| view.clear_selection(window, cx));
        let mut panel = div()
            .debug_selector(|| "project-detail".into())
            .mt(px(18.))
            .p(px(14.))
            .bg(p.surface)
            .border_1()
            .border_color(p.line_strong)
            .rounded(px(RADIUS_LG))
            .flex()
            .flex_col()
            .gap(px(6.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(text(detail.kind).t_caption().text_color(p.ink_faint))
                    .child(text(detail.title.clone()).t_body_strong().text_color(p.ink))
                    .child(div().flex_1())
                    .child(
                        div().debug_selector(|| "detail-close".into()).child(
                            Button::new("detail-close")
                                .ghost()
                                .small()
                                .label("Close")
                                .on_click(close),
                        ),
                    ),
            );
        if hidden {
            panel = panel.child(
                div()
                    .debug_selector(|| "project-detail-hidden".into())
                    .child(text(HIDDEN_SELECTION).t_small().text_color(p.ink_faint)),
            );
        }
        if !detail.subtitle.is_empty() {
            panel = panel.child(
                text(detail.subtitle.clone())
                    .t_code_sm()
                    .text_color(p.ink_muted),
            );
        }
        for (label, value) in &detail.facts {
            if value.is_empty() {
                continue;
            }
            panel = panel.child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(8.))
                    .child(
                        div()
                            .w(px(78.))
                            .t_caption()
                            .text_color(p.ink_faint)
                            .child(text(*label)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .t_small()
                            .text_color(p.ink_muted)
                            .child(text(value.clone())),
                    ),
            );
        }
        for item in &detail.items {
            panel = panel.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(1.))
                    .child(text(item.text.clone()).t_code_sm().text_color(p.ink_muted))
                    .when(!item.note.is_empty(), |line| {
                        line.child(text(item.note.clone()).t_prose_sm().text_color(p.ink_faint))
                    }),
            );
        }
        panel
    }
}

impl Render for ProjectPageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.page_element(window, cx)
    }
}

/// A graph node's debug selector.
/// The board a trigger selection reads: the one repository the page shows,
/// the only page that draws trigger nodes.
fn trigger_board(page: &ProjectPage) -> Option<(&Path, &CheckBoard)> {
    let folder = page.boards.first()?;
    Some((folder.folder.as_path(), folder.board.as_ref()?))
}

fn overview_selector(id: &OverviewNodeId) -> String {
    match id {
        OverviewNodeId::Repository(repo) => repository_node_selector(repo),
        OverviewNodeId::Category(category) => category_node_selector(*category),
    }
}

/// A repository graph node's debug selector.
fn repo_node_selector(graph: &RepoGraph, id: &RepoNodeId) -> String {
    match id {
        RepoNodeId::Source(file) => source_node_selector(&graph.repo, file),
        RepoNodeId::Check(key) => check_node_selector(key),
        RepoNodeId::Trigger(trigger) => trigger_node_selector(&graph.repo, *trigger),
    }
}

/// Lets a click or, for a focused control, GPUI's synthesized click on the
/// activation key's KeyUp run `activate`; names `el` to assistive
/// technology and shows the focus ring `focused` describes when it has the
/// focus. Without a handle the element is still clickable, just not a tab
/// stop.
fn interactive(
    el: Stateful<Div>,
    handle: Option<&FocusHandle>,
    label: impl Into<SharedString>,
    activate: Activate,
    focused: impl FnOnce(StyleRefinement) -> StyleRefinement + 'static,
) -> Stateful<Div> {
    let el = el
        .role(Role::Button)
        .aria_label(label)
        .cursor_pointer()
        .on_click({
            let activate = activate.clone();
            move |_, window, cx| activate(window, cx)
        });
    match handle {
        Some(handle) => el.track_focus(handle).tab_index(0).focus(focused),
        None => el,
    }
}

/// One node of either graph, drawn at its fixed place.
fn graph_node(
    node: NodeView,
    handle: Option<&FocusHandle>,
    p: &Palette,
    activate: Activate,
) -> Stateful<Div> {
    let NodeView {
        selector,
        area,
        label,
        caption,
        tooltip,
        selected,
        dimmed,
    } = node;
    let (border, hover, focus) = (
        if selected { p.ink_muted } else { p.line },
        p.surface_raised,
        p.focus,
    );
    let full_label = label.clone();
    let el = div()
        .id(SharedString::from(selector.clone()))
        .debug_selector(move || selector)
        .absolute()
        .left(px(area.x))
        .top(px(area.y))
        .w(px(area.width))
        .h(px(area.height))
        .px(px(8.))
        .flex()
        .flex_col()
        .justify_center()
        .bg(p.surface)
        .border_1()
        .border_color(border)
        .rounded(px(RADIUS_SM))
        .when(dimmed, |node| node.opacity(0.45))
        .hover(move |s| s.bg(hover))
        .child(
            div()
                .w_full()
                .whitespace_nowrap()
                .text_ellipsis()
                .t_small()
                .text_color(p.ink)
                .child(text(label)),
        )
        .when(!caption.is_empty(), |node| {
            node.child(
                div()
                    .w_full()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .t_caption()
                    .text_color(p.ink_faint)
                    .child(text(caption.clone())),
            )
        });
    // A node cuts its label off when the box is too narrow, so the whole
    // label stays reachable on hover.
    let node = interactive(el, handle, full_label, activate, move |s| {
        s.border_color(focus)
    })
    .tooltip(move |window, cx| Tooltip::new(tooltip.clone()).build(window, cx));
    if caption.is_empty() {
        node
    } else {
        node.aria_description(caption)
    }
}

/// The ghost button that returns the page from one repository's checks to
/// every repository's.
fn all_repositories_button(page: &ProjectPage, dispatch: Dispatch) -> Div {
    let id = page.id.clone();
    div().debug_selector(|| "project-all-repos".into()).child(
        Button::new("project-all-repos")
            .ghost()
            .small()
            .label("All repositories")
            .on_click(move |_, window, cx| dispatch(Action::SelectProject(id.clone()), window, cx)),
    )
}

/// The ghost button that asks to remove the project.
fn remove_button(page: &ProjectPage, dispatch: Dispatch) -> Div {
    let id = page.id.clone();
    div().debug_selector(|| "project-remove".into()).child(
        Button::new("project-remove")
            .ghost()
            .small()
            .label("Remove project")
            .on_click(move |_, window, cx| {
                dispatch(Action::AskRemoveProject(id.clone()), window, cx)
            }),
    )
}

/// The confirm strip under the counts: what removing does, then Remove
/// and Cancel.
fn confirm_remove(page: &ProjectPage, dispatch: Dispatch, p: &Palette) -> Div {
    let id = page.id.clone();
    let cancel = dispatch.clone();
    div()
        .debug_selector(|| "project-remove-confirm".into())
        .mt(px(14.))
        .px(px(14.))
        .py(px(10.))
        .border_1()
        .border_color(p.line_strong)
        .rounded(px(RADIUS_LG))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            text(confirm_line(&page.name))
                .flex_1()
                .t_small()
                .text_color(p.ink),
        )
        .child(
            div().debug_selector(|| "project-remove-yes".into()).child(
                Button::new("project-remove-yes")
                    .primary()
                    .small()
                    .label("Remove")
                    .on_click(move |_, window, cx| {
                        dispatch(Action::RemoveProject(id.clone()), window, cx)
                    }),
            ),
        )
        .child(
            div().debug_selector(|| "project-remove-no".into()).child(
                Button::new("project-remove-no")
                    .ghost()
                    .small()
                    .label("Cancel")
                    .on_click(move |_, window, cx| cancel(Action::CancelRemoveProject, window, cx)),
            ),
        )
}

/// The dashed box for a folder without a board: "<name> · <reason>".
fn missing(name: &str, reason: &str, p: &Palette) -> Div {
    let selector = format!("text:{name} · {reason}");
    div()
        .debug_selector(|| selector)
        .px(px(14.))
        .py(px(12.))
        .border_1()
        .border_dashed()
        .border_color(p.line_strong)
        .rounded(px(RADIUS_LG))
        .flex()
        .t_prose_sm()
        .text_color(p.ink_faint)
        .child(
            div()
                .font_weight(FontWeight::MEDIUM)
                .text_color(p.ink_muted)
                .child(name.to_string()),
        )
        .child(format!(" · {reason}"))
}

/// The dashed note a scanned repository with no checks shows.
fn scanned_empty(p: &Palette) -> Div {
    note(NO_CHECKS, "project-no-checks", p)
}

/// A dashed note that says why there is nothing to draw.
fn note(line: &'static str, selector: &'static str, p: &Palette) -> Div {
    div()
        .debug_selector(move || selector.into())
        .px(px(14.))
        .py(px(12.))
        .border_1()
        .border_dashed()
        .border_color(p.line_strong)
        .rounded(px(RADIUS_LG))
        .t_prose_sm()
        .text_color(p.ink_faint)
        .child(text(line))
}

/// The dashed note the page shows when the search and filters keep no check,
/// with the way back to all of them.
fn no_match(p: &Palette, cx: &Context<ProjectPageView>) -> Div {
    let clear = cx.listener(|view, _: &ClickEvent, window, cx| view.clear_filters(window, cx));
    div()
        .debug_selector(|| "project-no-matches".into())
        .px(px(14.))
        .py(px(12.))
        .border_1()
        .border_dashed()
        .border_color(p.line_strong)
        .rounded(px(RADIUS_LG))
        .flex()
        .items_center()
        .gap(px(10.))
        .child(
            text(NO_MATCHES)
                .flex_1()
                .t_prose_sm()
                .text_color(p.ink_faint),
        )
        .child(
            div().debug_selector(|| "no-match-clear".into()).child(
                Button::new("no-match-clear")
                    .ghost()
                    .small()
                    .label("Clear filters")
                    .on_click(clear),
            ),
        )
}

/// The list of every file a board was built from, as the board header's
/// disclosure opens it.
fn files_list(folder: &Path, board: &CheckBoard, p: &Palette) -> Div {
    let selector = format!("board-files-list:{}", folder.display());
    div()
        .debug_selector(move || selector)
        .mb(px(10.))
        .px(px(10.))
        .py(px(6.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .bg(p.surface)
        .border_1()
        .border_color(p.line)
        .rounded(px(RADIUS_SM))
        .children(board.scanned.iter().map(|path| {
            text(path.display().to_string())
                .t_code_sm()
                .text_color(p.ink_muted)
        }))
}

/// A check's trigger badges, in [`TRIGGERS`] order.
fn badges(triggers: &BTreeSet<Trigger>, p: &Palette) -> Div {
    div().flex().flex_wrap().gap(px(4.)).children(
        TRIGGERS
            .iter()
            .filter(|trigger| triggers.contains(trigger))
            .map(|trigger| badge(*trigger, p)),
    )
}

/// One trigger badge: a neutral outline, so nothing reads as a warning.
fn badge(trigger: Trigger, p: &Palette) -> Div {
    div()
        .px(px(5.))
        .py(px(1.))
        .border_1()
        .border_color(p.line_strong)
        .rounded(px(RADIUS_XS))
        .bg(p.surface_raised)
        .text_color(p.ink_muted)
        .t_caption()
        .child(text(trigger_label(trigger)))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::time::Duration;

    use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};
    use panoptes_core::model::{BoardSummary, ProjectId, SourceRef};

    use super::*;
    use crate::ds;
    use crate::fixtures::{PANOPTES, PROTOTYPES, panoptes_board};

    fn p1() -> ProjectId {
        ProjectId("p1".into())
    }

    fn board_checks(board: &CheckBoard) -> Vec<&Check> {
        board
            .columns
            .iter()
            .flat_map(|(_, checks)| checks)
            .collect()
    }

    fn named<'a>(checks: &'a [&Check], name: &str) -> &'a Check {
        checks.iter().find(|check| check.name == name).expect(name)
    }

    fn page(boards: Vec<FolderBoard>) -> ProjectPage {
        ProjectPage {
            id: p1(),
            name: "panoptes".to_string(),
            folder_count: count(boards.len()),
            repo_count: 2,
            boards,
            selected_repo: None,
            confirm_remove: false,
        }
    }

    /// The page of every repository: one scanned, one not.
    fn every_repository() -> ProjectPage {
        page(vec![
            FolderBoard {
                folder: PathBuf::from(PANOPTES),
                board: Some(panoptes_board()),
            },
            FolderBoard {
                folder: PathBuf::from(PROTOTYPES),
                board: None,
            },
        ])
    }

    /// A scanned board whose only checks are the fixture's formatting ones,
    /// so no trigger filter of `commit` or `scheduled` keeps any of them.
    fn style_only_board(repo: &str) -> CheckBoard {
        let board = panoptes_board();
        let checks: Vec<Check> = board
            .columns
            .iter()
            .filter(|(category, _)| *category == Category::Style)
            .flat_map(|(_, checks)| checks.clone())
            .collect();
        CheckBoard {
            repo: PathBuf::from(repo),
            summary: BoardSummary {
                total: count(checks.len()),
                push_and_ci: 1,
                by_hand_only: 0,
            },
            columns: vec![(Category::Style, checks)],
            scanned: board.scanned,
        }
    }

    /// A board of `total` checks in one category, each with its own command.
    fn many_checks(total: usize) -> CheckBoard {
        let checks: Vec<Check> = (0..total)
            .map(|index| Check {
                name: format!("check {index}"),
                command: format!("run {index}"),
                what: String::new(),
                category: Category::Style,
                triggers: [Trigger::Push].into(),
                sources: vec![SourceRef {
                    file: PathBuf::from("scripts/check.sh"),
                    line: Some(u32::try_from(index).unwrap_or(u32::MAX)),
                    note: None,
                }],
            })
            .collect();
        CheckBoard {
            repo: PathBuf::from(PANOPTES),
            summary: BoardSummary {
                total: count(total),
                push_and_ci: count(total),
                by_hand_only: 0,
            },
            columns: vec![(Category::Style, checks)],
            scanned: vec![PathBuf::from("scripts/check.sh")],
        }
    }

    /// The page of one repository, showing `board`.
    fn one_repository(repo: &str, board: Option<CheckBoard>) -> ProjectPage {
        ProjectPage {
            selected_repo: Some(PathBuf::from(repo)),
            ..page(vec![FolderBoard {
                folder: PathBuf::from(repo),
                board,
            }])
        }
    }

    #[::core::prelude::v1::test]
    fn an_edge_is_painted_where_its_canvas_is_not_at_the_window_corner() {
        let line = EdgeLine {
            from: GraphPoint { x: 240., y: 16. },
            to: GraphPoint { x: 308., y: 66. },
            highlighted: false,
            dimmed: false,
        };
        let origin = point(px(400.), px(300.));
        let path = edge_path(origin, &line, 1.).expect("an edge builds");
        let bounds = path.bounds;
        // The stroke widens the box by half its weight on every side.
        let slack = 1.;
        assert!(
            bounds.origin.x >= px(400. + 240. - slack) && bounds.origin.y >= px(300. + 16. - slack),
            "the edge starts at the canvas's origin plus its point, not at the window's: {bounds:?}"
        );
        assert!(
            bounds.bottom_right().x <= px(400. + 308. + slack)
                && bounds.bottom_right().y <= px(300. + 66. + slack),
            "the curve stays between its two ends: {bounds:?}"
        );
        assert!(edge_path(origin, &line, 1.5).is_some());
    }

    #[::core::prelude::v1::test]
    fn the_counts_line_counts_folders_and_repos() {
        assert_eq!(counts_line(2, 2), "2 folders · 2 git repos");
        assert_eq!(counts_line(1, 1), "1 folder · 1 git repo");
        assert_eq!(counts_line(1, 0), "1 folder · 0 git repos");
    }

    #[::core::prelude::v1::test]
    fn the_summary_names_push_and_ci_and_by_hand_checks() {
        assert_eq!(
            summary_line(&panoptes_board().summary),
            "11 checks · 7 run before every push and again in CI · 1 only by hand"
        );
        let one = BoardSummary {
            total: 1,
            push_and_ci: 1,
            by_hand_only: 0,
        };
        assert_eq!(
            summary_line(&one),
            "1 check · 1 runs before every push and again in CI",
            "the count is the subject: one runs, several run"
        );
        let two = BoardSummary {
            total: 2,
            push_and_ci: 2,
            by_hand_only: 0,
        };
        assert_eq!(
            summary_line(&two),
            "2 checks · 2 run before every push and again in CI"
        );
    }

    #[::core::prelude::v1::test]
    fn triggers_are_labelled_in_enum_order() {
        let labels: Vec<&str> = TRIGGERS
            .iter()
            .map(|trigger| trigger_label(*trigger))
            .collect();
        assert_eq!(
            labels,
            ["commit", "push", "ci", "scheduled", "by hand", "agents"]
        );
        let ids: Vec<&str> = TRIGGERS
            .iter()
            .map(|trigger| trigger_id(*trigger))
            .collect();
        assert_eq!(
            ids,
            ["commit", "push", "ci", "scheduled", "by-hand", "agents"]
        );
    }

    #[::core::prelude::v1::test]
    fn the_trigger_counts_count_the_visible_boards() {
        let board = FolderBoard {
            folder: PathBuf::from(PANOPTES),
            board: Some(panoptes_board()),
        };
        let counts = trigger_counts(std::slice::from_ref(&board), &Filters::default());
        assert_eq!(
            counts,
            [
                (Trigger::Commit, 2),
                (Trigger::Push, 7),
                (Trigger::Ci, 8),
                (Trigger::Scheduled, 1),
                (Trigger::ByHand, 1),
                (Trigger::AgentsTold, 8),
            ]
        );
        assert!(
            trigger_counts(&[], &Filters::default())
                .iter()
                .all(|(_, count)| *count == 0)
        );
        assert_eq!(
            trigger_counts(&[], &Filters::default()).len(),
            TRIGGERS.len()
        );
        let missing = FolderBoard {
            folder: PathBuf::from(PROTOTYPES),
            board: None,
        };
        assert_eq!(
            trigger_counts(std::slice::from_ref(&missing), &Filters::default()),
            trigger_counts(&[], &Filters::default())
        );
        let only_tests = Filters {
            category: Some(Category::Tests),
            ..Filters::default()
        };
        let counts = trigger_counts(std::slice::from_ref(&board), &only_tests);
        assert_eq!(
            counts,
            [
                (Trigger::Commit, 0),
                (Trigger::Push, 4),
                (Trigger::Ci, 4),
                (Trigger::Scheduled, 0),
                (Trigger::ByHand, 0),
                (Trigger::AgentsTold, 4),
            ],
            "the chips count what the other filters leave on offer"
        );
    }

    #[::core::prelude::v1::test]
    fn the_filtered_line_reads_n_of_total() {
        assert_eq!(filtered_line(3, 11), "3 of 11 checks");
        assert_eq!(filtered_line(1, 1), "1 of 1 check");
        assert_eq!(filtered_line(0, 11), "0 of 11 checks");
    }

    #[::core::prelude::v1::test]
    fn source_lines_carry_the_line_and_the_summary_says_how_many() {
        let file = SourceRef {
            file: PathBuf::from("scripts/check.sh"),
            line: Some(8),
            note: None,
        };
        assert_eq!(source_line(&file), "scripts/check.sh:8");
        let whole = SourceRef {
            line: None,
            ..file.clone()
        };
        assert_eq!(source_line(&whole), "scripts/check.sh");
        let board = panoptes_board();
        let checks = board_checks(&board);
        assert_eq!(
            source_summary(named(&checks, "rustfmt")),
            "scripts/check.sh:8"
        );
        assert_eq!(source_summary(named(&checks, "smoke")), "AGENTS.md:113");
        let two = Check {
            sources: vec![
                file,
                SourceRef {
                    file: PathBuf::from("AGENTS.md"),
                    line: Some(113),
                    note: Some("when the Pi adapter could be affected".into()),
                },
            ],
            ..named(&checks, "rustfmt").clone()
        };
        assert_eq!(source_summary(&two), "2 sources");
        let none = Check {
            sources: Vec::new(),
            ..two
        };
        assert_eq!(source_summary(&none), "");
    }

    #[::core::prelude::v1::test]
    fn base_names_titles_and_file_counts() {
        assert_eq!(base_name(Path::new(PROTOTYPES)), "brenock.one.prototypes");
        assert_eq!(base_name(Path::new("/")), "/");
        assert_eq!(category_title(Category::Security), "SECURITY");
        assert_eq!(files_label(7), "7 files");
        assert_eq!(files_label(1), "1 file");
        assert_eq!(files_label(0), "0 files");
    }

    #[::core::prelude::v1::test]
    fn a_matrix_cell_shows_a_count_a_dash_or_a_question_mark() {
        assert_eq!(cell_text(MatrixCell::Present(3)), "3");
        assert_eq!(cell_text(MatrixCell::Absent), "–");
        assert_eq!(cell_text(MatrixCell::NotScanned), "?");
    }

    #[::core::prelude::v1::test]
    fn the_modes_are_grabbed_and_tabled_in_that_order() {
        assert_eq!(MODES, [Mode::Graph, Mode::Table]);
        assert_eq!(Mode::default(), Mode::Graph);
        assert_eq!(mode_label(Mode::Graph), "Graph");
        assert_eq!(mode_id(Mode::Table), "table");
    }

    #[::core::prelude::v1::test]
    fn cards_are_keyed_by_repository_and_command_not_name() {
        let board = panoptes_board();
        let checks = board_checks(&board);
        let one = named(&checks, "rustfmt");
        let repo = Path::new(PANOPTES);
        let other = Path::new(PROTOTYPES);
        assert_eq!(check_key(repo, one), check_key(repo, one));
        assert_ne!(check_key(repo, one), check_key(other, one));
        let same_name = Check {
            command: "cargo fmt --all".into(),
            ..one.clone()
        };
        assert_ne!(check_key(repo, one), check_key(repo, &same_name));
        assert_ne!(
            card_selector(&check_key(repo, one)),
            card_selector(&check_key(other, one))
        );
    }

    struct Root(Entity<ProjectPageView>);

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            self.0.clone()
        }
    }

    fn render(page: Option<ProjectPage>) -> (Entity<ProjectPageView>, VisualTestContext) {
        render_with(page, Rc::new(|_, _, _| {}))
    }

    fn render_with(
        page: Option<ProjectPage>,
        dispatch: Dispatch,
    ) -> (Entity<ProjectPageView>, VisualTestContext) {
        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx, None);
        });
        let built: Rc<RefCell<Option<Entity<ProjectPageView>>>> = Rc::default();
        let slot = built.clone();
        let (_, cx) = app.add_window_view(move |window, cx| {
            let view = cx.new(|cx| ProjectPageView::new(dispatch, window, cx));
            *slot.borrow_mut() = Some(view.clone());
            Root(view)
        });
        let mut cx = cx.clone();
        let view = built.borrow().clone().expect("the view is built");
        view.update_in(&mut cx, |view, window, cx| view.set_page(page, window, cx));
        cx.run_until_parked();
        (view, cx)
    }

    fn click(cx: &mut VisualTestContext, selector: &str) {
        cx.run_until_parked();
        let at = cx
            .debug_bounds(selector.to_string().leak())
            .unwrap_or_else(|| panic!("{selector} is rendered"))
            .center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    fn shown(cx: &mut VisualTestContext, selector: &str) -> bool {
        cx.run_until_parked();
        cx.debug_bounds(selector.to_string().leak()).is_some()
    }

    /// The bounds of the text node showing exactly `content`.
    fn find(cx: &mut VisualTestContext, content: &str) -> Option<Bounds<Pixels>> {
        cx.debug_bounds(format!("text:{content}").leak())
    }

    fn assert_texts(cx: &mut VisualTestContext, texts: &[&str]) {
        for content in texts {
            assert!(find(cx, content).is_some(), "{content:?} is rendered");
        }
    }

    fn assert_no_text(cx: &mut VisualTestContext, texts: &[&str]) {
        for content in texts {
            assert!(find(cx, content).is_none(), "{content:?} is hidden");
        }
    }

    /// Shrinks the window so fixed-width content has to scroll.
    fn narrow(cx: &mut VisualTestContext) {
        cx.simulate_resize(size(px(700.), px(900.)));
        cx.run_until_parked();
    }

    fn selector(value: &str) -> &'static str {
        value.to_string().leak()
    }

    fn card(folder: &str, command: &str) -> &'static str {
        selector(&card_selector(&CheckKey {
            repo: PathBuf::from(folder),
            command: command.to_string(),
        }))
    }

    fn check_node(folder: &str, command: &str) -> &'static str {
        selector(&check_node_selector(&CheckKey {
            repo: PathBuf::from(folder),
            command: command.to_string(),
        }))
    }

    fn files(repo: &str) -> &'static str {
        selector(&format!("board-files:{repo}"))
    }

    fn files_list_selector(repo: &str) -> &'static str {
        selector(&format!("board-files-list:{repo}"))
    }

    fn repo_row(repo: &str) -> &'static str {
        selector(&format!("repo-row:{repo}"))
    }

    fn matrix_name(repo: &str) -> &'static str {
        selector(&format!("matrix-name:{repo}"))
    }

    fn cell(repo: &str, category: Category) -> &'static str {
        selector(&matrix_cell_selector(Path::new(repo), category))
    }

    fn column(repo: &str, category: Category) -> &'static str {
        selector(&format!("column:{repo}:{}", category_title(category)))
    }

    fn heading(repo: &str, category: Category) -> &'static str {
        selector(&format!(
            "column-heading:{repo}:{}",
            category_title(category)
        ))
    }

    /// The view's focus handle for the control with `selector`.
    fn handle(
        cx: &mut VisualTestContext,
        view: &Entity<ProjectPageView>,
        selector: &str,
    ) -> FocusHandle {
        view.update_in(cx, |view, _, _| {
            view.focus
                .get(selector)
                .unwrap_or_else(|| panic!("{selector} has a focus handle"))
                .clone()
        })
    }

    /// Puts the keyboard focus on the control with `selector`, as Tab would.
    fn focus(cx: &mut VisualTestContext, view: &Entity<ProjectPageView>, selector: &str) {
        let handle = handle(cx, view, selector);
        cx.update(|window, cx| window.focus(&handle, cx));
        cx.run_until_parked();
    }

    fn focused(cx: &mut VisualTestContext, view: &Entity<ProjectPageView>, selector: &str) -> bool {
        let handle = handle(cx, view, selector);
        cx.update(|window, _| handle.is_focused(window))
    }

    /// Types `text` into the page's search field.
    fn type_search(cx: &mut VisualTestContext, view: &Entity<ProjectPageView>, text: &str) {
        view.update_in(cx, |view, window, cx| {
            let focus = view.query.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        });
        cx.simulate_input(text);
        cx.run_until_parked();
    }

    fn search_handle(cx: &mut VisualTestContext, view: &Entity<ProjectPageView>) -> FocusHandle {
        view.update_in(cx, |view, _, cx| view.query.read(cx).focus_handle(cx))
    }

    fn search_focused(cx: &mut VisualTestContext, view: &Entity<ProjectPageView>) -> bool {
        let handle = search_handle(cx, view);
        cx.update(|window, _| handle.is_focused(window))
    }

    /// One physical press: GPUI turns a focused clickable control's KeyUp
    /// into a click, so the test dispatches both halves.
    fn press(cx: &mut VisualTestContext, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.run_until_parked();
    }

    #[::core::prelude::v1::test]
    fn remove_asks_and_the_confirm_removes_or_cancels() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| log.borrow_mut().push(action));
        let (_, mut cx) = render_with(Some(page(Vec::new())), dispatch.clone());
        assert!(!shown(&mut cx, "project-remove-confirm"));
        click(&mut cx, "project-remove");

        let confirming = ProjectPage {
            confirm_remove: true,
            ..page(Vec::new())
        };
        let (_, mut cx) = render_with(Some(confirming), dispatch);
        assert!(!shown(&mut cx, "project-remove"));
        assert_texts(&mut cx, &[&confirm_line("panoptes")]);
        click(&mut cx, "project-remove-no");
        click(&mut cx, "project-remove-yes");
        let id = p1();
        assert_eq!(
            *seen.borrow(),
            vec![
                Action::AskRemoveProject(id.clone()),
                Action::CancelRemoveProject,
                Action::RemoveProject(id),
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn one_press_on_remove_dispatches_remove_once() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| log.borrow_mut().push(action));
        let confirming = ProjectPage {
            confirm_remove: true,
            ..page(Vec::new())
        };
        let (_, mut cx) = render_with(Some(confirming), dispatch);
        let handle = cx
            .update(|_, cx| ds::button_focus_handle("project-remove-yes", cx))
            .expect("the confirm's Remove button");
        cx.update(|window, cx| window.focus(&handle, cx));
        cx.run_until_parked();
        press(&mut cx, "enter");
        assert_eq!(
            *seen.borrow(),
            vec![Action::RemoveProject(p1())],
            "one press removes once"
        );
    }

    #[::core::prelude::v1::test]
    fn the_page_starts_on_the_graph_and_the_toggle_switches_to_the_table() {
        let (_, mut cx) = render(Some(every_repository()));
        assert_texts(&mut cx, &["panoptes", "2 folders · 2 git repos", LABEL]);
        assert!(shown(&mut cx, "graph-overview"));
        assert!(!shown(&mut cx, "project-matrix"));
        assert!(!shown(&mut cx, "check-card:"));
        click(&mut cx, "mode-table");
        assert!(!shown(&mut cx, "graph-overview"));
        assert!(shown(&mut cx, "project-matrix"));
        click(&mut cx, "mode-graph");
        assert!(shown(&mut cx, "graph-overview"));
        assert!(!shown(&mut cx, "project-matrix"));
    }

    #[::core::prelude::v1::test]
    fn an_edge_count_is_centred_on_its_edge() {
        let (_, mut cx) = render(Some(every_repository()));
        let frame = cx.debug_bounds("graph-overview").expect("the overview");
        let graph = overview_graph(&matrix(&every_repository().boards, &Filters::default()));
        let edge = &graph.edges[0];
        let label = cx
            .debug_bounds(format!("edge-count:0:{}", edge.count).leak())
            .expect("the first edge's count");
        let middle = point(
            frame.origin.x + px((edge.from.x + edge.to.x) / 2.),
            frame.origin.y + px((edge.from.y + edge.to.y) / 2.),
        );
        assert_eq!(label.center(), middle);
    }

    #[::core::prelude::v1::test]
    fn the_overview_graph_links_each_repository_to_its_categories() {
        let (_, mut cx) = render(Some(every_repository()));
        for node in [
            repository_node_selector(Path::new(PANOPTES)),
            repository_node_selector(Path::new(PROTOTYPES)),
            category_node_selector(Category::Style),
            category_node_selector(Category::Tests),
            category_node_selector(Category::Security),
            category_node_selector(Category::History),
            category_node_selector(Category::Runtime),
        ] {
            assert!(
                shown(&mut cx, &node),
                "{node} is drawn in the overview graph"
            );
        }
        assert!(
            !shown(&mut cx, &category_node_selector(Category::Types),),
            "a category no check uses has no node"
        );
        assert!(shown(&mut cx, "edge-count:1:4"));
        assert!(shown(&mut cx, "edge-count:0:3"));
        assert!(
            shown(&mut cx, "edge-count:3:1") && shown(&mut cx, "edge-count:4:1"),
            "two edges carrying the same count still have their own element"
        );
        assert!(shown(&mut cx, repo_row(PANOPTES)));
        assert!(shown(&mut cx, repo_row(PROTOTYPES)));
        assert_texts(&mut cx, &["11 checks · 8 in CI", "not scanned yet"]);
        assert_no_text(&mut cx, &["cargo fmt --all --check"]);
    }

    #[::core::prelude::v1::test]
    fn a_repository_node_or_row_opens_that_repository() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| log.borrow_mut().push(action));
        let (_, mut cx) = render_with(Some(every_repository()), dispatch);
        click(&mut cx, &repository_node_selector(Path::new(PROTOTYPES)));
        click(&mut cx, repo_row(PANOPTES));
        assert_eq!(
            *seen.borrow(),
            vec![
                Action::SelectRepository {
                    project: p1(),
                    repo: PathBuf::from(PROTOTYPES),
                },
                Action::SelectRepository {
                    project: p1(),
                    repo: PathBuf::from(PANOPTES),
                },
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn a_category_node_keeps_only_that_category_and_clears_again() {
        let (_, mut cx) = render(Some(every_repository()));
        assert!(!shown(&mut cx, "category-filter"));
        click(&mut cx, &category_node_selector(Category::Tests));
        assert!(shown(&mut cx, "category-filter"));
        assert_texts(&mut cx, &["Category: TESTS", "4 of 11 checks"]);
        assert!(
            !shown(&mut cx, &category_node_selector(Category::Style)),
            "the graph keeps only the chosen category"
        );
        click(&mut cx, "category-clear");
        assert!(!shown(&mut cx, "category-filter"));
        assert!(shown(&mut cx, &category_node_selector(Category::Style)));
    }

    #[::core::prelude::v1::test]
    fn the_table_shows_a_row_per_repository_and_a_column_per_category() {
        let (_, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        assert_texts(
            &mut cx,
            &[
                "REPOSITORY",
                "STYLE",
                "TYPES",
                "TESTS",
                "BUILD",
                "SECURITY",
                "HISTORY",
                "RUNTIME",
                "CHECKS",
                "11 of 11 checks",
                "8 in CI",
                "not scanned yet",
            ],
        );
        assert!(shown(&mut cx, matrix_name(PANOPTES)));
        assert!(shown(&mut cx, matrix_name(PROTOTYPES)));
        assert!(shown(&mut cx, cell(PANOPTES, Category::Tests)));
        assert!(shown(&mut cx, cell(PANOPTES, Category::Types)));
        assert_no_text(&mut cx, &["cargo fmt --all --check"]);
        assert!(!shown(&mut cx, "graph-overview"));
    }

    #[::core::prelude::v1::test]
    fn a_matrix_cell_opens_its_repository_focused_on_the_category() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| log.borrow_mut().push(action));
        let (_, mut cx) = render_with(Some(every_repository()), dispatch);
        click(&mut cx, "mode-table");
        click(&mut cx, cell(PANOPTES, Category::Tests));
        assert_eq!(
            *seen.borrow(),
            vec![Action::SelectRepository {
                project: p1(),
                repo: PathBuf::from(PANOPTES),
            }]
        );
        assert_texts(&mut cx, &["Category: TESTS", "4 of 11 checks"]);
        assert!(shown(&mut cx, "project-detail"));
        assert_texts(&mut cx, &["CATEGORY", "4 of 4 checks", "1 repository"]);
    }

    #[::core::prelude::v1::test]
    fn a_matrix_row_name_shows_the_repository_counts() {
        let (_, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        assert!(!shown(&mut cx, "project-detail"));
        click(&mut cx, matrix_name(PANOPTES));
        assert_texts(
            &mut cx,
            &[
                "REPOSITORY",
                "scanned",
                "11 of 11 checks",
                "8",
                "STYLE",
                "3 checks",
            ],
        );
        click(&mut cx, "detail-close");
        assert!(!shown(&mut cx, "project-detail"));
    }

    #[::core::prelude::v1::test]
    fn the_matrix_column_heading_keeps_only_its_category() {
        let (_, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        click(&mut cx, "matrix-column:tests");
        assert_texts(&mut cx, &["Category: TESTS", "4 of 11 checks"]);
        assert!(shown(&mut cx, cell(PANOPTES, Category::Tests)));
        assert!(shown(&mut cx, cell(PANOPTES, Category::Types)));
        click(&mut cx, "matrix-column:tests");
        assert!(!shown(&mut cx, "category-filter"));
    }

    #[::core::prelude::v1::test]
    fn the_filter_narrows_the_page_and_shows_n_of_total() {
        let (_, mut cx) = render(Some(every_repository()));
        assert!(!shown(&mut cx, "project-filter-count"));
        click(&mut cx, "trigger-chip-commit");
        assert_texts(&mut cx, &["2 of 11 checks"]);
        assert!(
            shown(&mut cx, &category_node_selector(Category::History)),
            "only the categories the kept checks use stay"
        );
        assert!(!shown(&mut cx, &category_node_selector(Category::Style)));
        click(&mut cx, "trigger-chip-push");
        assert_texts(&mut cx, &["9 of 11 checks"]);
        click(&mut cx, "trigger-clear");
        assert!(!shown(&mut cx, "project-filter-count"));
        assert!(!shown(&mut cx, "trigger-clear"));
    }

    #[::core::prelude::v1::test]
    fn the_search_narrows_every_view_and_clears() {
        let (view, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        type_search(&mut cx, &view, "rustfmt");
        assert_texts(&mut cx, &["1 of 11 checks"]);
        assert!(shown(&mut cx, cell(PANOPTES, Category::Style)));
        assert!(
            !shown(&mut cx, matrix_name(PROTOTYPES)),
            "a repository neither the query nor a check names is dropped"
        );
        click(&mut cx, "search-clear");
        assert!(!shown(&mut cx, "project-filter-count"));
        assert!(shown(&mut cx, matrix_name(PROTOTYPES)));
        assert_texts(&mut cx, &["11 of 11 checks"]);
    }

    #[::core::prelude::v1::test]
    fn a_search_matching_nothing_says_so_and_clears() {
        let (view, mut cx) = render(Some(every_repository()));
        type_search(&mut cx, &view, "nothing matches this");
        assert_texts(&mut cx, &[NO_MATCHES]);
        assert!(shown(&mut cx, "project-no-matches"));
        assert!(!shown(&mut cx, "graph-overview"));
        click(&mut cx, "no-match-clear");
        assert!(!shown(&mut cx, "project-no-matches"));
        assert!(shown(&mut cx, "graph-overview"));
    }

    #[::core::prelude::v1::test]
    fn the_search_reads_repositories_checks_and_sources() {
        let (view, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        type_search(&mut cx, &view, "prototypes");
        assert!(shown(&mut cx, matrix_name(PROTOTYPES)));
        assert!(
            !shown(&mut cx, matrix_name(PANOPTES)),
            "the repository path is what matched"
        );
        click(&mut cx, "filter-clear");
        type_search(&mut cx, &view, "scripts/check.sh");
        assert_texts(&mut cx, &["7 of 11 checks"]);
        click(&mut cx, "filter-clear");
        type_search(&mut cx, &view, "gitleaks");
        assert_texts(&mut cx, &["1 of 11 checks"]);
    }

    #[::core::prelude::v1::test]
    fn the_selected_repository_shows_three_lanes_of_sources_checks_and_triggers() {
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        assert_texts(&mut cx, &[LABEL_ONE]);
        assert!(shown(&mut cx, "graph-repository"));
        assert!(!shown(&mut cx, "graph-overview"));
        for node in [
            source_node_selector(Path::new(PANOPTES), Path::new("scripts/check.sh")),
            source_node_selector(Path::new(PANOPTES), Path::new("AGENTS.md")),
            check_node_selector(&CheckKey {
                repo: PathBuf::from(PANOPTES),
                command: "cargo fmt --all --check".into(),
            }),
            trigger_node_selector(Path::new(PANOPTES), Trigger::ByHand),
        ] {
            assert!(shown(&mut cx, &node), "{node} is drawn");
        }
        assert_texts(
            &mut cx,
            &[
                "check.sh",
                "scripts · 7 checks",
                "AGENTS.md",
                "cargo fmt --all --check",
                "scheduled",
                "by hand",
            ],
        );
        assert!(shown(&mut cx, "project-checks"));
        assert!(shown(&mut cx, card(PANOPTES, "cargo fmt --all --check")));
    }

    #[::core::prelude::v1::test]
    fn selecting_a_check_node_shows_its_detail() {
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        assert!(!shown(&mut cx, "project-detail"));
        click(&mut cx, check_node(PANOPTES, "cargo fmt --all --check"));
        assert_texts(
            &mut cx,
            &[
                "CHECK",
                "STYLE",
                "push, ci, agents",
                "Formatting.",
                "scripts/check.sh:8",
            ],
        );
        assert!(shown(&mut cx, "project-detail"));
        click(
            &mut cx,
            check_node(PANOPTES, "gitleaks protect --staged --redact --no-banner"),
        );
        assert_texts(
            &mut cx,
            &["SECURITY", "commit", "Secrets in staged changes."],
        );
        assert_no_text(&mut cx, &["STYLE"]);
        click(
            &mut cx,
            check_node(PANOPTES, "gitleaks protect --staged --redact --no-banner"),
        );
        assert!(!shown(&mut cx, "project-detail"), "the selection toggles");
    }

    #[::core::prelude::v1::test]
    fn a_source_and_a_trigger_node_list_the_checks_they_connect_to() {
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        click(
            &mut cx,
            &source_node_selector(Path::new(PANOPTES), Path::new("scripts/check.sh")),
        );
        assert_texts(
            &mut cx,
            &[
                "SOURCE",
                "7 of 11 checks",
                "rustfmt",
                "cargo fmt --all --check",
            ],
        );
        click(
            &mut cx,
            &trigger_node_selector(Path::new(PANOPTES), Trigger::ByHand),
        );
        assert_texts(&mut cx, &["TRIGGER", "1 of 11 checks", "smoke"]);
        click(&mut cx, "detail-close");
        assert!(!shown(&mut cx, "project-detail"));
    }

    #[::core::prelude::v1::test]
    fn the_selected_repository_table_keeps_its_columns_and_their_cards() {
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        click(&mut cx, "mode-table");
        assert!(shown(&mut cx, &format!("board-columns:{PANOPTES}")));
        for category in CATEGORIES {
            if !matches!(category, Category::Types | Category::Build) {
                assert!(
                    shown(&mut cx, column(PANOPTES, category)),
                    "{category:?} column is drawn"
                );
            }
        }
        assert!(!shown(&mut cx, column(PANOPTES, Category::Types)));
        assert!(shown(&mut cx, card(PANOPTES, "sh scripts/smoke.sh")));
        assert!(!shown(&mut cx, "graph-repository"));
    }

    #[::core::prelude::v1::test]
    fn clicking_a_card_opens_every_source_and_note() {
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        click(&mut cx, "mode-table");
        let smoke = card(PANOPTES, "sh scripts/smoke.sh");
        assert_no_text(&mut cx, &["when the Pi adapter could be affected"]);
        click(&mut cx, smoke);
        assert_texts(
            &mut cx,
            &["AGENTS.md:113", "when the Pi adapter could be affected"],
        );
        click(&mut cx, smoke);
        assert_no_text(&mut cx, &["when the Pi adapter could be affected"]);
    }

    #[::core::prelude::v1::test]
    fn a_card_with_several_sources_lists_them_all_when_selected() {
        let source = |file: &str, line: u32, note: Option<&str>| SourceRef {
            file: PathBuf::from(file),
            line: Some(line),
            note: note.map(str::to_string),
        };
        let check = Check {
            name: "lint".into(),
            command: "cargo clippy --workspace".into(),
            what: "Lints; warnings are errors.".into(),
            category: Category::Style,
            triggers: [Trigger::Push, Trigger::AgentsTold].into(),
            sources: vec![
                source(".githooks/pre-push", 4, None),
                source("AGENTS.md", 20, Some("warnings are errors")),
            ],
        };
        let board = CheckBoard {
            repo: PathBuf::from(PANOPTES),
            summary: BoardSummary {
                total: 1,
                push_and_ci: 0,
                by_hand_only: 0,
            },
            columns: vec![(Category::Style, vec![check])],
            scanned: vec![
                PathBuf::from(".githooks/pre-push"),
                PathBuf::from("AGENTS.md"),
            ],
        };
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(board))));
        assert_texts(&mut cx, &["2 sources", "Lints; warnings are errors."]);
        assert_no_text(&mut cx, &[".githooks/pre-push:4", "AGENTS.md:20"]);
        click(&mut cx, card(PANOPTES, "cargo clippy --workspace"));
        assert_texts(
            &mut cx,
            &[
                ".githooks/pre-push:4",
                "AGENTS.md:20",
                "warnings are errors",
            ],
        );
        click(&mut cx, check_node(PANOPTES, "cargo clippy --workspace"));
        assert!(
            !shown(&mut cx, "project-detail"),
            "a card and its node select the same check"
        );
    }

    #[::core::prelude::v1::test]
    fn an_unscanned_repository_says_so_and_a_scanned_empty_one_says_no_checks() {
        let (_, mut cx) = render(Some(one_repository(PROTOTYPES, None)));
        assert_texts(&mut cx, &["brenock.one.prototypes · not scanned yet"]);
        assert!(!shown(&mut cx, "graph-repository"));

        let empty = CheckBoard {
            repo: PathBuf::from(PANOPTES),
            columns: Vec::new(),
            summary: BoardSummary::default(),
            scanned: vec![PathBuf::from("README.md")],
        };
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(empty.clone()))));
        assert_texts(&mut cx, &[NO_CHECKS]);
        assert!(shown(&mut cx, "project-no-checks"));
        assert!(!shown(&mut cx, "graph-repository"));

        let (_, mut cx) = render(Some(page(vec![FolderBoard {
            folder: PathBuf::from(PANOPTES),
            board: Some(empty),
        }])));
        assert_texts(&mut cx, &[NO_CHECKS]);
        assert!(shown(&mut cx, "graph-overview"));
        click(&mut cx, "mode-table");
        assert!(shown(&mut cx, "project-matrix"));
        assert!(!shown(&mut cx, "graph-overview"));
    }

    #[::core::prelude::v1::test]
    fn a_project_with_no_repository_says_so() {
        let (_, mut cx) = render(Some(page(Vec::new())));
        assert_texts(&mut cx, &[NO_REPOSITORIES]);
        assert!(!shown(&mut cx, "graph-overview"));
        click(&mut cx, "mode-table");
        assert_texts(&mut cx, &[NO_REPOSITORIES]);
        assert!(!shown(&mut cx, "project-matrix"));
    }

    #[::core::prelude::v1::test]
    fn repositories_that_were_never_scanned_read_as_unscanned_not_empty() {
        let (_, mut cx) = render(Some(page(vec![FolderBoard {
            folder: PathBuf::from(PROTOTYPES),
            board: None,
        }])));
        assert!(shown(&mut cx, "graph-overview"));
        assert_texts(&mut cx, &["not scanned yet"]);
        click(&mut cx, "mode-table");
        for category in CATEGORIES {
            assert!(shown(&mut cx, cell(PROTOTYPES, category)));
        }
        assert_texts(&mut cx, &["not scanned yet"]);
        assert_no_text(&mut cx, &[NO_CHECKS]);
    }

    #[::core::prelude::v1::test]
    fn the_board_header_lists_every_scanned_file_when_opened() {
        let board = panoptes_board();
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(board.clone()))));
        assert!(shown(&mut cx, files(PANOPTES)));
        assert!(!shown(&mut cx, files_list_selector(PANOPTES)));
        click(&mut cx, files(PANOPTES));
        assert!(shown(&mut cx, files_list_selector(PANOPTES)));
        for path in &board.scanned {
            assert_texts(&mut cx, &[&path.display().to_string()]);
        }
        click(&mut cx, files(PANOPTES));
        assert!(!shown(&mut cx, files_list_selector(PANOPTES)));
    }

    #[::core::prelude::v1::test]
    fn a_file_list_another_page_opened_does_not_count_as_open() {
        let (view, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        click(&mut cx, files(PANOPTES));
        assert!(view.read_with(&cx, |view, _| view.has_disclosures()));
        view.update_in(&mut cx, |view, window, cx| {
            view.set_page(Some(every_repository()), window, cx)
        });
        cx.run_until_parked();
        assert!(
            !view.read_with(&cx, |view, _| view.has_disclosures()),
            "no board on show lists its scanned files"
        );
        assert!(!shown(&mut cx, files_list_selector(PANOPTES)));
    }

    #[::core::prelude::v1::test]
    fn the_page_keeps_its_state_across_pages_of_one_project_and_resets_on_another() {
        let (view, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        click(&mut cx, "trigger-chip-commit");
        type_search(&mut cx, &view, "git");
        click(&mut cx, matrix_name(PANOPTES));
        let state = |cx: &mut VisualTestContext| {
            (
                shown(cx, "project-matrix"),
                shown(cx, "trigger-clear"),
                shown(cx, "search-clear"),
                shown(cx, "project-detail"),
            )
        };
        assert_eq!(state(&mut cx), (true, true, true, true));

        let mut same = every_repository();
        same.name = "panoptes again".into();
        view.update_in(&mut cx, |view, window, cx| {
            view.set_page(Some(same), window, cx)
        });
        cx.run_until_parked();
        assert_eq!(state(&mut cx), (true, true, true, true));
        assert_texts(&mut cx, &["panoptes again"]);

        let mut other = every_repository();
        other.id = ProjectId("p2".into());
        other.name = "another".into();
        view.update_in(&mut cx, |view, window, cx| {
            view.set_page(Some(other), window, cx)
        });
        cx.run_until_parked();
        assert_eq!(state(&mut cx), (false, false, false, false));
        assert_texts(&mut cx, &["another"]);
        assert!(shown(&mut cx, "graph-overview"));
    }

    #[::core::prelude::v1::test]
    fn another_repository_clears_the_selection() {
        let (view, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        click(&mut cx, check_node(PANOPTES, "cargo fmt --all --check"));
        assert!(shown(&mut cx, "project-detail"));
        view.update_in(&mut cx, |view, window, cx| {
            view.set_page(Some(every_repository()), window, cx)
        });
        cx.run_until_parked();
        assert!(!shown(&mut cx, "project-detail"));
        assert!(shown(&mut cx, "graph-overview"));
    }

    #[::core::prelude::v1::test]
    fn a_selected_repository_offers_the_way_back_to_all() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| log.borrow_mut().push(action));
        let (_, mut cx) = render_with(Some(one_repository(PROTOTYPES, None)), dispatch);
        assert_texts(&mut cx, &[LABEL_ONE]);
        click(&mut cx, "project-all-repos");
        assert_eq!(*seen.borrow(), vec![Action::SelectProject(p1())]);
    }

    #[::core::prelude::v1::test]
    fn columns_keep_their_minimum_width() {
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        click(&mut cx, "mode-table");
        for title in ["STYLE", "TESTS", "SECURITY", "HISTORY", "RUNTIME"] {
            let column = cx
                .debug_bounds(selector(&format!("column:{PANOPTES}:{title}")))
                .unwrap_or_else(|| panic!("{title}"));
            assert!(column.size.width >= px(COLUMN_MIN_WIDTH), "{title}");
        }
    }

    #[::core::prelude::v1::test]
    fn every_control_the_page_draws_can_take_the_focus() {
        let page = one_repository(PANOPTES, Some(panoptes_board()));
        let keys = focus_selectors(&page);
        let key = CheckKey {
            repo: PathBuf::from(PANOPTES),
            command: "cargo fmt --all --check".into(),
        };
        for selector in [
            "mode-graph".to_string(),
            "mode-table".to_string(),
            "trigger-chip-ci".to_string(),
            format!("repo-row:{PANOPTES}"),
            format!("matrix-name:{PANOPTES}"),
            category_node_selector(Category::Style),
            repository_node_selector(Path::new(PANOPTES)),
            card_selector(&key),
            check_node_selector(&key),
            source_node_selector(Path::new(PANOPTES), Path::new("scripts/check.sh")),
            trigger_node_selector(Path::new(PANOPTES), Trigger::ByHand),
            matrix_cell_selector(Path::new(PANOPTES), Category::Tests),
            "matrix-column:tests".to_string(),
            format!("column-heading:{PANOPTES}:STYLE"),
        ] {
            assert!(keys.contains(&selector), "{selector} is focusable");
        }
    }

    #[::core::prelude::v1::test]
    fn enter_selects_a_focused_graph_node_and_a_focused_card() {
        let (view, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        let node = selector(&check_node_selector(&CheckKey {
            repo: PathBuf::from(PANOPTES),
            command: "cargo fmt --all --check".into(),
        }));
        focus(&mut cx, &view, node);
        assert!(focused(&mut cx, &view, node));
        assert!(!shown(&mut cx, "project-detail"));
        press(&mut cx, "enter");
        assert_texts(&mut cx, &["CHECK", "rustfmt"]);
        assert!(
            shown(&mut cx, "project-detail"),
            "one press opens the selection instead of opening then closing it"
        );

        click(&mut cx, "mode-table");
        let card = card(PANOPTES, "cargo fmt --all --check");
        focus(&mut cx, &view, card);
        assert!(focused(&mut cx, &view, card));
        press(&mut cx, "space");
        assert!(
            !shown(&mut cx, "project-detail"),
            "a card and its node select the same check, so the second toggle closes it"
        );
    }

    #[::core::prelude::v1::test]
    fn the_mode_and_trigger_chips_answer_enter() {
        let (view, mut cx) = render(Some(every_repository()));
        focus(&mut cx, &view, "mode-table");
        press(&mut cx, "enter");
        assert!(shown(&mut cx, "project-matrix"));
        focus(&mut cx, &view, "mode-graph");
        press(&mut cx, "enter");
        assert!(shown(&mut cx, "graph-overview"));

        focus(&mut cx, &view, "trigger-chip-commit");
        press(&mut cx, "enter");
        assert_texts(&mut cx, &["2 of 11 checks"]);
        assert!(
            shown(&mut cx, "project-filter-count"),
            "one press keeps the trigger instead of toggling it twice"
        );
        press(&mut cx, "space");
        assert!(!shown(&mut cx, "project-filter-count"));
    }

    #[::core::prelude::v1::test]
    fn a_focused_matrix_cell_opens_its_repository() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| log.borrow_mut().push(action));
        let (view, mut cx) = render_with(Some(every_repository()), dispatch);
        click(&mut cx, "mode-table");
        let at = cell(PANOPTES, Category::Tests);
        focus(&mut cx, &view, at);
        assert!(focused(&mut cx, &view, at));
        press(&mut cx, "enter");
        assert_eq!(
            *seen.borrow(),
            vec![Action::SelectRepository {
                project: p1(),
                repo: PathBuf::from(PANOPTES),
            }],
            "one press dispatches one repository selection",
        );
    }

    #[::core::prelude::v1::test]
    fn the_detail_says_when_a_filter_hides_its_selection() {
        let (view, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        click(&mut cx, check_node(PANOPTES, "cargo fmt --all --check"));
        assert!(shown(&mut cx, "project-detail"));
        assert!(!shown(&mut cx, "project-detail-hidden"));
        type_search(&mut cx, &view, "gitleaks");
        assert!(shown(&mut cx, "project-detail"));
        assert!(
            shown(&mut cx, "project-detail-hidden"),
            "the search hides the selected check"
        );
        assert_texts(&mut cx, &[HIDDEN_SELECTION]);
        click(&mut cx, "filter-clear");
        assert!(!shown(&mut cx, "project-detail-hidden"));
        assert_texts(&mut cx, &["CHECK", "rustfmt"]);
    }

    #[::core::prelude::v1::test]
    fn a_category_is_set_and_cleared_from_every_surface_that_shows_it() {
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        click(&mut cx, "mode-table");
        click(&mut cx, heading(PANOPTES, Category::Tests));
        assert_texts(&mut cx, &["Category: TESTS"]);
        assert!(shown(&mut cx, "category-clear"));
        click(&mut cx, "category-clear");
        assert!(!shown(&mut cx, "category-filter"));
        click(&mut cx, heading(PANOPTES, Category::Style));
        assert_texts(&mut cx, &["Category: STYLE"]);
        click(&mut cx, heading(PANOPTES, Category::Style));
        assert!(!shown(&mut cx, "category-filter"));
        assert!(
            shown(&mut cx, column(PANOPTES, Category::Style)),
            "the column comes back once its category is dropped"
        );

        let (_, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        click(&mut cx, "matrix-column:security");
        assert_texts(&mut cx, &["Category: SECURITY"]);
        click(&mut cx, "matrix-column:security");
        assert!(!shown(&mut cx, "category-filter"));
    }

    #[::core::prelude::v1::test]
    fn a_filter_that_keeps_no_check_says_so_instead_of_drawing_an_empty_graph() {
        let boards = vec![
            FolderBoard {
                folder: PathBuf::from(PANOPTES),
                board: Some(style_only_board(PANOPTES)),
            },
            FolderBoard {
                folder: PathBuf::from(PROTOTYPES),
                board: Some(style_only_board(PROTOTYPES)),
            },
        ];
        let (_, mut cx) = render(Some(page(boards)));
        click(&mut cx, "trigger-chip-commit");
        assert_texts(&mut cx, &[NO_MATCHES]);
        assert!(shown(&mut cx, "project-no-matches"));
        assert!(!shown(&mut cx, "graph-overview"));
        assert!(!shown(
            &mut cx,
            &repository_node_selector(Path::new(PANOPTES))
        ));

        let (_, mut cx) = render(Some(one_repository(
            PANOPTES,
            Some(style_only_board(PANOPTES)),
        )));
        click(&mut cx, "trigger-chip-commit");
        assert_texts(&mut cx, &[NO_MATCHES]);
        assert!(shown(&mut cx, "project-no-matches"));
        assert!(!shown(&mut cx, "graph-repository"));
        assert!(!shown(&mut cx, "project-checks"));
    }

    #[::core::prelude::v1::test]
    fn a_filter_drops_only_the_repositories_it_keeps_nothing_of() {
        let boards = vec![
            FolderBoard {
                folder: PathBuf::from(PANOPTES),
                board: Some(panoptes_board()),
            },
            FolderBoard {
                folder: PathBuf::from(PROTOTYPES),
                board: Some(style_only_board(PROTOTYPES)),
            },
        ];
        let (_, mut cx) = render(Some(page(boards)));
        assert!(shown(&mut cx, repo_row(PANOPTES)));
        assert!(shown(&mut cx, repo_row(PROTOTYPES)));
        click(&mut cx, "trigger-chip-commit");
        assert!(shown(&mut cx, repo_row(PANOPTES)));
        assert!(
            !shown(&mut cx, repo_row(PROTOTYPES)),
            "the repository with no commit check leaves the list"
        );
        click(&mut cx, "filter-clear");
        assert!(shown(&mut cx, repo_row(PROTOTYPES)));
        click(&mut cx, "mode-table");
        click(&mut cx, "trigger-chip-commit");
        assert!(shown(&mut cx, matrix_name(PANOPTES)));
        assert!(!shown(&mut cx, matrix_name(PROTOTYPES)));
    }

    #[::core::prelude::v1::test]
    fn a_filtered_out_repository_selection_still_describes_itself() {
        let boards = vec![FolderBoard {
            folder: PathBuf::from(PANOPTES),
            board: Some(style_only_board(PANOPTES)),
        }];
        let (_, mut cx) = render(Some(page(boards)));
        click(&mut cx, "mode-table");
        click(&mut cx, matrix_name(PANOPTES));
        assert_texts(&mut cx, &["REPOSITORY", "scanned"]);
        click(&mut cx, "trigger-chip-commit");
        assert!(
            !shown(&mut cx, matrix_name(PANOPTES)),
            "the filter keeps no check of the repository"
        );
        assert!(shown(&mut cx, "project-detail"));
        assert!(shown(&mut cx, "project-detail-hidden"));
        assert_texts(&mut cx, &[HIDDEN_SELECTION, "REPOSITORY"]);
    }

    #[::core::prelude::v1::test]
    fn the_matrix_keeps_its_columns_and_scrolls_sideways() {
        let (_, mut cx) = render(Some(every_repository()));
        narrow(&mut cx);
        click(&mut cx, "mode-table");
        let table = cx.debug_bounds("project-matrix").expect("the matrix");
        let frame = cx
            .debug_bounds("project-matrix-scroll")
            .expect("the matrix's scroll frame");
        assert_eq!(table.size.width, px(MATRIX_WIDTH));
        assert!(
            frame.size.width < table.size.width,
            "the columns stay put and the matrix scrolls"
        );
    }

    #[::core::prelude::v1::test]
    fn a_long_repository_graph_scrolls_and_keeps_the_compact_list_in_reach() {
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(many_checks(100)))));
        narrow(&mut cx);
        let graph = cx.debug_bounds("graph-repository").expect("the graph");
        let frame = cx
            .debug_bounds("project-repository-graph-scroll")
            .expect("the graph's scroll frame");
        let list = cx.debug_bounds("project-checks").expect("the compact list");
        assert!(
            graph.size.height > px(GRAPH_MAX_HEIGHT),
            "a hundred checks are taller than the bound"
        );
        assert_eq!(frame.size.height, px(GRAPH_MAX_HEIGHT));
        assert!(
            list.origin.y < frame.bottom() + px(40.),
            "the compact list stays within the graph's own height"
        );
        assert!(
            frame.size.width < graph.size.width,
            "the graph still scrolls sideways"
        );
    }

    #[::core::prelude::v1::test]
    fn the_matrix_column_headers_answer_enter_and_space() {
        let (view, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        focus(&mut cx, &view, "matrix-column:tests");
        assert!(focused(&mut cx, &view, "matrix-column:tests"));
        assert!(!shown(&mut cx, "category-filter"));
        press(&mut cx, "enter");
        assert_texts(&mut cx, &["Category: TESTS"]);
        press(&mut cx, "space");
        assert!(!shown(&mut cx, "category-filter"));
    }

    #[::core::prelude::v1::test]
    fn a_page_that_drops_the_focused_control_moves_the_focus_to_the_search() {
        let (view, mut cx) = render(Some(every_repository()));
        let row = repo_row(PANOPTES);
        focus(&mut cx, &view, row);
        assert!(focused(&mut cx, &view, row));
        view.update_in(&mut cx, |view, window, cx| {
            view.set_page(
                Some(one_repository(PANOPTES, Some(panoptes_board()))),
                window,
                cx,
            );
        });
        cx.run_until_parked();
        assert!(
            !shown(&mut cx, row),
            "the selected repository's page no longer draws the overview row"
        );
        assert!(
            search_focused(&mut cx, &view),
            "the vanished control's handle stays in the view's superset, but the focus moves to the search"
        );
    }

    #[::core::prelude::v1::test]
    fn tab_reaches_the_page_graph_and_custom_controls() {
        let (view, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        let key = CheckKey {
            repo: PathBuf::from(PANOPTES),
            command: "cargo fmt --all --check".into(),
        };
        let selectors = [
            "mode-table",
            selector(&check_node_selector(&key)),
            card(PANOPTES, "cargo fmt --all --check"),
            selector(&source_node_selector(
                Path::new(PANOPTES),
                Path::new("scripts/check.sh"),
            )),
            selector(&trigger_node_selector(Path::new(PANOPTES), Trigger::ByHand)),
        ];
        let handles: Vec<FocusHandle> = selectors
            .iter()
            .map(|candidate| handle(&mut cx, &view, candidate))
            .collect();
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        let mut reached = vec![false; handles.len()];
        for _ in 0..300 {
            cx.update(|window, cx| window.focus_next(cx));
            cx.run_until_parked();
            for (index, candidate) in handles.iter().enumerate() {
                reached[index] |= cx.update(|window, _| candidate.is_focused(window));
            }
            if reached.iter().all(|found| *found) {
                break;
            }
        }
        for (selector, found) in selectors.iter().zip(reached) {
            assert!(found, "Tab reaches {selector}");
        }
    }

    #[::core::prelude::v1::test]
    fn each_self_removing_clear_button_leaves_the_focus_on_the_search() {
        let (view, mut cx) = render(Some(every_repository()));
        click(&mut cx, "trigger-chip-commit");
        type_search(&mut cx, &view, "git");
        click(&mut cx, "search-clear");
        assert!(!shown(&mut cx, "search-clear"));
        assert!(
            search_focused(&mut cx, &view),
            "Clear leaves the focus on the page's search"
        );
        click(&mut cx, "filter-clear");
        assert!(!shown(&mut cx, "filter-clear"));
        assert!(
            search_focused(&mut cx, &view),
            "Clear filters leaves the focus on the page's search"
        );

        let (view, mut cx) = render(Some(every_repository()));
        click(&mut cx, "trigger-chip-commit");
        click(&mut cx, "trigger-clear");
        assert!(search_focused(&mut cx, &view));

        let (view, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        click(&mut cx, "matrix-column:tests");
        click(&mut cx, "category-clear");
        assert!(search_focused(&mut cx, &view));

        let (view, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        click(&mut cx, check_node(PANOPTES, "cargo fmt --all --check"));
        click(&mut cx, "detail-close");
        assert!(search_focused(&mut cx, &view));
    }

    #[::core::prelude::v1::test]
    fn an_empty_category_selection_shows_zero_counts_instead_of_a_hidden_selection() {
        let (_, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        click(&mut cx, "matrix-column:types");
        assert!(shown(&mut cx, "category-filter"));
        assert!(shown(&mut cx, "project-detail"));
        assert!(
            !shown(&mut cx, "project-detail-hidden"),
            "an empty category is a real selection, not one the filters hid"
        );
        assert_texts(&mut cx, &["CATEGORY", "0 of 0 checks", "0 repositories"]);
    }

    #[::core::prelude::v1::test]
    fn a_graph_node_explains_its_whole_label_on_hover() {
        let (_, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        let node = check_node(PANOPTES, "cargo fmt --all --check");
        assert!(!shown(&mut cx, "tooltip"));
        let at = cx.debug_bounds(node).unwrap().center();
        cx.simulate_mouse_move(at, None, Modifiers::none());
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(600));
        cx.run_until_parked();
        cx.run_until_parked();
        assert!(
            shown(&mut cx, "tooltip"),
            "the node's label is cut off, so hovering names it in full"
        );
    }

    #[::core::prelude::v1::test]
    fn a_shared_button_the_next_page_drops_leaves_the_focus_on_the_search() {
        let (view, mut cx) = render(Some(one_repository(PANOPTES, Some(panoptes_board()))));
        let id = SharedString::from(format!("board-files:{PANOPTES}"));
        let handle = cx
            .update(|_, cx| ds::button_focus_handle(id, cx))
            .expect("the scanned-files button");
        cx.update(|window, cx| window.focus(&handle, cx));
        cx.run_until_parked();
        assert!(cx.update(|window, _| handle.is_focused(window)));
        view.update_in(&mut cx, |view, window, cx| {
            view.set_page(Some(every_repository()), window, cx)
        });
        cx.run_until_parked();
        let search = view.update_in(&mut cx, |view, _, cx| view.query.read(cx).focus_handle(cx));
        assert!(
            cx.update(|window, _| search.is_focused(window)),
            "the keyboard focus does not disappear"
        );
    }

    #[::core::prelude::v1::test]
    fn a_repository_page_keeps_the_category_a_matrix_cell_opened_it_with() {
        let (view, mut cx) = render(Some(every_repository()));
        click(&mut cx, "mode-table");
        click(&mut cx, cell(PANOPTES, Category::Tests));
        assert_texts(&mut cx, &["Category: TESTS"]);
        view.update_in(&mut cx, |view, window, cx| {
            view.set_page(
                Some(one_repository(PANOPTES, Some(panoptes_board()))),
                window,
                cx,
            );
        });
        cx.run_until_parked();
        assert_texts(&mut cx, &["Category: TESTS", "CATEGORY"]);
        assert!(shown(&mut cx, "project-detail"));
        assert!(!shown(&mut cx, "project-detail-hidden"));
    }
}
