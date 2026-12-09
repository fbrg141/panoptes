//! The sidebar: projects, their folder trees and their sessions, as the
//! prototype's `side()` draws them. It renders a [`SidebarModel`] and only
//! dispatches actions; the store decides what changes.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::model::{SessionInfo, SessionState};

use crate::ds::{Button, Type as _};
use crate::state::{Action, Dispatch, SidebarModel, SidebarProject, TreeRow};
use crate::theme::{Palette, PaletteExt as _};
use crate::views::status::status_mark;
use crate::zoom::px;

/// What the sidebar says before the first project.
pub const EMPTY: &str = "No projects yet. Add one with +.";

/// `n` and `word`, with an `s` unless `n` is one: "1 prompt", "3 prompts".
pub fn plural(n: u32, word: &str) -> String {
    if n == 1 {
        format!("{n} {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// A project row's small print: "2 folders · 3 sessions".
pub fn project_counts(folders: u32, sessions: u32) -> String {
    format!(
        "{} · {}",
        plural(folders, "folder"),
        plural(sessions, "session")
    )
}

/// A session row's small print: "running · 24 prompts".
pub fn session_detail(state: SessionState, prompts: u32) -> String {
    let word = match state {
        SessionState::Running => "running",
        SessionState::Idle => "idle",
    };
    format!("{word} · {}", plural(prompts, "prompt"))
}

/// A tree row's left padding in px: 10, then 18 per level.
pub fn tree_indent(depth: u32) -> f32 {
    10. + depth as f32 * 18.
}

/// The disclosure triangle of a tree row; empty when it has no children.
pub fn twisty(row: &TreeRow) -> &'static str {
    match (row.node.has_children, row.expanded) {
        (false, _) => "",
        (true, false) => "▸",
        (true, true) => "▾",
    }
}

/// The sidebar view. Make it with [`Sidebar::new`] and hand it each new
/// model with [`Sidebar::set_model`]. Every tree row is focusable and keeps
/// its focus handle, by path, across models, so the row a user toggled keeps
/// the focus after the re-render. Enter or space on a focused row toggles it.
pub struct Sidebar {
    dispatch: Dispatch,
    model: SidebarModel,
    focus: HashMap<PathBuf, FocusHandle>,
}

impl Sidebar {
    /// An empty sidebar that sends what the user does through `dispatch`.
    pub fn new(dispatch: Dispatch, _cx: &mut Context<Self>) -> Self {
        Self {
            dispatch,
            model: SidebarModel::default(),
            focus: HashMap::new(),
        }
    }

    /// Shows `model`, keeping the focus handles of the rows still in it.
    pub fn set_model(&mut self, model: SidebarModel, cx: &mut Context<Self>) {
        let paths: Vec<PathBuf> = model
            .projects
            .iter()
            .flat_map(|project| project.tree.iter().map(|row| row.node.path.clone()))
            .collect();
        self.focus.retain(|path, _| paths.contains(path));
        for path in paths {
            self.focus.entry(path).or_insert_with(|| cx.focus_handle());
        }
        self.model = model;
        cx.notify();
    }

    fn header(&self, p: &Palette) -> Div {
        let dispatch = self.dispatch.clone();
        div()
            .flex()
            .items_center()
            .pt(px(10.))
            .pr(px(8.))
            .pb(px(6.))
            .pl(px(14.))
            .child(
                div()
                    .flex_1()
                    .t_caption()
                    .text_color(p.ink_faint)
                    .child("PROJECTS"),
            )
            .child(
                div().debug_selector(|| "sidebar-new-project".into()).child(
                    Button::new("sidebar-new-project")
                        .ghost()
                        .small()
                        .icon("plus")
                        .tooltip("New project (⌘N)")
                        .on_click(move |_, window, cx| {
                            dispatch(Action::OpenNewProject, window, cx)
                        }),
                ),
            )
    }

    fn project(&self, project: &SidebarProject, p: &Palette) -> Stateful<Div> {
        let dispatch = self.dispatch.clone();
        let id = project.id.clone();
        let selector = format!("sidebar-project-{}", id.0);
        let hover = p.surface_raised;
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
            .mt(px(6.))
            .px(px(14.))
            .py(px(6.))
            .flex()
            .flex_col()
            .cursor_pointer()
            .hover(move |s| s.bg(hover))
            .when(project.current, |row| {
                row.bg(p.surface_raised).child(
                    div()
                        .absolute()
                        .left_0()
                        .top_0()
                        .bottom_0()
                        .w(px(2.))
                        .bg(p.primary),
                )
            })
            .child(
                div()
                    .t_body_strong()
                    .text_color(p.ink)
                    .child(project.name.to_uppercase()),
            )
            .child(small(
                project_counts(project.folder_count, project.session_count),
                p,
            ))
            .on_click(move |_, window, cx| dispatch(Action::SelectProject(id.clone()), window, cx))
    }

    fn tree_row(&self, row: &TreeRow, p: &Palette) -> Stateful<Div> {
        let path = row.node.path.clone();
        let selector = format!("sidebar-tree-{}", path.display());
        let toggle = {
            let dispatch = self.dispatch.clone();
            let path = path.clone();
            let expandable = row.node.has_children;
            move |window: &mut Window, cx: &mut App| {
                if expandable {
                    dispatch(Action::ToggleTree(path.clone()), window, cx)
                }
            }
        };
        let on_key = toggle.clone();
        let (raised, ink) = (p.surface_raised, p.ink);
        let el = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(tree_indent(row.depth)))
            .pr(px(14.))
            .py(px(3.))
            .t_small()
            .text_color(p.ink_muted)
            .cursor_pointer()
            .hover(move |s| s.bg(raised).text_color(ink))
            .focus(move |s| s.bg(raised).text_color(ink))
            .child(div().w(px(10.)).flex_none().child(twisty(row)))
            .child(div().flex_1().truncate().child(row.node.name.clone()))
            .when(row.node.is_git, |el| el.child(git_badge(p)))
            .on_click(move |_, window, cx| toggle(window, cx))
            .on_key_down(move |event: &KeyDownEvent, window, cx| {
                if matches!(event.keystroke.key.as_str(), "enter" | "space") {
                    on_key(window, cx)
                }
            });
        match self.focus.get(&path) {
            Some(handle) => el.track_focus(handle),
            None => el,
        }
    }
}

fn small(text: String, p: &Palette) -> Div {
    div()
        .t_caption()
        .text_color(p.ink_faint)
        .truncate()
        .child(text)
}

/// The `git` badge: ink fill, black text.
fn git_badge(p: &Palette) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(px(3.))
        .bg(p.ink)
        .text_color(p.bg)
        .t_code_sm()
        .child("git")
}

