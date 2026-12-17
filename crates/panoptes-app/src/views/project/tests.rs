use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};
use panoptes_core::model::{BoardSummary, ProjectId, SourceRef};

use super::graph::{EdgeLine, edge_path};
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
