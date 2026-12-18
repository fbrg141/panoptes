//! The project page's pure models: the filters every part of the page
//! derives from, the repository-by-category matrix, the repositories and
//! categories overview graph, the source -> check -> trigger graph of one
//! repository, and the detail a selected node, cell or row shows.
//!
//! Everything here is a plain function over the page's data. Graph
//! coordinates are fixed, and the collections that decide an order are
//! sorted, so the same page always draws the same picture. Nothing here
//! needs a window, so every rule has a test.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use panoptes_core::model::{Category, Check, CheckBoard, SourceRef, Trigger};

use crate::state::FolderBoard;

/// The number of [`Category`] variants.
pub const CATEGORY_COUNT: usize = 7;
/// The number of [`Trigger`] variants.
pub const TRIGGER_COUNT: usize = 6;

/// Every category, in [`Category`]'s order: the matrix's columns and a
/// graph's category lane.
pub const CATEGORIES: [Category; CATEGORY_COUNT] = [
    Category::Style,
    Category::Types,
    Category::Tests,
    Category::Build,
    Category::Security,
    Category::History,
    Category::Runtime,
];

/// Every trigger, in [`Trigger`]'s order: badges, chips and the trigger lane.
pub const TRIGGERS: [Trigger; TRIGGER_COUNT] = [
    Trigger::Commit,
    Trigger::Push,
    Trigger::Ci,
    Trigger::Scheduled,
    Trigger::ByHand,
    Trigger::AgentsTold,
];

// A graph's geometry: fixed, so a node never moves between two renders.
/// The space around a graph's nodes.
pub const GRAPH_PAD: f32 = 8.;
/// The distance between one lane's left edge and the next's.
pub const LANE_STEP: f32 = 300.;
/// A node box's width.
pub const NODE_WIDTH: f32 = 232.;
/// A node box's height.
pub const NODE_HEIGHT: f32 = 34.;
/// The space between two nodes of one lane.
pub const ROW_STEP: f32 = 16.;
/// The distance between two nodes of one lane, top to top.
pub const ROW_PITCH: f32 = NODE_HEIGHT + ROW_STEP;

/// A count as a `u32`, saturating where there could never be that many.
pub fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

/// `count` and `noun`, with an `s` unless there is exactly one.
pub fn plural(count: u32, noun: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{s}")
}

/// The copy beside the filters: "3 of 11 checks".
pub fn filtered_line(matched: u32, total: u32) -> String {
    format!("{matched} of {}", plural(total, "check"))
}

/// A folder's last path component, or the whole path when it has none.
pub fn base_name(folder: &Path) -> String {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.display().to_string())
}

/// A column's heading, upper-cased.
pub fn category_title(category: Category) -> &'static str {
    match category {
        Category::Style => "STYLE",
        Category::Types => "TYPES",
        Category::Tests => "TESTS",
        Category::Build => "BUILD",
        Category::Security => "SECURITY",
        Category::History => "HISTORY",
        Category::Runtime => "RUNTIME",
    }
}

/// A category as a selector part: the heading, lower-cased.
pub fn category_id(category: Category) -> &'static str {
    match category {
        Category::Style => "style",
        Category::Types => "types",
        Category::Tests => "tests",
        Category::Build => "build",
        Category::Security => "security",
        Category::History => "history",
        Category::Runtime => "runtime",
    }
}

/// A trigger's name as prose, in a badge or a filter chip.
pub fn trigger_label(trigger: Trigger) -> &'static str {
    match trigger {
        Trigger::Commit => "commit",
        Trigger::Push => "push",
        Trigger::Ci => "ci",
        Trigger::Scheduled => "scheduled",
        Trigger::ByHand => "by hand",
        Trigger::AgentsTold => "agents",
    }
}

/// A trigger's name as a selector part: the label, without its space.
pub fn trigger_id(trigger: Trigger) -> &'static str {
    match trigger {
        Trigger::Commit => "commit",
        Trigger::Push => "push",
        Trigger::Ci => "ci",
        Trigger::Scheduled => "scheduled",
        Trigger::ByHand => "by-hand",
        Trigger::AgentsTold => "agents",
    }
}

/// A source's `file:line`, or just its file for a whole-file source.
pub fn source_line(source: &SourceRef) -> String {
    match source.line {
        Some(line) => format!("{}:{line}", source.file.display()),
        None => source.file.display().to_string(),
    }
}

/// What tells one check's view-local state apart from another's: the
/// repository it was scanned in and its command, never its name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct CheckKey {
    pub repo: PathBuf,
    pub command: String,
}

/// `check` as found in `repo`.
pub fn check_key(repo: &Path, check: &Check) -> CheckKey {
    CheckKey {
        repo: repo.to_path_buf(),
        command: check.command.clone(),
    }
}

/// A card's stable debug selector.
pub fn card_selector(key: &CheckKey) -> String {
    format!("check-card:{}|{}", key.repo.display(), key.command)
}

/// A check node's stable debug selector.
pub fn check_node_selector(key: &CheckKey) -> String {
    format!("graph-check:{}|{}", key.repo.display(), key.command)
}

/// A source node's stable debug selector: one node per file, not per line.
pub fn source_node_selector(repo: &Path, file: &Path) -> String {
    format!("graph-source:{}|{}", repo.display(), file.display())
}

/// A trigger node's stable debug selector.
pub fn trigger_node_selector(repo: &Path, trigger: Trigger) -> String {
    format!("graph-trigger:{}|{}", repo.display(), trigger_id(trigger))
}

/// A repository node's stable debug selector.
pub fn repository_node_selector(repo: &Path) -> String {
    format!("graph-repo:{}", repo.display())
}

/// A category node's stable debug selector.
pub fn category_node_selector(category: Category) -> String {
    format!("graph-category:{}", category_id(category))
}

/// A matrix cell's stable debug selector.
pub fn matrix_cell_selector(repo: &Path, category: Category) -> String {
    format!("cell:{}|{}", repo.display(), category_id(category))
}

// --- Filters ---------------------------------------------------------------

/// What the page keeps: a text query, the triggers to keep, and at most one
/// category. The query is trimmed and matched without case; several selected
/// triggers keep a check carrying any one of them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filters {
    pub query: String,
    pub triggers: BTreeSet<Trigger>,
    pub category: Option<Category>,
}

impl Filters {
    /// The query, trimmed and lower-cased: the text every match is against.
    pub fn text(&self) -> String {
        self.query.trim().to_lowercase()
    }

    /// Whether anything narrows the page at all.
    pub fn is_active(&self) -> bool {
        !self.text().is_empty() || !self.triggers.is_empty() || self.category.is_some()
    }

    /// Whether the text query keeps `folder`: it is empty, or the folder's
    /// path (its name included) contains it.
    pub fn keeps_repository(&self, folder: &Path) -> bool {
        let query = self.text();
        query.is_empty() || folder.display().to_string().to_lowercase().contains(&query)
    }

    /// Whether the text query names `folder` itself.
    pub fn names_repository(&self, folder: &Path) -> bool {
        !self.text().is_empty() && self.keeps_repository(folder)
    }

    /// Whether a text query is typed at all, so the matrix searches rather
    /// than keeping every row.
    pub fn has_query(&self) -> bool {
        !self.text().is_empty()
    }

    /// Whether every filter keeps `check` of `repo`. A repository the query
    /// names keeps all of its checks.
    pub fn keeps_check(&self, repo: &Path, check: &Check) -> bool {
        self.keeps_check_text(repo, check)
            && self
                .category
                .is_none_or(|category| check.category == category)
            && (self.triggers.is_empty()
                || self
                    .triggers
                    .iter()
                    .any(|trigger| check.triggers.contains(trigger)))
    }