/// The state mark in front of a session row.
fn session_mark(state: SessionState, size: f32) -> impl IntoElement {
    status_mark(state, size)
}

fn session_row(session: &SessionInfo, p: &Palette) -> Div {
    let selector = format!("sidebar-session-{}", session.id);
    div()
        .debug_selector(move || selector)
        .flex()
        .items_center()
        .gap(px(10.))
        .pl(px(24.))
        .pr(px(14.))
        .py(px(6.))
        .text_color(p.ink_muted)
        .child(session_mark(session.state, 18.))
        .child(
            div()
                .flex_1()
                .flex()
                .flex_col()
                .overflow_hidden()
                .child(div().t_body().truncate().child(session.title.clone()))
                .child(small(
                    session_detail(session.state, session.prompt_count),
                    p,
                )),
        )
}

fn sub_header(p: &Palette) -> Div {
    div()
        .pt(px(8.))
        .pr(px(14.))
        .pb(px(2.))
        .pl(px(24.))
        .t_caption()
        .text_color(p.ink_faint)
        .child("SESSIONS")
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let mut list = div()
            .id("sidebar-list")
            .size_full()
            .overflow_y_scroll()
            .pt(px(6.))
            .pb(px(16.))
            .flex()
            .flex_col()
            .child(self.header(&p));
        if self.model.projects.is_empty() {
            list = list.child(
                div()
                    .debug_selector(|| "sidebar-empty".into())
                    .px(px(14.))
                    .py(px(6.))
                    .t_small()
                    .text_color(p.ink_faint)
                    .child(EMPTY),
            );
        }
        for project in &self.model.projects {
            let tree = div()
                .pt(px(2.))
                .pb(px(4.))
                .flex()
                .flex_col()
                .children(project.tree.iter().map(|row| self.tree_row(row, &p)));
            list = list
                .child(self.project(project, &p))
                .child(tree)
                .when(!project.sessions.is_empty(), |list| {
                    list.child(sub_header(&p))
                })
                .children(project.sessions.iter().map(|s| session_row(s, &p)));
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::Path;
    use std::rc::Rc;

    use gpui_kit::{Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
    use panoptes_core::model::TreeNode;

    use super::*;
    use crate::fixtures::{self, PANOPTES, PROTOTYPES};

    fn node(path: &Path, folders: &[panoptes_core::model::KnownFolder]) -> TreeNode {
        TreeNode {
            path: path.to_path_buf(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            is_git: folders.iter().any(|f| f.path == path && f.is_git),
            has_children: !fixtures::children(path).is_empty(),
        }
    }

    fn rows(node: TreeNode, depth: u32, expanded: &[&str], out: &mut Vec<TreeRow>) {
        let open = expanded.iter().any(|path| Path::new(path) == node.path);
        let path = node.path.clone();
        out.push(TreeRow {
            node,
            depth,
            expanded: open,
        });
        if open {
            for child in fixtures::children(&path) {
                rows(child, depth + 1, expanded, out);
            }
        }
    }

    /// The prototype's `#created` sidebar, with `expanded` folders open.
    fn model(expanded: &[&str]) -> SidebarModel {
        let snapshot = fixtures::snapshot();
        let project = &snapshot.projects[0];
        let mut tree = Vec::new();
        for folder in &project.folders {
            rows(node(folder, &snapshot.folders), 0, expanded, &mut tree);
        }
        let sessions: Vec<SessionInfo> = snapshot
            .sessions
            .iter()
            .filter(|s| project.folders.iter().any(|f| s.cwd.starts_with(f)))
            .cloned()
            .collect();
        SidebarModel {
            projects: vec![SidebarProject {
                id: project.id.clone(),
                name: project.name.clone(),
                folder_count: project.folders.len() as u32,
                session_count: sessions.len() as u32,
                current: true,
                tree,
                sessions,
            }],
        }
    }

    struct Fixture {
        sidebar: Entity<Sidebar>,
        cx: VisualTestContext,
        actions: Rc<RefCell<Vec<Action>>>,
    }

    fn window(model: SidebarModel) -> Fixture {
        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx, None);
        });
        let actions = Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| seen.borrow_mut().push(action));
        let (sidebar, cx) = app.add_window_view(|_, cx| {
            let mut sidebar = Sidebar::new(dispatch, cx);
            sidebar.set_model(model, cx);
            sidebar
        });
        let cx = cx.clone();
        cx.run_until_parked();
        Fixture {
            sidebar,
            cx,
            actions,
        }
    }

    impl Fixture {
        fn bounds(&mut self, selector: &str) -> Bounds<Pixels> {
            let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
            self.cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} is rendered"))
        }

        fn click(&mut self, selector: &str) {
            let at = self.bounds(selector).center();
            self.cx.simulate_click(at, Modifiers::none());
            self.cx.run_until_parked();
        }

        fn focused(&mut self, path: &str) -> bool {
            let sidebar = self.sidebar.clone();
            self.cx
                .update(|window, cx| sidebar.read(cx).focus[Path::new(path)].is_focused(window))
        }
    }

    #[::core::prelude::v1::test]
    fn counts_are_pluralised() {
        assert_eq!(plural(1, "prompt"), "1 prompt");
        assert_eq!(plural(0, "session"), "0 sessions");
        assert_eq!(project_counts(2, 3), "2 folders · 3 sessions");
        assert_eq!(project_counts(1, 1), "1 folder · 1 session");
        assert_eq!(
            session_detail(SessionState::Running, 24),
            "running · 24 prompts"
        );
        assert_eq!(session_detail(SessionState::Idle, 1), "idle · 1 prompt");
    }

    #[::core::prelude::v1::test]
    fn tree_rows_indent_and_show_their_twisty() {
        assert_eq!(tree_indent(0), 10.);
        assert_eq!(tree_indent(2), 46.);
        let mut row = model(&[]).projects[0].tree[0].clone();
        assert_eq!(twisty(&row), "▸");
        row.expanded = true;
        assert_eq!(twisty(&row), "▾");
        row.node.has_children = false;
        assert_eq!(twisty(&row), "");
    }

    #[::core::prelude::v1::test]
    fn no_projects_says_how_to_add_one() {
        let mut f = window(SidebarModel::default());
        f.bounds("sidebar-empty");
        f.bounds("sidebar-new-project");
    }

    #[::core::prelude::v1::test]
    fn renders_projects_trees_and_sessions() {
        let mut f = window(model(&[PANOPTES]));
        assert!(f.cx.debug_bounds("sidebar-empty").is_none());
        let project = f.bounds("sidebar-project-p1");
        let root = f.bounds(&format!("sidebar-tree-{PANOPTES}"));
        let child = f.bounds(&format!("sidebar-tree-{PANOPTES}/crates"));
        let other = f.bounds(&format!("sidebar-tree-{PROTOTYPES}"));
        assert!(project.origin.y < root.origin.y);
        assert!(root.origin.y < child.origin.y && child.origin.y < other.origin.y);
        let session = f.bounds("sidebar-session-01a255d6");
        assert!(other.origin.y < session.origin.y);
        f.bounds("status-running");
    }

    #[::core::prelude::v1::test]
    fn clicks_dispatch_their_actions() {
        let mut leaf = model(&[]);
        leaf.projects[0].tree[1].node.has_children = false;
        let mut f = window(leaf);
        f.click(&format!("sidebar-tree-{PANOPTES}"));
        f.click(&format!("sidebar-tree-{PROTOTYPES}"));
        f.click("sidebar-project-p1");
        f.click("sidebar-new-project");
        assert_eq!(
            *f.actions.borrow(),
            vec![
                Action::ToggleTree(PathBuf::from(PANOPTES)),
                Action::SelectProject(fixtures::project().id),
                Action::OpenNewProject,
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn the_toggled_row_keeps_the_focus() {
        let mut f = window(model(&[]));
        f.click(&format!("sidebar-tree-{PANOPTES}"));
        assert!(f.focused(PANOPTES));
        let sidebar = f.sidebar.clone();
        f.cx.update(|_, cx| {
            sidebar.update(cx, |sidebar, cx| sidebar.set_model(model(&[PANOPTES]), cx))
        });
        f.cx.run_until_parked();
        f.bounds(&format!("sidebar-tree-{PANOPTES}/crates"));
        assert!(f.focused(PANOPTES));
    }

    #[::core::prelude::v1::test]
    fn enter_on_a_focused_row_toggles_it() {
        let mut f = window(model(&[]));
        f.click(&format!("sidebar-tree-{PANOPTES}"));
        f.cx.simulate_keystrokes("enter");
        f.cx.run_until_parked();
        let toggle = Action::ToggleTree(PathBuf::from(PANOPTES));
        assert_eq!(*f.actions.borrow(), vec![toggle.clone(), toggle]);
    }
}
