//! The project page: the project's name, its folder and repository counts,
//! then one check board per folder, as the prototype's `main()` and
//! `board()` draw them. The text comes from the pure functions here; the
//! rendering only lays it out.

use std::path::{Path, PathBuf};

use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::model::{BoardSummary, Category, Check, CheckBoard, SourceRef};

use crate::ds::{Button, RADIUS_LG, RADIUS_MD, Type as _};
use crate::state::{Action, Dispatch, FolderBoard, ProjectPage};
use crate::theme::{Palette, PaletteExt as _};
use crate::zoom::px;

/// The label above the boards, already upper-cased.
pub const LABEL: &str = "VERIFICATION SET UP IN THE REPOSITORIES";
/// What the confirm says before a project is removed.
pub fn confirm_line(name: &str) -> String {
    format!("Remove {name} from Panoptes? Its folders stay as they are.")
}

/// The narrowest a column gets before the board scrolls sideways.
pub const COLUMN_MIN_WIDTH: f32 = 180.;

/// `count` and `noun`, with an `s` unless there is exactly one.
fn plural(count: u32, noun: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {noun}{s}")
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
/// · 1 only by hand". The by-hand part is left out when there are none.
pub fn summary_line(summary: &BoardSummary) -> String {
    let mut line = format!(
        "{} · {} run before every push and again in CI",
        plural(summary.total, "check"),
        summary.push_and_ci
    );
    if summary.by_hand_only > 0 {
        line.push_str(&format!(" · {} only by hand", summary.by_hand_only));
    }
    line
}

/// The files a board was built from, for its header: a directory holding
/// more than one scanned file shows once as the directory, any other file
/// (and every file at the root) as itself, in the scanned order, joined
/// with " · ".
pub fn sources_line(scanned: &[PathBuf]) -> String {
    let in_dir = |dir: &Path| scanned.iter().filter(|f| f.parent() == Some(dir)).count();
    let mut shown: Vec<String> = Vec::new();
    for file in scanned {
        let shared = file
            .parent()
            .filter(|dir| !dir.as_os_str().is_empty() && in_dir(dir) > 1);
        let entry = shared.unwrap_or(file).display().to_string();
        if !shown.contains(&entry) {
            shown.push(entry);
        }
    }
    shown.join(" · ")
}

/// Where a card says it was seen: its first source's file, with the note
/// after a colon when it has one ("AGENTS.md: when ..."). Empty when the
/// check has no source.
pub fn source_label(check: &Check) -> String {
    check.sources.first().map(source_text).unwrap_or_default()
}

fn source_text(source: &SourceRef) -> String {
    let file = source.file.display();
    match &source.note {
        Some(note) => format!("{file}: {note}"),
        None => file.to_string(),
    }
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

/// A folder's last path component, or the whole path when it has none.
pub fn base_name(folder: &Path) -> String {
    folder
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| folder.display().to_string())
}

/// A text node that tests can find by its content (`text:<content>`).
fn text(content: impl Into<SharedString>) -> Div {
    let content = content.into();
    let selector = format!("text:{content}");
    div().debug_selector(|| selector).child(content)
}

/// The whole project page, scrolling down when it is taller than the main
/// area. Each board scrolls sideways on its own when its columns, at
/// [`COLUMN_MIN_WIDTH`] each, do not fit.
pub fn project_page(page: &ProjectPage, dispatch: Dispatch, cx: &App) -> Stateful<Div> {
    let p = cx.palette();
    let boards = page
        .boards
        .iter()
        .enumerate()
        .map(|(index, folder)| folder_board(index, folder, p));
    let label = if page.selected_repo.is_some() {
        "VERIFICATION SET UP IN THE REPOSITORY"
    } else {
        LABEL
    };
    div()
        .id("project-page")
        .size_full()
        .overflow_y_scroll()
        .child(
            div()
                .max_w(px(1240.))
                .px(px(26.))
                .py(px(22.))
                .flex()
                .flex_col()
                .child(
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
                            let id = page.id.clone();
                            let dispatch = dispatch.clone();
                            row.child(
                                div().debug_selector(|| "project-all-repos".into()).child(
                                    Button::new("project-all-repos")
                                        .ghost()
                                        .small()
                                        .label("All repositories")
                                        .on_click(move |_, window, cx| {
                                            dispatch(Action::SelectProject(id.clone()), window, cx)
                                        }),
                                ),
                            )
                        })
                        .when(!page.confirm_remove, |row| {
                            row.child(remove_button(page, dispatch.clone()))
                        }),
                )
                .child(
                    text(counts_line(page.folder_count, page.repo_count))
                        .mt(px(6.))
                        .t_small()
                        .text_color(p.ink_muted),
                )
                .when(page.confirm_remove, |col| {
                    col.child(confirm_remove(page, dispatch, p))
                })
                .child(
                    text(label)
                        .mt(px(24.))
                        .mb(px(8.))
                        .t_caption()
                        .text_color(p.ink_faint),
                )
                .children(boards),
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

/// One folder's board, or the dashed note saying why there is none.
fn folder_board(index: usize, folder: &FolderBoard, p: &Palette) -> AnyElement {
    let name = base_name(&folder.folder);
    match &folder.board {
        None => missing(&name, "not scanned yet", p).into_any_element(),
        Some(board) if board.columns.is_empty() => {
            missing(&name, "no checks found", p).into_any_element()
        }
        Some(board) => div()
            .child(board_header(&name, board, p))
            .child(columns(index, board, p))
            .into_any_element(),
    }
}

/// The dashed box for a folder without a board: "<name> · <reason>".
fn missing(name: &str, reason: &str, p: &Palette) -> Div {
    let selector = format!("text:{name} · {reason}");
    div()
        .debug_selector(|| selector)
        .mt(px(18.))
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

/// The line above a board: name, summary, and on the right the sources.
fn board_header(name: &str, board: &CheckBoard, p: &Palette) -> Div {
    div()
        .mt(px(18.))
        .mb(px(10.))
        .flex()
        .items_baseline()
        .gap(px(12.))
        .child(text(name.to_string()).t_body_strong().text_color(p.ink))
        .child(
            text(summary_line(&board.summary))
                .t_small()
                .text_color(p.ink_faint),
        )
        .child(div().flex_1())
        .child(
            text(sources_line(&board.scanned))
                .t_caption()
                .text_color(p.ink_faint),
        )
}

/// The board's columns side by side, scrolling sideways when they overflow.
fn columns(index: usize, board: &CheckBoard, p: &Palette) -> Stateful<Div> {
    div()
        .id(("board-columns", index))
        .debug_selector(move || format!("board-columns-{index}"))
        .overflow_x_scroll()
        .pb(px(4.))
        .flex()
        .items_start()
        .gap(px(10.))
        .children(
            board
                .columns
                .iter()
                .map(|(category, checks)| column(*category, checks, p)),
        )
}

/// One column: its heading and count, then a card per check.
fn column(category: Category, checks: &[Check], p: &Palette) -> Div {
    let title = category_title(category);
    div()
        .debug_selector(move || format!("column-{title}"))
        .flex_1()
        .flex_shrink_0()
        .min_w(px(COLUMN_MIN_WIDTH))
        .p(px(8.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .bg(p.surface)
        .border_1()
        .border_color(p.line)
        .rounded(px(RADIUS_LG))
        .child(
            div()
                .px(px(4.))
                .pt(px(2.))
                .flex()
                .justify_between()
                .t_caption()
                .text_color(p.ink_muted)
                .child(text(title))
                .child(
                    div()
                        .text_color(p.ink_faint)
                        .child(checks.len().to_string()),
                ),
        )
        .children(checks.iter().map(|check| card(check, p)))
}

/// One check: name, command in mono, what it does, where it was seen.
fn card(check: &Check, p: &Palette) -> Div {
    div()
        .px(px(11.))
        .py(px(10.))
        .flex()
        .flex_col()
        .gap(px(5.))
        .bg(p.bg)
        .border_1()
        .border_color(p.line_strong)
        .rounded(px(RADIUS_MD))
        .child(text(check.name.clone()).t_body_strong().text_color(p.ink))
        .child(
            text(check.command.clone())
                .t_code_sm()
                .text_color(p.ink_muted),
        )
        .child(
            text(check.what.clone())
                .t_prose_sm()
                .text_color(p.ink_muted),
        )
        .child(
            text(source_label(check))
                .t_code_sm()
                .text_color(p.ink_faint),
        )
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use panoptes_core::model::ProjectId;

    use super::*;
    use crate::fixtures::{PANOPTES, PROTOTYPES, panoptes_board};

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
            "1 check · 1 run before every push and again in CI"
        );
    }

    #[::core::prelude::v1::test]
    fn sources_group_a_directory_holding_several_scanned_files() {
        assert_eq!(
            sources_line(&panoptes_board().scanned),
            ".githooks · .github/workflows · AGENTS.md · scripts/check.sh"
        );
        let root = [PathBuf::from("AGENTS.md"), PathBuf::from("Makefile")];
        assert_eq!(sources_line(&root), "AGENTS.md · Makefile");
        assert_eq!(sources_line(&[]), "");
    }

    #[::core::prelude::v1::test]
    fn the_source_label_is_the_first_file_with_its_note() {
        let board = panoptes_board();
        let checks: Vec<&Check> = board.columns.iter().flat_map(|(_, c)| c).collect();
        let label = |name: &str| source_label(checks.iter().find(|c| c.name == name).unwrap());
        assert_eq!(label("rustfmt"), "scripts/check.sh");
        assert_eq!(
            label("smoke"),
            "AGENTS.md: when the Pi adapter could be affected"
        );
    }

    #[::core::prelude::v1::test]
    fn base_names_and_titles() {
        assert_eq!(base_name(Path::new(PROTOTYPES)), "brenock.one.prototypes");
        assert_eq!(base_name(Path::new("/")), "/");
        assert_eq!(category_title(Category::Security), "SECURITY");
    }

    struct Root(ProjectPage, Dispatch);

    impl Render for Root {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            project_page(&self.0, self.1.clone(), cx)
        }
    }

    fn page(boards: Vec<FolderBoard>) -> ProjectPage {
        ProjectPage {
            id: ProjectId("p1".into()),
            name: "panoptes".to_string(),
            folder_count: boards.len() as u32,
            repo_count: 2,
            boards,
            selected_repo: None,
            confirm_remove: false,
        }
    }

    fn render(page: ProjectPage) -> VisualTestContext {
        render_with(page, Rc::new(|_, _, _| {}))
    }

    fn render_with(page: ProjectPage, dispatch: Dispatch) -> VisualTestContext {
        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx, None);
        });
        let (_, cx) = app.add_window_view(|_, _| Root(page, dispatch));
        let cx = cx.clone();
        cx.run_until_parked();
        cx
    }

    fn click(cx: &mut VisualTestContext, selector: &'static str) {
        let at = cx.debug_bounds(selector).expect(selector).center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
    }

    #[::core::prelude::v1::test]
    fn remove_asks_and_the_confirm_removes_or_cancels() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| log.borrow_mut().push(action));
        let mut cx = render_with(page(Vec::new()), dispatch.clone());
        assert!(cx.debug_bounds("project-remove-confirm").is_none());
        click(&mut cx, "project-remove");

        let confirming = ProjectPage {
            confirm_remove: true,
            ..page(Vec::new())
        };
        let mut cx = render_with(confirming, dispatch);
        assert!(cx.debug_bounds("project-remove").is_none());
        assert_texts(&mut cx, &[&confirm_line("panoptes")]);
        click(&mut cx, "project-remove-no");
        click(&mut cx, "project-remove-yes");
        let id = ProjectId("p1".into());
        assert_eq!(
            *seen.borrow(),
            vec![
                Action::AskRemoveProject(id.clone()),
                Action::CancelRemoveProject,
                Action::RemoveProject(id),
            ]
        );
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

    #[::core::prelude::v1::test]
    fn the_page_renders_the_fixture_board() {
        let board = panoptes_board();
        let mut cx = render(page(vec![FolderBoard {
            folder: PathBuf::from(PANOPTES),
            board: Some(board.clone()),
        }]));
        assert_texts(
            &mut cx,
            &[
                "panoptes",
                "1 folder · 2 git repos",
                LABEL,
                "11 checks · 7 run before every push and again in CI · 1 only by hand",
                ".githooks · .github/workflows · AGENTS.md · scripts/check.sh",
                "STYLE",
                "TESTS",
                "SECURITY",
                "HISTORY",
                "RUNTIME",
                "scripts/check.sh",
                "AGENTS.md: when the Pi adapter could be affected",
            ],
        );
        for check in board.columns.iter().flat_map(|(_, c)| c) {
            assert_texts(&mut cx, &[&check.name, &check.command, &check.what]);
        }
        for empty in [Category::Types, Category::Build] {
            assert!(
                find(&mut cx, category_title(empty)).is_none(),
                "{empty:?} is hidden"
            );
        }
    }

    #[::core::prelude::v1::test]
    fn a_selected_repository_offers_the_way_back_to_all() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let log = seen.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| log.borrow_mut().push(action));
        let selected = ProjectPage {
            selected_repo: Some(PathBuf::from(PROTOTYPES)),
            ..page(vec![FolderBoard {
                folder: PathBuf::from(PROTOTYPES),
                board: Some(panoptes_board()),
            }])
        };
        let mut cx = render_with(selected, dispatch);
        assert_texts(&mut cx, &["VERIFICATION SET UP IN THE REPOSITORY"]);
        click(&mut cx, "project-all-repos");
        assert_eq!(
            *seen.borrow(),
            vec![Action::SelectProject(ProjectId("p1".into()))]
        );
    }

    #[::core::prelude::v1::test]
    fn columns_keep_their_minimum_width() {
        let mut cx = render(page(vec![FolderBoard {
            folder: PathBuf::from(PANOPTES),
            board: Some(panoptes_board()),
        }]));
        assert!(cx.debug_bounds("board-columns-0").is_some());
        for title in ["STYLE", "TESTS", "SECURITY", "HISTORY", "RUNTIME"] {
            let column = cx.debug_bounds(format!("column-{title}").leak()).unwrap();
            assert!(column.size.width >= px(COLUMN_MIN_WIDTH), "{title}");
        }
    }

    #[::core::prelude::v1::test]
    fn folders_without_a_board_say_why() {
        let empty = CheckBoard {
            repo: PathBuf::from(PROTOTYPES),
            columns: Vec::new(),
            summary: BoardSummary::default(),
            scanned: Vec::new(),
        };
        let mut cx = render(page(vec![
            FolderBoard {
                folder: PathBuf::from(PANOPTES),
                board: None,
            },
            FolderBoard {
                folder: PathBuf::from(PROTOTYPES),
                board: Some(empty),
            },
        ]));
        assert_texts(
            &mut cx,
            &[
                "2 folders · 2 git repos",
                "panoptes · not scanned yet",
                "brenock.one.prototypes · no checks found",
            ],
        );
        assert!(cx.debug_bounds("board-columns-0").is_none());
        assert!(cx.debug_bounds("board-columns-1").is_none());
    }
}