    /// Whether the text query alone keeps `check`: the repository's path, the
    /// check's name, command or description, or a source's file.
    fn keeps_check_text(&self, repo: &Path, check: &Check) -> bool {
        let query = self.text();
        if query.is_empty() {
            return true;
        }
        contains_ignore_case(&repo.display().to_string(), &query)
            || contains_ignore_case(&check.name, &query)
            || contains_ignore_case(&check.command, &query)
            || contains_ignore_case(&check.what, &query)
            || check
                .sources
                .iter()
                .any(|source| contains_ignore_case(&source.file.display().to_string(), &query))
    }
}

/// Whether `haystack` holds `needle`, ignoring case: the one place that
/// folds it.
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(needle)
}

/// The checks of `board` the filters keep, in board order.
pub fn visible_checks<'a>(repo: &Path, board: &'a CheckBoard, filters: &Filters) -> Vec<&'a Check> {
    board
        .columns
        .iter()
        .flat_map(|(_, checks)| checks)
        .filter(|check| filters.keeps_check(repo, check))
        .collect()
}

/// The columns of `board` with the checks the filters keep, leaving out the
/// columns that end up empty.
pub fn visible_columns<'a>(
    repo: &Path,
    board: &'a CheckBoard,
    filters: &Filters,
) -> Vec<(Category, Vec<&'a Check>)> {
    board
        .columns
        .iter()
        .filter_map(|(category, checks)| {
            let checks: Vec<&Check> = checks
                .iter()
                .filter(|check| filters.keeps_check(repo, check))
                .collect();
            (!checks.is_empty()).then_some((*category, checks))
        })
        .collect()
}

/// How many checks the page's boards hold, before the filters.
pub fn total_checks(boards: &[FolderBoard]) -> u32 {
    count(
        boards
            .iter()
            .filter_map(|folder| folder.board.as_ref())
            .map(|board| board.summary.total)
            .map(|total| total as usize)
            .sum(),
    )
}

/// How many checks the filters keep.
pub fn matched_checks(boards: &[FolderBoard], filters: &Filters) -> u32 {
    count(
        boards
            .iter()
            .map(|folder| match &folder.board {
                Some(board) => visible_checks(&folder.folder, board, filters).len(),
                None => 0,
            })
            .sum(),
    )
}

/// How many checks of the page's boards sit in `category`, before the
/// filters.
pub fn category_total(boards: &[FolderBoard], category: Category) -> u32 {
    count(
        boards
            .iter()
            .filter_map(|folder| folder.board.as_ref())
            .flat_map(|board| board.columns.iter())
            .filter(|(column, _)| *column == category)
            .map(|(_, checks)| checks.len())
            .sum(),
    )
}

/// How many checks the text and category filters keep for each trigger, in
/// [`TRIGGERS`] order. The trigger chips count what is on offer under the
/// other filters, so selecting one chip never changes another's count.
pub fn trigger_counts(boards: &[FolderBoard], filters: &Filters) -> Vec<(Trigger, u32)> {
    let open = Filters {
        triggers: BTreeSet::new(),
        ..filters.clone()
    };
    let found: Vec<&Check> = boards
        .iter()
        .filter_map(|folder| {
            folder
                .board
                .as_ref()
                .map(|board| visible_checks(&folder.folder, board, &open))
        })
        .flatten()
        .collect();
    TRIGGERS
        .iter()
        .map(|trigger| {
            let carrying = found
                .iter()
                .filter(|check| check.triggers.contains(trigger))
                .count();
            (*trigger, count(carrying))
        })
        .collect()
}

/// Whether any repository on the page was scanned at all.
pub fn any_scanned(boards: &[FolderBoard]) -> bool {
    boards.iter().any(|folder| folder.board.is_some())
}

// --- The matrix ------------------------------------------------------------

/// What one repository has in one category.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MatrixCell {
    /// The repository has not been scanned yet, so nothing is known.
    NotScanned,
    /// Scanned, and the filters keep no check of this category.
    Absent,
    /// How many checks of this category the filters keep.
    Present(u32),
}

/// One repository's row of the matrix, and of the compact repository list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MatrixRow {
    pub repo: PathBuf,
    pub name: String,
    /// Whether the repository has been scanned yet.
    pub scanned: bool,
    /// One cell per category, in [`CATEGORIES`] order.
    pub cells: [MatrixCell; CATEGORY_COUNT],
    /// The checks the filters keep, and how many of those run in CI.
    pub matched: u32,
    pub ci: u32,
    /// Every check the repository runs, before the filters.
    pub total: u32,
}

impl MatrixRow {
    /// What the row has in `category`.
    pub fn cell(&self, category: Category) -> MatrixCell {
        // CATEGORIES holds every Category, so a cell always has an index.
        CATEGORIES
            .iter()
            .position(|candidate| *candidate == category)
            .map_or(MatrixCell::Absent, |index| self.cells[index])
    }
}

/// Every shown repository, one row each, in the project's folder order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Matrix {
    pub rows: Vec<MatrixRow>,
}

impl Matrix {
    /// How many of the kept checks `category` holds across every row.
    pub fn category_matched(&self, category: Category) -> u32 {
        count(
            self.rows
                .iter()
                .map(|row| match row.cell(category) {
                    MatrixCell::Present(n) => n as usize,
                    _ => 0,
                })
                .sum(),
        )
    }

    /// How many shown repositories keep at least one check in `category`.
    pub fn category_repositories(&self, category: Category) -> u32 {
        count(
            self.rows
                .iter()
                .filter(|row| matches!(row.cell(category), MatrixCell::Present(_)))
                .count(),
        )
    }
}

/// The matrix of `boards` under `filters`.
///
/// A repository is shown when the text query names it or when the filters
/// keep at least one of its checks; a scanned repository with nothing kept
/// would only say "absent" everywhere, which is the filter's doing. The
/// rows the filters cannot speak for stay: one that was never scanned, and
/// one that was scanned with no checks in it at all.
pub fn matrix(boards: &[FolderBoard], filters: &Filters) -> Matrix {
    let mut rows = Vec::new();
    for folder in boards {
        let named = filters.names_repository(&folder.folder);
        let mut cells = [MatrixCell::Absent; CATEGORY_COUNT];
        let (mut matched, mut ci, mut total) = (0u32, 0u32, 0u32);
        match &folder.board {
            None => cells = [MatrixCell::NotScanned; CATEGORY_COUNT],
            Some(board) => {
                total = board.summary.total;
                for check in visible_checks(&folder.folder, board, filters) {
                    matched += 1;
                    if check.triggers.contains(&Trigger::Ci) {
                        ci += 1;
                    }
                    if let Some(index) = CATEGORIES
                        .iter()
                        .position(|candidate| *candidate == check.category)
                    {
                        cells[index] = match cells[index] {
                            MatrixCell::Present(n) => MatrixCell::Present(n + 1),
                            _ => MatrixCell::Present(1),
                        };
                    }
                }
            }
        }
        let has_checks = folder
            .board
            .as_ref()
            .is_some_and(|board| board.summary.total > 0);
        // The trigger and category filters can only drop a repository whose
        // checks they exclude; one that was never scanned or that was
        // scanned with nothing in it stays. The text query is a search, so
        // it also drops the rows it does not name.
        let query_drops = filters.has_query() && !named && matched == 0;
        if query_drops || (has_checks && matched == 0) {
            continue;
        }
        rows.push(MatrixRow {
            repo: folder.folder.clone(),
            name: base_name(&folder.folder),
            scanned: folder.board.is_some(),
            cells,
            matched,
            ci,
            total,
        });
    }
    Matrix { rows }
}

// --- Graph geometry --------------------------------------------------------

