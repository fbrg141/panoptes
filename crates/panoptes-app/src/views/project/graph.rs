//! The graphs: every repository linked to its categories, and one
//! repository's source -> check -> trigger lanes, with the compact lists
//! under them and the edges and nodes they are drawn with.

use super::*;

/// The box an edge's count is centred in: wide enough for a four-digit count.
const EDGE_LABEL_BOX: f32 = 40.;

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

/// One painted edge: where it runs, and how it is drawn.
pub(super) struct EdgeLine {
    pub(super) from: GraphPoint,
    pub(super) to: GraphPoint,
    pub(super) highlighted: bool,
    pub(super) dimmed: bool,
}

impl ProjectPageView {
    /// The repositories and categories graph, then the compact repository
    /// list it belongs with.
    pub(super) fn overview(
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
    pub(super) fn overview_frame(
        &self,
        page: &ProjectPage,
        graph: &OverviewGraph,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let repository = match &self.selection {
            Selection::Repository(repo) => Some(repo.as_path()),
            _ => None,
        };
        let focused = repository.is_some() || self.category.is_some();
        let mut lines = Vec::new();
        let mut labels = Vec::new();
        for (index, edge) in graph.edges.iter().enumerate() {
            let line = EdgeLine {
                from: edge.from,
                to: edge.to,
                highlighted: edge.lit(repository, self.category),
                dimmed: focused && !edge.lit(repository, self.category),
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
    pub(super) fn repository_list(&self, page: &ProjectPage, table: &Matrix, p: &Palette) -> Div {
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
                .child(optic(
                    "repository",
                    OpticState::for_scan(row.scanned),
                    OPTIC_ROW,
                    p,
                ))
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

    /// One repository's three lanes: sources, checks and triggers.
    pub(super) fn repository_graph(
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

    /// The node of `graph` the selection stands on, if it is a check, one of
    /// the graph's source files or a trigger.
    fn repo_focus(&self, graph: &RepoGraph) -> Option<RepoNodeId> {
        match &self.selection {
            Selection::Check(key) => Some(RepoNodeId::Check(key.clone())),
            Selection::Source { repo, file } if *repo == graph.repo => {
                Some(RepoNodeId::Source(file.clone()))
            }
            Selection::Trigger(trigger) => Some(RepoNodeId::Trigger(*trigger)),
            _ => None,
        }
    }

    /// The graph itself: a node per source file, check and trigger, and the
    /// edges between them. The selected node and the path through it stay
    /// lit; the rest dim.
    pub(super) fn repository_frame(
        &self,
        graph: &RepoGraph,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let selected = self.selected_check();
        let focus = self.repo_focus(graph);
        let lit_edges = focus
            .as_ref()
            .map(|focus| graph.lit_edges(focus))
            .unwrap_or_default();
        let lit_nodes = focus
            .as_ref()
            .map(|focus| graph.lit_nodes(focus))
            .unwrap_or_default();
        let touched = |id: &RepoNodeId| lit_nodes.contains(id);
        let mut lines = Vec::new();
        for (index, edge) in graph.edges.iter().enumerate() {
            let lit = lit_edges.get(index).copied().unwrap_or(false);
            let dimmed = focus.is_some() && !lit;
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
                    dimmed: focus.is_some() && !touched(&node.id),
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
    pub(super) fn compact_checks(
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
}

/// The canvas under a graph's nodes: every edge as a path, so nothing is a
/// clickable edge and no execution or dependency is implied.
pub(super) fn edge_layer(width: f32, height: f32, lines: Vec<EdgeLine>, p: &Palette) -> Div {
    let (strong, normal, faint) = (p.ink, p.ink_faint, p.line_strong);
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
pub(super) fn edge_path(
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
pub(super) fn edge_middle(edge: &EdgeLine) -> GraphPoint {
    GraphPoint {
        x: (edge.from.x + edge.to.x) / 2.,
        y: (edge.from.y + edge.to.y) / 2.,
    }
}

/// One edge's count, as a small label centred on the edge's middle. `index`
/// keeps two edges carrying the same count apart, so their element ids differ.
pub(super) fn edge_label(
    index: usize,
    at: GraphPoint,
    label: String,
    p: &Palette,
) -> Stateful<Div> {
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

pub(super) fn overview_selector(id: &OverviewNodeId) -> String {
    match id {
        OverviewNodeId::Repository(repo) => repository_node_selector(repo),
        OverviewNodeId::Category(category) => category_node_selector(*category),
    }
}

/// A repository graph node's debug selector.
pub(super) fn repo_node_selector(graph: &RepoGraph, id: &RepoNodeId) -> String {
    match id {
        RepoNodeId::Source(file) => source_node_selector(&graph.repo, file),
        RepoNodeId::Check(key) => check_node_selector(key),
        RepoNodeId::Trigger(trigger) => trigger_node_selector(&graph.repo, *trigger),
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
        if selected { p.ink } else { p.line_strong },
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
        .bg(p.bg)
        .border_1()
        .border_color(border)
        .rounded(px(RADIUS_SM))
        .when(selected, |node| {
            // The selection bar: the one place blue marks a choice.
            node.child(
                div()
                    .absolute()
                    .left_0()
                    .top_0()
                    .bottom_0()
                    .w(px(2.))
                    .bg(p.primary),
            )
        })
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
