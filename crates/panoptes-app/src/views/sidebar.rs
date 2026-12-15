//! The sidebar: projects and their folder trees, as the
//! prototype's `side()` draws them. It renders a [`SidebarModel`] and only
//! dispatches actions; the store decides what changes.

use std::collections::HashMap;
use std::path::PathBuf;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::model::TreeNode;

use crate::ds::{self, Button, Type as _};
use crate::state::{Action, Dispatch, SidebarModel, SidebarProject, TreeRow};
use crate::theme::{Palette, PaletteExt as _};
use crate::zoom::px;

/// What the sidebar says before the first project.
pub const EMPTY: &str = "No projects yet. Add one with +.";
/// What the filter says when no repository matches.
pub const NO_MATCHES: &str = "No repositories match.";
/// The repository filter's placeholder.
pub const FILTER_PLACEHOLDER: &str = "Filter repositories";

/// `n` and `word`, with an `s` unless `n` is one: "1 folder", "3 folders".
pub fn plural(n: u32, word: &str) -> String {
    if n == 1 {
        format!("{n} {word}")
    } else {
        format!("{n} {word}s")
    }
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

/// Whether a repository row matches `query`, ignoring case. An empty
/// query matches every repository.
pub fn matches_repository(repo: &TreeNode, query: &str) -> bool {
    let query = query.trim().to_lowercase();
    if query.is_empty() {
        return true;
    }
    repo.name.to_lowercase().contains(&query)
        || repo.path.to_string_lossy().to_lowercase().contains(&query)
}

/// The sidebar view. Make it with [`Sidebar::new`] and hand it each new
/// model with [`Sidebar::set_model`]. Every tree row is focusable and keeps
/// its focus handle, by path, across models, so the row a user toggled keeps
/// the focus after the re-render. Enter or space on a focused row toggles it.
pub struct Sidebar {
    dispatch: Dispatch,
    model: SidebarModel,
    focus: HashMap<PathBuf, FocusHandle>,
    filter: Entity<InputState>,
    query: String,
    _filter_subscription: Subscription,
}

impl Sidebar {
    /// An empty sidebar that sends what the user does through `dispatch`.
    pub fn new(dispatch: Dispatch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let filter = cx.new(|cx| InputState::new(window, cx).placeholder(FILTER_PLACEHOLDER));
        let subscription = cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
            if matches!(event, InputEvent::Change) {
                this.query = this.filter.read(cx).value().to_string();
                cx.notify();
            }
        });
        Self {
            dispatch,
            model: SidebarModel::default(),
            focus: HashMap::new(),
            filter,
            query: String::new(),
            _filter_subscription: subscription,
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
            .child(small(plural(project.folder_count, "folder"), p))
            .on_click(move |_, window, cx| dispatch(Action::SelectProject(id.clone()), window, cx))
    }

    /// The filter field above the trees.
    fn filter_field(&self, p: &Palette) -> Div {
        div()
            .debug_selector(|| "sidebar-filter".into())
            .px(px(14.))
            .pb(px(6.))
            .child(
                ds::input_frame(ds::FieldState::default(), p)
                    .h(px(ds::CONTROL))
                    .child(Input::new(&self.filter).appearance(false).t_body()),
            )
    }

    /// One repository in the filtered list, without a twisty: the filter
    /// shows matches, not the tree. Clicking it shows only its checks.
    fn repository_row(
        &self,
        project: &SidebarProject,
        node: &TreeNode,
        p: &Palette,
    ) -> Stateful<Div> {
        let selector = format!("sidebar-repo-{}", node.path.display());
        let selected = project.current && self.model.selected_repo.as_ref() == Some(&node.path);
        let (raised, ink) = (p.surface_raised, p.ink);
        let dispatch = self.dispatch.clone();
        let project_id = project.id.clone();
        let repo = node.path.clone();
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(tree_indent(0)))
            .pr(px(14.))
            .py(px(3.))
            .t_small()
            .text_color(p.ink_muted)
            .cursor_pointer()
            .hover(move |s| s.bg(raised).text_color(ink))
            .when(selected, |el| el.bg(p.surface_raised).text_color(p.ink))
            .child(div().w(px(10.)).flex_none())
            .child(div().flex_1().truncate().child(node.name.clone()))
            .when(node.is_git, |el| el.child(git_badge(p)))
            .on_click(move |_, window, cx| {
                dispatch(
                    Action::SelectRepository {
                        project: project_id.clone(),
                        repo: repo.clone(),
                    },
                    window,
                    cx,
                )
            })
    }

    fn tree_row(&self, project: &SidebarProject, row: &TreeRow, p: &Palette) -> Stateful<Div> {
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
        let activate = {
            let dispatch = self.dispatch.clone();
            let toggle = toggle.clone();
            let project_id = project.id.clone();
            let repo = path.clone();
            let selectable = row.node.is_git
                && project
                    .repositories
                    .iter()
                    .any(|candidate| candidate.path == path);
            move |window: &mut Window, cx: &mut App| {
                if selectable {
                    dispatch(
                        Action::SelectRepository {
                            project: project_id.clone(),
                            repo: repo.clone(),
                        },
                        window,
                        cx,
                    );
                } else {
                    toggle(window, cx);
                }
            }
        };
        let on_key = toggle.clone();
        let twisty_toggle = toggle.clone();
        let selected = self.model.selected_repo.as_ref() == Some(&path);
        let (raised, ink) = (p.surface_raised, p.ink);
        let twisty_selector = format!("sidebar-twisty-{}", path.display());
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
            .when(selected, |el| el.bg(p.surface_raised).text_color(p.ink))
            .child(
                div()
                    .id(SharedString::from(twisty_selector.clone()))
                    .debug_selector(move || twisty_selector)
                    .w(px(10.))
                    .flex_none()
                    .child(twisty(row))
                    .when(row.node.has_children, |el| {
                        el.cursor_pointer().on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            twisty_toggle(window, cx);
                        })
                    }),
            )
            .child(div().flex_1().truncate().child(row.node.name.clone()))
            .when(row.node.is_git, |el| el.child(git_badge(p)))
            .on_click(move |_, window, cx| activate(window, cx))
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
        } else {
            list = list.child(self.filter_field(&p));
        }
        let query = self.query.trim();
        if query.is_empty() {
            for project in &self.model.projects {
                let tree = div().pt(px(2.)).pb(px(4.)).flex().flex_col().children(
                    project
                        .tree
                        .iter()
                        .map(|row| self.tree_row(project, row, &p)),
                );
                list = list.child(self.project(project, &p)).child(tree);
            }
        } else {
            let mut any = false;
            for project in &self.model.projects {
                let matches: Vec<_> = project
                    .repositories
                    .iter()
                    .filter(|repo| matches_repository(repo, query))
                    .collect();
                if matches.is_empty() {
                    continue;
                }
                any = true;
                let rows = div().pt(px(2.)).pb(px(4.)).flex().flex_col().children(
                    matches
                        .into_iter()
                        .map(|repo| self.repository_row(project, repo, &p)),
                );
                list = list.child(self.project(project, &p)).child(rows);
            }
            if !any {
                list = list.child(
                    div()
                        .debug_selector(|| "sidebar-no-matches".into())
                        .px(px(14.))
                        .py(px(6.))
                        .t_small()
                        .text_color(p.ink_faint)
                        .child(NO_MATCHES),
                );
            }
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

    /// Both of the prototype project's folders are repositories.
    fn node(path: &Path) -> TreeNode {
        TreeNode {
            path: path.to_path_buf(),
            name: path.file_name().unwrap().to_string_lossy().into_owned(),
            is_git: true,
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
            rows(node(folder), 0, expanded, &mut tree);
        }
        SidebarModel {
            projects: vec![SidebarProject {
                id: project.id.clone(),
                name: project.name.clone(),
                folder_count: project.folders.len() as u32,
                current: true,
                tree,
                repositories: vec![
                    repository(PANOPTES, "panoptes"),
                    repository(PROTOTYPES, "brenock.one.prototypes"),
                ],
            }],
            ..SidebarModel::default()
        }
    }

    /// A repository row in the filter, named by its path relative to the
    /// project folder.
    fn repository(path: &str, name: &str) -> TreeNode {
        TreeNode {
            path: PathBuf::from(path),
            name: name.into(),
            is_git: true,
            has_children: false,
        }
    }

    /// The prototype project with the repositories inside it.
    fn with_repositories() -> SidebarModel {
        let mut model = model(&[]);
        model.projects[0].repositories.push(repository(
            "/Users/uros/code/brenock/brenock.vendor",
            "brenock.vendor",
        ));
        model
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
        let (sidebar, cx) = app.add_window_view(|window, cx| {
            let mut sidebar = Sidebar::new(dispatch, window, cx);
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

        fn shown(&mut self, selector: &str) -> bool {
            let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
            self.cx.run_until_parked();
            self.cx.debug_bounds(selector).is_some()
        }

        fn focused(&mut self, path: &str) -> bool {
            let sidebar = self.sidebar.clone();
            self.cx
                .update(|window, cx| sidebar.read(cx).focus[Path::new(path)].is_focused(window))
        }

        fn focus_filter(&mut self) {
            let sidebar = self.sidebar.clone();
            self.cx.update(|window, cx| {
                let input = sidebar.read(cx).filter.clone();
                let focus = input.read(cx).focus_handle(cx);
                window.focus(&focus, cx);
            });
            self.cx.run_until_parked();
        }

        fn set_query(&mut self, query: &str) {
            let sidebar = self.sidebar.clone();
            self.cx.update(|_, cx| {
                sidebar.update(cx, |sidebar, cx| {
                    sidebar.query = query.into();
                    cx.notify();
                });
            });
            self.cx.run_until_parked();
        }
    }

    #[::core::prelude::v1::test]
    fn counts_are_pluralised() {
        assert_eq!(plural(1, "folder"), "1 folder");
        assert_eq!(plural(0, "folder"), "0 folders");
        assert_eq!(plural(2, "folder"), "2 folders");
    }

    #[::core::prelude::v1::test]
    fn a_repository_matches_a_case_insensitive_name_or_path() {
        let repo = repository("/Users/uros/code/brenock/brenock.vendor", "brenock.vendor");
        assert!(matches_repository(&repo, ""));
        assert!(matches_repository(&repo, "vendor"));
        assert!(matches_repository(&repo, "BRENOCK.VENDOR"));
        assert!(matches_repository(&repo, "code/brenock"));
        assert!(!matches_repository(&repo, "admin"));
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
    fn the_filter_shows_only_matching_repositories() {
        let mut f = window(with_repositories());
        f.bounds("sidebar-filter");
        assert!(f.shown(&format!("sidebar-tree-{PANOPTES}")));
        f.focus_filter();
        f.cx.simulate_input("vendor");
        f.cx.run_until_parked();
        assert!(f.shown("sidebar-repo-/Users/uros/code/brenock/brenock.vendor"));
        assert!(!f.shown(&format!("sidebar-repo-{PANOPTES}")));
        assert!(!f.shown(&format!("sidebar-repo-{PROTOTYPES}")));
        assert!(!f.shown(&format!("sidebar-tree-{PANOPTES}")));
        assert!(!f.shown("sidebar-no-matches"));
        f.click("sidebar-repo-/Users/uros/code/brenock/brenock.vendor");
        assert_eq!(
            *f.actions.borrow(),
            vec![Action::SelectRepository {
                project: fixtures::project().id,
                repo: PathBuf::from("/Users/uros/code/brenock/brenock.vendor"),
            }]
        );
    }

    #[::core::prelude::v1::test]
    fn a_filter_with_no_match_says_so() {
        let mut f = window(with_repositories());
        f.focus_filter();
        f.cx.simulate_input("nothing like this");
        f.cx.run_until_parked();
        assert!(f.shown("sidebar-no-matches"));
        assert!(!f.shown("sidebar-project-p1"));
    }

    #[::core::prelude::v1::test]
    fn clearing_the_filter_brings_the_tree_back() {
        let mut f = window(with_repositories());
        f.set_query("panoptes");
        assert!(f.shown(&format!("sidebar-repo-{PANOPTES}")));
        f.set_query("");
        assert!(f.shown(&format!("sidebar-tree-{PANOPTES}")));
        assert!(!f.shown(&format!("sidebar-repo-{PANOPTES}")));
        assert!(f.shown("sidebar-filter"));
    }

    #[::core::prelude::v1::test]
    fn renders_projects_and_trees() {
        let mut f = window(model(&[PANOPTES]));
        assert!(f.cx.debug_bounds("sidebar-empty").is_none());
        let project = f.bounds("sidebar-project-p1");
        let root = f.bounds(&format!("sidebar-tree-{PANOPTES}"));
        let child = f.bounds(&format!("sidebar-tree-{PANOPTES}/crates"));
        let other = f.bounds(&format!("sidebar-tree-{PROTOTYPES}"));
        assert!(project.origin.y < root.origin.y);
        assert!(root.origin.y < child.origin.y && child.origin.y < other.origin.y);
    }

    #[::core::prelude::v1::test]
    fn clicks_dispatch_their_actions() {
        let mut leaf = model(&[]);
        leaf.projects[0].tree[1].node.has_children = false;
        let mut f = window(leaf);
        f.click(&format!("sidebar-tree-{PANOPTES}"));
        f.click(&format!("sidebar-tree-{PROTOTYPES}"));
        f.click(&format!("sidebar-twisty-{PANOPTES}"));
        f.click("sidebar-project-p1");
        f.click("sidebar-new-project");
        let project = fixtures::project().id;
        assert_eq!(
            *f.actions.borrow(),
            vec![
                Action::SelectRepository {
                    project: project.clone(),
                    repo: PathBuf::from(PANOPTES),
                },
                Action::SelectRepository {
                    project: project.clone(),
                    repo: PathBuf::from(PROTOTYPES),
                },
                Action::ToggleTree(PathBuf::from(PANOPTES)),
                Action::SelectProject(project),
                Action::OpenNewProject,
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn the_toggled_row_keeps_the_focus() {
        let mut f = window(model(&[]));
        f.click(&format!("sidebar-twisty-{PANOPTES}"));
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
        f.click(&format!("sidebar-twisty-{PANOPTES}"));
        f.cx.simulate_keystrokes("enter");
        f.cx.run_until_parked();
        let toggle = Action::ToggleTree(PathBuf::from(PANOPTES));
        assert_eq!(*f.actions.borrow(), vec![toggle.clone(), toggle]);
    }
}