/// A point a painted edge runs between.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GraphPoint {
    pub x: f32,
    pub y: f32,
}

/// The cubic curve an edge is drawn as: it leaves `start` and enters `end`
/// horizontally, so edges fanning out of one node read as a bundle rather
/// than as straight lines crossing at sharp angles.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeCurve {
    pub start: GraphPoint,
    pub control_a: GraphPoint,
    pub control_b: GraphPoint,
    pub end: GraphPoint,
}

/// The curve from `from` to `to`, its control points half way across.
pub fn edge_curve(from: GraphPoint, to: GraphPoint) -> EdgeCurve {
    let bend = (to.x - from.x) / 2.;
    EdgeCurve {
        start: from,
        control_a: GraphPoint {
            x: from.x + bend,
            y: from.y,
        },
        control_b: GraphPoint {
            x: to.x - bend,
            y: to.y,
        },
        end: to,
    }
}

/// A node's fixed box on the page.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NodeArea {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl NodeArea {
    /// The middle of the box's left edge: where an edge into it ends.
    pub fn left_middle(&self) -> GraphPoint {
        GraphPoint {
            x: self.x,
            y: self.y + self.height / 2.,
        }
    }

    /// The middle of the box's right edge: where an edge out of it starts.
    pub fn right_middle(&self) -> GraphPoint {
        GraphPoint {
            x: self.x + self.width,
            y: self.y + self.height / 2.,
        }
    }
}

/// The box of row `row` in lane `lane`.
fn lane_area(lane: usize, row: usize) -> NodeArea {
    NodeArea {
        x: GRAPH_PAD + lane as f32 * LANE_STEP,
        y: GRAPH_PAD + row as f32 * ROW_PITCH,
        width: NODE_WIDTH,
        height: NODE_HEIGHT,
    }
}

/// The size of a graph of `lanes` lanes, the tallest holding `rows` nodes.
fn graph_size(lanes: usize, rows: usize) -> (f32, f32) {
    let lanes = lanes.saturating_sub(1) as f32;
    let width = GRAPH_PAD * 2. + lanes * LANE_STEP + NODE_WIDTH;
    let height = if rows == 0 {
        0.
    } else {
        GRAPH_PAD * 2. + (rows - 1) as f32 * ROW_PITCH + NODE_HEIGHT
    };
    (width, height)
}

// --- The overview graph ----------------------------------------------------

/// What an overview node stands for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum OverviewNodeId {
    Repository(PathBuf),
    Category(Category),
}

/// One repository or category in the overview graph.
#[derive(Debug, Clone, PartialEq)]
pub struct OverviewNode {
    pub id: OverviewNodeId,
    pub label: String,
    /// A second line: what the node holds, or why it holds nothing.
    pub caption: String,
    pub area: NodeArea,
}

/// One repository-to-category edge, with the checks behind it.
#[derive(Debug, Clone, PartialEq)]
pub struct OverviewEdge {
    pub repository: PathBuf,
    pub category: Category,
    pub count: u32,
    pub from: GraphPoint,
    pub to: GraphPoint,
}

impl OverviewEdge {
    /// Whether the edge lights up: it belongs to the selected repository or
    /// leads to the selected category.
    pub fn lit(&self, repository: Option<&Path>, category: Option<Category>) -> bool {
        repository.is_some_and(|repo| self.repository == repo) || category == Some(self.category)
    }
}

/// The repositories on the left, the categories they use on the right, and
/// one edge per category a repository has checks in.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct OverviewGraph {
    pub nodes: Vec<OverviewNode>,
    pub edges: Vec<OverviewEdge>,
    pub width: f32,
    pub height: f32,
}

/// The overview graph of `matrix`: the same rows the table shows, so the two
/// views can never disagree.
pub fn overview_graph(matrix: &Matrix) -> OverviewGraph {
    let categories: Vec<Category> = CATEGORIES
        .iter()
        .copied()
        .filter(|category| matrix.category_matched(*category) > 0)
        .collect();
    let mut nodes = Vec::new();
    for (row, entry) in matrix.rows.iter().enumerate() {
        nodes.push(OverviewNode {
            id: OverviewNodeId::Repository(entry.repo.clone()),
            label: entry.name.clone(),
            caption: repository_caption(entry),
            area: lane_area(0, row),
        });
    }
    let mut edges = Vec::new();
    for (index, category) in categories.iter().enumerate() {
        nodes.push(OverviewNode {
            id: OverviewNodeId::Category(*category),
            label: category_title(*category).to_string(),
            caption: plural(matrix.category_matched(*category), "check"),
            area: lane_area(1, index),
        });
        for entry in &matrix.rows {
            let MatrixCell::Present(count) = entry.cell(*category) else {
                continue;
            };
            let (Some(from), Some(to)) = (
                find_node(&nodes, &OverviewNodeId::Repository(entry.repo.clone())),
                find_node(&nodes, &OverviewNodeId::Category(*category)),
            ) else {
                continue;
            };
            edges.push(OverviewEdge {
                repository: entry.repo.clone(),
                category: *category,
                count,
                from: from.area.right_middle(),
                to: to.area.left_middle(),
            });
        }
    }
    let rows = matrix.rows.len().max(categories.len());
    let (width, height) = graph_size(2, rows);
    OverviewGraph {
        nodes,
        edges,
        width,
        height,
    }
}

/// What a repository's node and row say it holds, or why it holds nothing.
pub fn repository_caption(row: &MatrixRow) -> String {
    if !row.scanned {
        return "not scanned yet".to_string();
    }
    if row.matched == 0 {
        return if row.total == 0 {
            "no checks discovered".to_string()
        } else {
            "no checks match".to_string()
        };
    }
    let mut caption = plural(row.matched, "check");
    if row.ci > 0 {
        caption.push_str(&format!(" · {} in CI", row.ci));
    }
    caption
}

fn find_node<'a>(nodes: &'a [OverviewNode], id: &OverviewNodeId) -> Option<&'a OverviewNode> {
    nodes.iter().find(|node| &node.id == id)
}

// --- One repository's graph ------------------------------------------------

/// What a repository graph's node stands for.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum RepoNodeId {
    /// A file the checks were seen in, one node per file, not per line.
    Source(PathBuf),
    Check(CheckKey),
    Trigger(Trigger),
}

/// One source file, check or trigger in the repository graph.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoNode {
    pub id: RepoNodeId,
    pub label: String,
    /// A second line: a source's folder and checks, or a check's command.
    pub caption: String,
    /// What hovering the node says in full: a source's whole path.
    pub tooltip: String,
    pub area: NodeArea,
}

/// One edge of a repository graph, from a source to a check or a check to a
/// trigger.
#[derive(Debug, Clone, PartialEq)]
pub struct RepoEdge {
    pub from: RepoNodeId,
    pub to: RepoNodeId,
    pub from_point: GraphPoint,
    pub to_point: GraphPoint,
}

/// Three lanes: the source files on the left, the checks in the middle and
/// the triggers they carry on the right.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RepoGraph {
    pub repo: PathBuf,
    pub nodes: Vec<RepoNode>,
    pub edges: Vec<RepoEdge>,
    pub width: f32,
    pub height: f32,
}

impl RepoGraph {
    /// Which edges light up when `focus` is selected, one flag per edge in
    /// `self.edges`' order. A check lights its own edges. A source file or a
    /// trigger lights the checks it connects to and every edge of those
    /// checks, so the whole path from file to trigger shows.
    pub fn lit_edges(&self, focus: &RepoNodeId) -> Vec<bool> {
        let mut checks: BTreeSet<&RepoNodeId> = BTreeSet::new();
        if matches!(focus, RepoNodeId::Check(_)) {
            checks.insert(focus);
        }
        for edge in &self.edges {
            if &edge.from == focus && matches!(edge.to, RepoNodeId::Check(_)) {
                checks.insert(&edge.to);
            }
            if &edge.to == focus && matches!(edge.from, RepoNodeId::Check(_)) {
                checks.insert(&edge.from);
            }
        }
        self.edges
            .iter()
            .map(|edge| {
                &edge.from == focus
                    || &edge.to == focus
                    || checks.contains(&edge.from)
                    || checks.contains(&edge.to)
            })
            .collect()
    }

