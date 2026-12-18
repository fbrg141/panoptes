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
//! The page's parts live beside this file: `filters.rs` (the search, the
//! toggle and the chips), `graph.rs` (both graphs and their compact lists),
//! `table.rs` (the matrix and the category columns), `detail.rs` (the
//! detail panel) and `tests.rs`.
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
    input_frame, optic,
};
use crate::optic::OpticState;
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

/// A repository row's optic, in points.
const OPTIC_ROW: f32 = 14.;

mod detail;
mod filters;
mod graph;
mod table;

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

/// A matrix cell's width, and the width of its row's name and count columns.
const CELL_WIDTH: f32 = 74.;
const ROW_NAME_WIDTH: f32 = 220.;
const ROW_COUNT_WIDTH: f32 = 150.;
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

/// A text node that tests can find by its content (`text:<content>`).
fn text(content: impl Into<SharedString>) -> Div {
    let content = content.into();
    let selector = format!("text:{content}");
    div().debug_selector(|| selector).child(content)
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

    // --- One repository ----------------------------------------------------

    // --- Shared pieces -----------------------------------------------------
}

impl Render for ProjectPageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.page_element(window, cx)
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

#[cfg(test)]
mod tests;