    /// The nodes a selection of `focus` keeps lit: `focus` and both ends of
    /// every edge [`RepoGraph::lit_edges`] lights.
    pub fn lit_nodes(&self, focus: &RepoNodeId) -> BTreeSet<RepoNodeId> {
        let mut nodes = BTreeSet::from([focus.clone()]);
        for (edge, lit) in self.edges.iter().zip(self.lit_edges(focus)) {
            if lit {
                nodes.insert(edge.from.clone());
                nodes.insert(edge.to.clone());
            }
        }
        nodes
    }

    /// Whether `id` is `check` itself or directly connected to it: one of its
    /// source files or one of its triggers. This is selection highlight, not
    /// a claim about how checks depend on each other.
    pub fn touches(&self, id: &RepoNodeId, check: &CheckKey) -> bool {
        let target = RepoNodeId::Check(check.clone());
        if *id == target {
            return true;
        }
        self.edges.iter().any(|edge| {
            (&edge.from == id && edge.to == target) || (&edge.to == id && edge.from == target)
        })
    }
}

/// The graph of `repo`'s checks the filters keep: one source node per file,
/// one check node per kept check, one trigger node per trigger a kept check
/// carries, and an edge from each file to each of its checks and from each
/// check to each of its triggers.
pub fn check_graph(repo: &Path, board: &CheckBoard, filters: &Filters) -> RepoGraph {
    let checks = visible_checks(repo, board, filters);
    let mut files: BTreeMap<PathBuf, Vec<usize>> = BTreeMap::new();
    for (index, check) in checks.iter().enumerate() {
        for source in &check.sources {
            let seen = files.entry(source.file.clone()).or_default();
            // One edge per file and check, however many of the file's lines
            // the check was found on: the graph counts checks, not sightings.
            if seen.last() != Some(&index) {
                seen.push(index);
            }
        }
    }
    let triggers: Vec<Trigger> = TRIGGERS
        .iter()
        .copied()
        .filter(|trigger| checks.iter().any(|check| check.triggers.contains(trigger)))
        .collect();
    let files = source_order(files);
    let mut nodes = Vec::new();
    for (row, (file, indexes)) in files.iter().enumerate() {
        nodes.push(RepoNode {
            id: RepoNodeId::Source(file.clone()),
            label: base_name(file),
            caption: source_caption(file, count(indexes.len())),
            tooltip: file.display().to_string(),
            area: lane_area(0, row),
        });
    }
    for (index, check) in checks.iter().enumerate() {
        nodes.push(RepoNode {
            id: RepoNodeId::Check(check_key(repo, check)),
            label: check.name.clone(),
            caption: check.command.clone(),
            tooltip: check.name.clone(),
            area: lane_area(1, index),
        });
    }
    for (index, trigger) in triggers.iter().enumerate() {
        nodes.push(RepoNode {
            id: RepoNodeId::Trigger(*trigger),
            label: trigger_label(*trigger).to_string(),
            caption: String::new(),
            tooltip: trigger_label(*trigger).to_string(),
            area: lane_area(2, index),
        });
    }
    let mut edges = Vec::new();
    for (row, (file, indexes)) in files.iter().enumerate() {
        let from = lane_area(0, row).right_middle();
        for index in indexes {
            edges.push(RepoEdge {
                from: RepoNodeId::Source(file.clone()),
                to: RepoNodeId::Check(check_key(repo, checks[*index])),
                from_point: from,
                to_point: lane_area(1, *index).left_middle(),
            });
        }
    }
    for (index, check) in checks.iter().enumerate() {
        let from = lane_area(1, index).right_middle();
        for (trigger_index, trigger) in triggers.iter().enumerate() {
            if check.triggers.contains(trigger) {
                edges.push(RepoEdge {
                    from: RepoNodeId::Check(check_key(repo, check)),
                    to: RepoNodeId::Trigger(*trigger),
                    from_point: from,
                    to_point: lane_area(2, trigger_index).left_middle(),
                });
            }
        }
    }
    let rows = files.len().max(checks.len()).max(triggers.len());
    let (width, height) = graph_size(3, rows);
    RepoGraph {
        repo: repo.to_path_buf(),
        nodes,
        edges,
        width,
        height,
    }
}

/// The source files in the order that crosses the fewest edges: each file
/// sits by the mean row of the checks found in it, so a file's edges run
/// mostly level into the check lane. Ties keep the path order, so the same
/// board always lays out the same way.
fn source_order(files: BTreeMap<PathBuf, Vec<usize>>) -> Vec<(PathBuf, Vec<usize>)> {
    let mut ordered: Vec<(PathBuf, Vec<usize>)> = files.into_iter().collect();
    // The path order is already there; a stable sort keeps it for ties.
    ordered.sort_by(|(_, a), (_, b)| mean_row(a).total_cmp(&mean_row(b)));
    ordered
}

/// The mean of `rows`, or zero for none.
fn mean_row(rows: &[usize]) -> f32 {
    if rows.is_empty() {
        return 0.;
    }
    rows.iter().sum::<usize>() as f32 / rows.len() as f32
}

/// A source node's second line: the folder the file is in, then how many
/// checks were found in it. The node's label is the file's own name, so a
/// narrow box cuts the folder rather than the name.
pub fn source_caption(file: &Path, checks: u32) -> String {
    let checks = plural(checks, "check");
    match file.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        Some(dir) => format!("{} · {checks}", dir.display()),
        None => checks,
    }
}

// --- Details ---------------------------------------------------------------

/// One line of a detail's list, with a quieter second line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailItem {
    pub text: String,
    pub note: String,
}

/// What the detail panel says about the selected node, cell or row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Detail {
    /// What kind of thing is selected, upper-cased.
    pub kind: &'static str,
    pub title: String,
    /// A quieter line under the title, empty when there is none.
    pub subtitle: String,
    /// Labelled facts, in display order.
    pub facts: Vec<(&'static str, String)>,
    /// What the selection connects to or holds.
    pub items: Vec<DetailItem>,
}

/// A check's details: its command, what it does, its triggers and every
/// source it was seen in.
pub fn check_detail(check: &Check) -> Detail {
    Detail {
        kind: "CHECK",
        title: check.name.clone(),
        subtitle: check.command.clone(),
        facts: vec![
            ("category", category_title(check.category).to_string()),
            (
                "triggers",
                check
                    .triggers
                    .iter()
                    .map(|trigger| trigger_label(*trigger))
                    .collect::<Vec<_>>()
                    .join(", "),
            ),
            ("what", check.what.clone()),
        ],
        items: check
            .sources
            .iter()
            .map(|source| DetailItem {
                text: source_line(source),
                note: source.note.clone().unwrap_or_default(),
            })
            .collect(),
    }
}

/// A source file's details: the checks that were seen in it.
pub fn source_detail(file: &Path, checks: &[&Check]) -> Detail {
    let connected: Vec<&Check> = checks
        .iter()
        .copied()
        .filter(|check| check.sources.iter().any(|source| source.file == file))
        .collect();
    Detail {
        kind: "SOURCE",
        title: file.display().to_string(),
        subtitle: String::new(),
        facts: vec![(
            "checks",
            filtered_line(count(connected.len()), count(checks.len())),
        )],
        items: connected
            .iter()
            .map(|check| DetailItem {
                text: check.name.clone(),
                note: check.command.clone(),
            })
            .collect(),
    }
}

/// A trigger's details: the checks that carry it.
pub fn trigger_detail(trigger: Trigger, checks: &[&Check]) -> Detail {
    let connected: Vec<&Check> = checks
        .iter()
        .copied()
        .filter(|check| check.triggers.contains(&trigger))
        .collect();
    Detail {
        kind: "TRIGGER",
        title: trigger_label(trigger).to_string(),
        subtitle: String::new(),
        facts: vec![(
            "checks",
            filtered_line(count(connected.len()), count(checks.len())),
        )],
        items: connected
            .iter()
            .map(|check| DetailItem {
                text: check.name.clone(),
                note: check.command.clone(),
            })
            .collect(),
    }
}

/// A category's details: how many checks the filters keep in it, out of how
/// many the page has, and in how many repositories.
pub fn category_detail(category: Category, matched: u32, total: u32, repos: u32) -> Detail {
    Detail {
        kind: "CATEGORY",
        title: category_title(category).to_string(),
        subtitle: String::new(),
        facts: vec![
            ("checks", filtered_line(matched, total)),
            (
                "repositories",
                if repos == 1 {
                    "1 repository".to_string()
                } else {
                    format!("{repos} repositories")
                },
            ),
        ],
        items: Vec::new(),
    }
}

/// A repository's details: its state and what it holds per category.
pub fn repository_detail(row: &MatrixRow) -> Detail {
    let mut facts = vec![(
        "state",
        if row.scanned {
            "scanned".to_string()
        } else {
            "not scanned yet".to_string()
        },
    )];
    if row.scanned {
        facts.push((
            "checks",
            if row.total == 0 {
                "none discovered".to_string()
            } else {
                filtered_line(row.matched, row.total)
            },
        ));
        facts.push(("in ci", row.ci.to_string()));
    }
    let items = CATEGORIES
        .iter()
        .filter_map(|category| match row.cell(*category) {
            MatrixCell::Present(n) => Some(DetailItem {
                text: category_title(*category).to_string(),
                note: plural(n, "check"),
            }),
            MatrixCell::NotScanned | MatrixCell::Absent => None,
        })
        .collect();
    Detail {
        kind: "REPOSITORY",
        title: row.name.clone(),
        subtitle: row.repo.display().to_string(),
        facts,
        items,
    }
}

#[cfg(test)]
mod tests {
    use panoptes_core::model::{BoardSummary, Trigger};

    use super::*;
    use crate::fixtures::{PANOPTES, PROTOTYPES, panoptes_board};

    fn folder(path: &str, board: Option<CheckBoard>) -> FolderBoard {
        FolderBoard {
            folder: PathBuf::from(path),
            board,
        }
    }

    fn panoptes() -> FolderBoard {
        folder(PANOPTES, Some(panoptes_board()))
    }

    /// A scanned repository whose only checks are in [`Category::Style`].
    fn style_only(repo: &str) -> FolderBoard {
        let board = panoptes_board();
        let checks: Vec<Check> = board
            .columns
            .iter()
            .filter(|(category, _)| *category == Category::Style)
            .flat_map(|(_, checks)| checks.clone())
            .collect();
        let summary = BoardSummary {
            total: count(checks.len()),
            push_and_ci: count(
                checks
                    .iter()
                    .filter(|check| check.triggers.contains(&Trigger::Ci))
                    .count(),
            ),
            by_hand_only: 0,
        };
        folder(
            repo,
            Some(CheckBoard {
                repo: PathBuf::from(repo),
                summary,
                columns: vec![(Category::Style, checks)],
                scanned: board.scanned,
            }),
        )
    }

    fn empty_board(repo: &str) -> CheckBoard {
        CheckBoard {
            repo: PathBuf::from(repo),
            columns: Vec::new(),
            summary: BoardSummary::default(),
            scanned: vec![PathBuf::from("README.md")],
        }
    }

    fn all() -> Filters {
        Filters::default()
    }

    fn checks(boards: &[FolderBoard]) -> Vec<&Check> {
        boards
            .iter()
            .filter_map(|folder| folder.board.as_ref())
            .flat_map(|board| board.columns.iter())
            .flat_map(|(_, checks)| checks.iter())
            .collect()
    }

    fn named<'a>(boards: &'a [FolderBoard], name: &str) -> &'a Check {
        checks(boards)
            .into_iter()
            .find(|check| check.name == name)
            .expect(name)
    }

    #[::core::prelude::v1::test]
    fn source_files_sit_by_their_checks_and_ties_keep_the_path_order() {
        let files: BTreeMap<PathBuf, Vec<usize>> = [
            (PathBuf::from("a.sh"), vec![8, 9]),
            (PathBuf::from("b.sh"), vec![0, 1]),
            (PathBuf::from("c.sh"), vec![4]),
            (PathBuf::from("d.sh"), vec![4]),
        ]
        .into();
        let order: Vec<PathBuf> = source_order(files).into_iter().map(|(f, _)| f).collect();
        assert_eq!(order, ["b.sh", "c.sh", "d.sh", "a.sh"].map(PathBuf::from));
    }

    #[::core::prelude::v1::test]
    fn a_source_is_labelled_by_its_name_and_captioned_by_its_folder() {
        assert_eq!(
            source_caption(Path::new(".github/workflows/ci.yml"), 3),
            ".github/workflows · 3 checks"
        );
        assert_eq!(source_caption(Path::new("Makefile"), 1), "1 check");
    }

    #[::core::prelude::v1::test]
    fn an_edge_curve_leaves_and_enters_horizontally() {
        let from = GraphPoint { x: 240., y: 25. };
        let to = GraphPoint { x: 308., y: 75. };
        let curve = edge_curve(from, to);
        assert_eq!((curve.start, curve.end), (from, to));
        assert_eq!(curve.control_a.y, from.y);
        assert_eq!(curve.control_b.y, to.y);
        assert_eq!(curve.control_a.x, 274.);
        assert_eq!(curve.control_b.x, 274.);
    }

    #[::core::prelude::v1::test]
    fn categories_and_triggers_keep_the_contracts_order() {
        let mut sorted = CATEGORIES.to_vec();
        sorted.sort();
        assert_eq!(CATEGORIES.to_vec(), sorted);
        assert_eq!(CATEGORIES.len(), CATEGORY_COUNT);
        let mut triggers = TRIGGERS.to_vec();
        triggers.sort();
        assert_eq!(TRIGGERS.to_vec(), triggers);
        assert_eq!(TRIGGERS.len(), TRIGGER_COUNT);
        assert_eq!(category_title(Category::Runtime), "RUNTIME");
        assert_eq!(category_id(Category::Runtime), "runtime");
        assert_eq!(trigger_id(Trigger::ByHand), "by-hand");
    }

    #[::core::prelude::v1::test]
    fn the_text_query_matches_repositories_checks_and_sources() {
        let boards = vec![panoptes()];
        let repo = Path::new(PANOPTES);
        let rustfmt = named(&boards, "rustfmt");
        assert!(all().keeps_check(repo, rustfmt));
        let by_repo = Filters {
            query: "PANOPTES".into(),
            ..all()
        };
        assert!(by_repo.keeps_repository(repo));
        assert!(
            by_repo.keeps_check(repo, rustfmt),
            "the path names the repo"
        );
        let by_name = Filters {
            query: "rustfmt".into(),
            ..all()
        };
        assert!(by_name.keeps_check(repo, rustfmt));
        assert!(!by_name.keeps_check(repo, named(&boards, "smoke")));
        let by_command = Filters {
            query: "cargo fmt".into(),
            ..all()
        };
        assert!(by_command.keeps_check(repo, rustfmt));
        let by_what = Filters {
            query: "warnings".into(),
            ..all()
        };
        assert!(by_what.keeps_check(repo, named(&boards, "clippy")));
        let by_source = Filters {
            query: "scripts/check.sh".into(),
            ..all()
        };
        assert!(by_source.keeps_check(repo, rustfmt));
        assert!(!by_source.keeps_check(repo, named(&boards, "smoke")));
    }

    #[::core::prelude::v1::test]
    fn the_filters_narrow_by_category_and_trigger_together() {
        let boards = vec![panoptes()];
        let repo = Path::new(PANOPTES);
        let tests_only = Filters {
            category: Some(Category::Tests),
            ..all()
        };
        let kept: Vec<&str> = visible_checks(repo, boards[0].board.as_ref().unwrap(), &tests_only)
            .iter()
            .map(|check| check.name.as_str())
            .collect();
        assert!(!kept.is_empty());
        assert!(
            kept.iter()
                .all(|name| named(&boards, name).category == Category::Tests)
        );
        let committed_secrets = Filters {
            category: Some(Category::Security),
            triggers: [Trigger::Commit].into(),
            ..all()
        };
        let both = visible_checks(repo, boards[0].board.as_ref().unwrap(), &committed_secrets);
        assert_eq!(
            both.iter()
                .map(|check| check.name.as_str())
                .collect::<Vec<_>>(),
            ["gitleaks"]
        );
        assert!(!all().is_active());
        assert!(committed_secrets.is_active());
        assert!(
            !Filters {
                query: "  ".into(),
                ..all()
            }
            .is_active()
        );
    }

    #[::core::prelude::v1::test]
    fn the_counts_are_of_the_page_and_of_what_the_filters_keep() {
        let boards = vec![panoptes(), folder(PROTOTYPES, None)];
        assert_eq!(total_checks(&boards), 11);
        assert_eq!(matched_checks(&boards, &all()), 11);
        let one = Filters {
            query: "rustfmt".into(),
            ..all()
        };
        assert_eq!(matched_checks(&boards, &one), 1);
        assert_eq!(filtered_line(1, 11), "1 of 11 checks");
        assert_eq!(category_total(&boards, Category::Tests), 4);
        assert_eq!(category_total(&boards, Category::Types), 0);
        assert!(any_scanned(&boards));
        assert!(!any_scanned(&[folder(PROTOTYPES, None)]));
    }

    #[::core::prelude::v1::test]
    fn the_matrix_has_a_row_per_repository_and_a_cell_per_category() {
        let boards = vec![panoptes(), folder(PROTOTYPES, None)];
        let matrix = matrix(&boards, &all());
        assert_eq!(matrix.rows.len(), 2);
        let first = &matrix.rows[0];
        assert_eq!(first.name, "panoptes");
        assert!(first.scanned);
        assert_eq!((first.matched, first.total, first.ci), (11, 11, 8));
        let cells: Vec<MatrixCell> = CATEGORIES.iter().map(|c| first.cell(*c)).collect();
        assert_eq!(
            cells,
            [
                MatrixCell::Present(3),
                MatrixCell::Absent,
                MatrixCell::Present(4),
                MatrixCell::Absent,
                MatrixCell::Present(2),
                MatrixCell::Present(1),
                MatrixCell::Present(1),
            ]
        );
        let unscanned = &matrix.rows[1];
        assert!(!unscanned.scanned);
        assert_eq!(unscanned.total, 0);
        assert!(
            CATEGORIES
                .iter()
                .all(|c| unscanned.cell(*c) == MatrixCell::NotScanned)
        );
        assert_eq!(matrix.category_matched(Category::Tests), 4);
        assert_eq!(matrix.category_repositories(Category::Types), 0);
        assert_eq!(matrix.category_repositories(Category::Style), 1);
        assert_eq!(matrix.category_matched(Category::Style), 3);
    }

    #[::core::prelude::v1::test]
    fn a_scanned_empty_repository_is_absent_not_unscanned() {
        let boards = vec![folder(PANOPTES, Some(empty_board(PANOPTES)))];
        let matrix = matrix(&boards, &all());
        assert_eq!(matrix.rows.len(), 1);
        let row = &matrix.rows[0];
        assert!(row.scanned);
        assert_eq!(row.total, 0);
        assert!(
            CATEGORIES
                .iter()
                .all(|c| row.cell(*c) == MatrixCell::Absent)
        );
        assert_eq!(repository_detail(row).facts[0].1, "scanned");
    }

    #[::core::prelude::v1::test]
    fn the_matrix_drops_repositories_the_filters_keep_nothing_of() {
        let boards = vec![panoptes(), folder(PROTOTYPES, None)];
        let named = Filters {
            query: "prototypes".into(),
            ..all()
        };
        let rows = matrix(&boards, &named).rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].name, "brenock.one.prototypes");
        let by_category = Filters {
            category: Some(Category::Tests),
            ..all()
        };
        let rows = matrix(&boards, &by_category).rows;
        assert_eq!(rows.len(), 2, "an unscanned repository is never dropped");
        assert!(!rows[1].scanned);
        assert_eq!(rows[0].matched, 4);
        assert_eq!(rows[1].matched, 0);
    }

    #[::core::prelude::v1::test]
    fn trigger_and_category_filters_drop_scanned_repositories_with_nothing_kept() {
        let boards = vec![
            panoptes(),
            style_only("/repo/style-only"),
            folder(PROTOTYPES, None),
        ];
        let tests = Filters {
            category: Some(Category::Tests),
            ..all()
        };
        let rows = matrix(&boards, &tests).rows;
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(
            names,
            ["panoptes", "brenock.one.prototypes"],
            "the repository with no test check goes, the unscanned one stays"
        );

        let committed = Filters {
            triggers: [Trigger::Commit].into(),
            ..all()
        };
        let rows = matrix(&boards, &committed).rows;
        let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
        assert_eq!(names, ["panoptes", "brenock.one.prototypes"]);

        let scheduled = Filters {
            triggers: [Trigger::Scheduled].into(),
            ..all()
        };
        let rows = matrix(&boards, &scheduled).rows;
        assert_eq!(
            rows.iter().map(|row| row.name.as_str()).collect::<Vec<_>>(),
            ["panoptes", "brenock.one.prototypes"],
            "the style-only repository carries no scheduled check"
        );
    }

    #[::core::prelude::v1::test]
    fn a_scanned_empty_repository_survives_a_filter_that_keeps_no_check() {
        let boards = vec![
            folder(PANOPTES, Some(empty_board(PANOPTES))),
            style_only("/repo/style-only"),
        ];
        let tests = Filters {
            category: Some(Category::Tests),
            ..all()
        };
        let rows = matrix(&boards, &tests).rows;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].repo, PathBuf::from(PANOPTES));
        assert!(rows[0].scanned);
        assert_eq!(rows[0].total, 0);
    }

    #[::core::prelude::v1::test]
    fn only_the_text_query_drops_a_row_for_its_name() {
        let boards = vec![
            panoptes(),
            folder("/repo/empty", Some(empty_board("/repo/empty"))),
            folder(PROTOTYPES, None),
        ];
        let tests = Filters {
            category: Some(Category::Tests),
            ..all()
        };
        assert_eq!(
            matrix(&boards, &tests).rows.len(),
            3,
            "a trigger or category filter keeps the unscanned and the empty rows"
        );
        let nothing = Filters {
            query: "nothing matches this".into(),
            ..all()
        };
        assert!(
            matrix(&boards, &nothing).rows.is_empty(),
            "the text query searches, so it drops every row it does not name"
        );
    }

    #[::core::prelude::v1::test]
    fn the_overview_graph_links_each_repository_to_its_categories() {
        let boards = vec![panoptes(), folder(PROTOTYPES, None)];
        let graph = overview_graph(&matrix(&boards, &all()));
        let labels: Vec<&str> = graph.nodes.iter().map(|n| n.label.as_str()).collect();
        assert_eq!(
            labels,
            [
                "panoptes",
                "brenock.one.prototypes",
                "STYLE",
                "TESTS",
                "SECURITY",
                "HISTORY",
                "RUNTIME",
            ]
        );
        assert_eq!(graph.nodes[0].caption, "11 checks · 8 in CI");
        assert_eq!(graph.nodes[1].caption, "not scanned yet");
        assert_eq!(graph.edges.len(), 5);
        let links: Vec<(Category, u32)> = graph
            .edges
            .iter()
            .map(|edge| (edge.category, edge.count))
            .collect();
        assert_eq!(
            links,
            [
                (Category::Style, 3),
                (Category::Tests, 4),
                (Category::Security, 2),
                (Category::History, 1),
                (Category::Runtime, 1),
            ]
        );
        assert!(
            graph
                .edges
                .iter()
                .all(|edge| edge.repository == Path::new(PANOPTES))
        );
        let categories = 5;
        let width = GRAPH_PAD * 2. + LANE_STEP + NODE_WIDTH;
        let height = GRAPH_PAD * 2. + (categories - 1) as f32 * ROW_PITCH + NODE_HEIGHT;
        assert_eq!((graph.width, graph.height), (width, height));
        for node in &graph.nodes {
            assert!(node.area.x < graph.width && node.area.y < graph.height);
        }
    }

    #[::core::prelude::v1::test]
    fn the_overview_graph_is_the_same_for_the_same_page() {
        let boards = [panoptes()];
        let once = overview_graph(&matrix(&boards, &all()));
        let twice = overview_graph(&matrix(&boards, &all()));
        assert_eq!(once, twice);
        assert_eq!(
            once.edges[0].from,
            once.nodes[0].area.right_middle(),
            "an edge starts at its repository's right edge"
        );
    }

    #[::core::prelude::v1::test]
    fn the_repository_graph_lanes_sources_checks_and_triggers() {
        let boards = [panoptes()];
        let board = boards[0].board.as_ref().unwrap();
        let graph = check_graph(Path::new(PANOPTES), board, &all());
        let sources: Vec<&str> = graph
            .nodes
            .iter()
            .filter_map(|node| match &node.id {
                RepoNodeId::Source(file) => Some(file.to_str().unwrap()),
                _ => None,
            })
            .collect();
        let mut unique = sources.clone();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), sources.len(), "one node per file");
        assert_eq!(sources.len(), 5);
        assert!(sources.contains(&"scripts/check.sh"));
        let labels: Vec<&str> = graph
            .nodes
            .iter()
            .filter(|node| matches!(node.id, RepoNodeId::Check(_)))
            .map(|node| node.label.as_str())
            .collect();
        assert_eq!(labels.len(), 11);
        let triggers: Vec<&str> = graph
            .nodes
            .iter()
            .filter_map(|node| match node.id {
                RepoNodeId::Trigger(trigger) => Some(trigger_label(trigger)),
                _ => None,
            })
            .collect();
        assert_eq!(
            triggers,
            ["commit", "push", "ci", "scheduled", "by hand", "agents"]
        );
        assert_eq!(
            graph.nodes[0].area.x, GRAPH_PAD,
            "sources sit in the first lane"
        );
        let check_x = GRAPH_PAD + LANE_STEP;
        let trigger_x = GRAPH_PAD + LANE_STEP * 2.;
        assert!(
            graph
                .nodes
                .iter()
                .filter(|n| matches!(n.id, RepoNodeId::Check(_)))
                .all(|n| n.area.x == check_x)
        );
        assert!(
            graph
                .nodes
                .iter()
                .filter(|n| matches!(n.id, RepoNodeId::Trigger(_)))
                .all(|n| n.area.x == trigger_x)
        );
    }

    #[::core::prelude::v1::test]
    fn a_selected_repository_or_category_lights_its_overview_edges() {
        let boards = vec![panoptes(), folder(PROTOTYPES, None)];
        let graph = overview_graph(&matrix(&boards, &all()));
        let edge = &graph.edges[0];
        assert!(edge.lit(Some(edge.repository.as_path()), None));
        assert!(edge.lit(None, Some(edge.category)));
        assert!(!edge.lit(Some(Path::new("/elsewhere")), None));
        assert!(!edge.lit(None, None));
    }

    #[::core::prelude::v1::test]
    fn a_selected_check_lights_only_its_own_edges() {
        let boards = [panoptes()];
        let graph = check_graph(
            Path::new(PANOPTES),
            boards[0].board.as_ref().unwrap(),
            &all(),
        );
        let check = graph
            .nodes
            .iter()
            .find(|node| matches!(node.id, RepoNodeId::Check(_)))
            .unwrap()
            .id
            .clone();
        let lit = graph.lit_edges(&check);
        assert!(lit.iter().any(|&l| l));
        for (edge, lit) in graph.edges.iter().zip(lit) {
            assert_eq!(lit, edge.from == check || edge.to == check);
        }
    }

    #[::core::prelude::v1::test]
    fn a_selected_source_or_trigger_lights_the_path_through_its_checks() {
        let boards = [panoptes()];
        let graph = check_graph(
            Path::new(PANOPTES),
            boards[0].board.as_ref().unwrap(),
            &all(),
        );
        for focus in graph
            .nodes
            .iter()
            .map(|node| &node.id)
            .filter(|id| !matches!(id, RepoNodeId::Check(_)))
        {
            let lit = graph.lit_edges(focus);
            let nodes = graph.lit_nodes(focus);
            // Every edge that touches the focus is lit.
            for (edge, &l) in graph.edges.iter().zip(&lit) {
                if &edge.from == focus || &edge.to == focus {
                    assert!(l, "an edge of {focus:?} stayed dark");
                }
            }
            // Every check it reaches lights all of its own edges too.
            for (edge, &l) in graph.edges.iter().zip(&lit) {
                let through_check = [&edge.from, &edge.to]
                    .into_iter()
                    .any(|end| matches!(end, RepoNodeId::Check(_)) && nodes.contains(end));
                assert_eq!(l, through_check, "{focus:?}: {edge:?}");
            }
            assert!(nodes.contains(focus));
        }
    }

    #[::core::prelude::v1::test]
    fn the_repository_graph_edges_follow_the_board_and_contract_order() {
        let boards = [panoptes()];
        let board = boards[0].board.as_ref().unwrap();
        let graph = check_graph(Path::new(PANOPTES), board, &all());
        let sightings: usize = board
            .columns
            .iter()
            .flat_map(|(_, checks)| checks)
            .map(|check| check.sources.len())
            .sum();
        let carried: usize = board
            .columns
            .iter()
            .flat_map(|(_, checks)| checks)
            .map(|check| check.triggers.len())
            .sum();
        assert_eq!(graph.edges.len(), sightings + carried);
        let source_edges = graph
            .edges
            .iter()
            .take_while(|edge| matches!(edge.from, RepoNodeId::Source(_)))
            .count();
        assert_eq!(source_edges, sightings);
        let from_sources: Vec<(&Path, &CheckKey)> = graph
            .edges
            .iter()
            .filter_map(|edge| match (&edge.from, &edge.to) {
                (RepoNodeId::Source(file), RepoNodeId::Check(key)) => Some((file.as_path(), key)),
                _ => None,
            })
            .collect();
        let rustfmt = check_key(Path::new(PANOPTES), named(&boards, "rustfmt"));
        assert!(
            from_sources
                .iter()
                .any(|(file, key)| *file == Path::new("scripts/check.sh") && **key == rustfmt)
        );
        assert!(graph.touches(&RepoNodeId::Check(rustfmt.clone()), &rustfmt));
        assert!(graph.touches(
            &RepoNodeId::Source(PathBuf::from("scripts/check.sh")),
            &rustfmt
        ));
        let push = named(&boards, "clippy");
        let push_key = check_key(Path::new(PANOPTES), push);
        assert!(graph.touches(&RepoNodeId::Trigger(Trigger::Push), &push_key));
        assert!(
            !graph.touches(&RepoNodeId::Trigger(Trigger::Scheduled), &push_key),
            "a trigger the check does not carry is not connected to it"
        );
    }

    #[::core::prelude::v1::test]
    fn a_check_seen_twice_in_one_file_has_one_edge_and_one_caption() {
        let source = |line: u32| SourceRef {
            file: PathBuf::from("scripts/check.sh"),
            line: Some(line),
            note: None,
        };
        let check = Check {
            name: "lint".into(),
            command: "cargo clippy --workspace".into(),
            what: String::new(),
            category: Category::Style,
            triggers: [Trigger::Push].into(),
            sources: vec![source(4), source(9)],
        };
        let board = CheckBoard {
            repo: PathBuf::from(PANOPTES),
            summary: BoardSummary {
                total: 1,
                push_and_ci: 1,
                by_hand_only: 0,
            },
            columns: vec![(Category::Style, vec![check])],
            scanned: vec![PathBuf::from("scripts/check.sh")],
        };
        let graph = check_graph(Path::new(PANOPTES), &board, &all());
        let source_edges = graph
            .edges
            .iter()
            .filter(|edge| matches!(edge.from, RepoNodeId::Source(_)))
            .count();
        assert_eq!(
            source_edges, 1,
            "one source -> check edge, not one per line"
        );
        let caption = graph
            .nodes
            .iter()
            .find(|node| matches!(node.id, RepoNodeId::Source(_)))
            .map(|node| node.caption.as_str());
        assert_eq!(
            caption,
            Some("scripts · 1 check"),
            "distinct checks, not sightings"
        );
    }

    #[::core::prelude::v1::test]
    fn the_repository_graph_is_the_same_for_the_same_page() {
        let boards = [panoptes()];
        let board = boards[0].board.as_ref().unwrap();
        let once = check_graph(Path::new(PANOPTES), board, &all());
        let twice = check_graph(Path::new(PANOPTES), board, &all());
        assert_eq!(once, twice);
        assert_eq!(
            once.edges[0].from_point,
            once.nodes[0].area.right_middle(),
            "a sighting edge starts at its file's right edge"
        );
    }

    #[::core::prelude::v1::test]
    fn the_repository_graph_only_shows_what_the_filters_keep() {
        let boards = [panoptes()];
        let board = boards[0].board.as_ref().unwrap();
        let one = Filters {
            query: "rustfmt".into(),
            ..all()
        };
        let graph = check_graph(Path::new(PANOPTES), board, &one);
        let checks: Vec<&str> = graph
            .nodes
            .iter()
            .filter_map(|node| match &node.id {
                RepoNodeId::Check(key) => Some(key.command.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(checks, ["cargo fmt --all --check"]);
        let sources: Vec<&str> = graph
            .nodes
            .iter()
            .filter_map(|node| match &node.id {
                RepoNodeId::Source(file) => Some(file.to_str().unwrap()),
                _ => None,
            })
            .collect();
        assert_eq!(sources, ["scripts/check.sh"]);
        assert!(graph.touches(
            &RepoNodeId::Trigger(Trigger::Push),
            &CheckKey {
                repo: PathBuf::from(PANOPTES),
                command: "cargo fmt --all --check".into(),
            }
        ));
    }

    #[::core::prelude::v1::test]
    fn details_say_what_a_selection_holds() {
        let boards = [panoptes()];
        let board = boards[0].board.as_ref().unwrap();
        let rustfmt = named(&boards, "rustfmt");
        let detail = check_detail(rustfmt);
        assert_eq!(detail.kind, "CHECK");
        assert_eq!(detail.title, "rustfmt");
        assert_eq!(detail.subtitle, "cargo fmt --all --check");
        assert_eq!(detail.facts[0], ("category", "STYLE".to_string()));
        assert_eq!(detail.facts[1].1, "push, ci, agents");
        assert_eq!(detail.items.len(), 1);
        assert_eq!(detail.items[0].text, "scripts/check.sh:8");

        let kept = visible_checks(Path::new(PANOPTES), board, &all());
        let source = source_detail(Path::new("scripts/check.sh"), &kept);
        assert_eq!(source.kind, "SOURCE");
        assert_eq!(source.title, "scripts/check.sh");
        assert!(source.items.len() > 1);

        let trigger = trigger_detail(Trigger::ByHand, &kept);
        assert_eq!(trigger.kind, "TRIGGER");
        assert_eq!(
            trigger
                .items
                .iter()
                .map(|i| i.text.as_str())
                .collect::<Vec<_>>(),
            ["smoke"]
        );

        let category = category_detail(Category::Tests, 4, 4, 1);
        assert_eq!(category.title, "TESTS");
        assert_eq!(category.facts[0], ("checks", "4 of 4 checks".to_string()));
        assert_eq!(
            category.facts[1],
            ("repositories", "1 repository".to_string())
        );
        let empty = category_detail(Category::Types, 0, 0, 0);
        assert_eq!(empty.facts[0], ("checks", "0 of 0 checks".to_string()));
        assert_eq!(
            empty.facts[1],
            ("repositories", "0 repositories".to_string()),
            "an empty category says how many repositories it is in, and none is 'repositories'"
        );
        let two = category_detail(Category::Tests, 3, 4, 2);
        assert_eq!(two.facts[1], ("repositories", "2 repositories".to_string()));

        let row = &matrix(&boards, &all()).rows[0];
        let repository = repository_detail(row);
        assert_eq!(repository.kind, "REPOSITORY");
        assert_eq!(repository.subtitle, PANOPTES);
        assert_eq!(repository.items.len(), 5);
    }

    #[::core::prelude::v1::test]
    fn the_graph_selectors_name_a_node_uniquely() {
        let key = CheckKey {
            repo: PathBuf::from(PANOPTES),
            command: "cargo fmt --all --check".into(),
        };
        assert_eq!(
            check_node_selector(&key),
            "graph-check:/Users/uros/code/personal/panoptes|cargo fmt --all --check"
        );
        assert_eq!(
            card_selector(&key),
            "check-card:/Users/uros/code/personal/panoptes|cargo fmt --all --check"
        );
        assert_eq!(
            source_node_selector(Path::new(PANOPTES), Path::new("scripts/check.sh")),
            "graph-source:/Users/uros/code/personal/panoptes|scripts/check.sh"
        );
        assert_eq!(
            trigger_node_selector(Path::new(PANOPTES), Trigger::ByHand),
            "graph-trigger:/Users/uros/code/personal/panoptes|by-hand"
        );
        assert_eq!(
            repository_node_selector(Path::new(PANOPTES)),
            "graph-repo:/Users/uros/code/personal/panoptes"
        );
        assert_eq!(
            category_node_selector(Category::Style),
            "graph-category:style"
        );
        assert_eq!(
            matrix_cell_selector(Path::new(PANOPTES), Category::Tests),
            "cell:/Users/uros/code/personal/panoptes|tests"
        );
        assert_ne!(
            check_node_selector(&key),
            check_node_selector(&CheckKey {
                repo: key.repo.clone(),
                command: "sh scripts/smoke.sh".into(),
            })
        );
    }
}
