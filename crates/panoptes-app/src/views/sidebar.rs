//! The sidebar: each project's repositories, with its folder tree behind its
//! own disclosure. It renders a [`SidebarModel`] and only dispatches actions;
//! the store decides what changes.
//!
//! A project reads as a header, an always-visible "All repositories" row, the
//! flat list of the repositories inside it, and a `Folders` disclosure whose
//! tree keeps the prototype's expand and collapse. The filter above them
//! narrows every project to the repositories that match, named by ⌘P and
//! focused by the workspace's quick-open binding.

use std::collections::{BTreeSet, HashMap};
use std::path::Path;
use std::rc::Rc;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::model::{ProjectId, TreeNode};

use crate::ds::{self, Button, Type as _};
use crate::state::{Action, Dispatch, SidebarModel, SidebarProject, TreeRow};
use crate::theme::{Palette, PaletteExt as _};
use crate::zoom::px;

/// What the sidebar says before the first project.
pub const EMPTY: &str = "No projects yet. Add one with +.";
/// What the filter says when no repository matches.
pub const NO_MATCHES: &str = "No repositories match.";
/// The repository filter's placeholder.
pub const FILTER_PLACEHOLDER: &str = "Quick open a repository";
/// The row that shows every repository of a project.
pub const ALL_REPOSITORIES: &str = "All repositories";
/// The disclosure that holds a project's folder tree.
pub const FOLDERS: &str = "Folders";
/// The shortcut that focuses the filter.
pub const QUICK_OPEN: &[&str] = &["⌘P"];

/// What a click and Enter or Space do to a row.
type Activate = Rc<dyn Fn(&mut Window, &mut App)>;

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

/// The always-visible row of a project: "All repositories · 3".
pub fn all_repositories_line(total: usize) -> String {
    format!("{ALL_REPOSITORIES} · {total}")
}

/// What the filter keeps of a project's repositories: "2 of 3 repositories".
pub fn repositories_line(kept: usize, total: usize) -> String {
    format!("{kept} of {total} repositories")
}

/// Whether `project`'s row for `path` is the selected repository. Only the
/// project the main area shows can mark a selection, so the same path in
/// another project never highlights.
pub fn row_selected(project: &SidebarProject, selected: Option<&Path>, path: &Path) -> bool {
    project.current && selected == Some(path)
}

/// The focus key of a project's header row.
fn header_key(project: &ProjectId) -> String {
    format!("project:{}", project.0)
}

/// The focus key of a project's "All repositories" row.
fn all_key(project: &ProjectId) -> String {
    format!("all:{}", project.0)
}

/// The focus key of a project's `Folders` disclosure.
fn folders_key(project: &ProjectId) -> String {
    format!("folders:{}", project.0)
}

/// The focus key of a project's flat repository row.
pub fn repository_key(project: &ProjectId, path: &Path) -> String {
    format!("repo:{}:{}", project.0, path.display())
}

/// The focus key of a project's tree row.
pub fn tree_key(project: &ProjectId, path: &Path) -> String {
    format!("tree:{}:{}", project.0, path.display())
}

/// A project's flat repository row. Its project is part of the name, so the
/// same path in two projects never shares a selector or an element id.
pub fn repository_selector(project: &ProjectId, path: &Path) -> String {
    format!("sidebar-repo:{}:{}", project.0, path.display())
}

/// A project's tree row, named by project and path for the same reason.
pub fn tree_selector(project: &ProjectId, path: &Path) -> String {
    format!("sidebar-tree:{}:{}", project.0, path.display())
}

/// A tree row's disclosure triangle, by project and path.
pub fn twisty_selector(project: &ProjectId, path: &Path) -> String {
    format!("sidebar-twisty:{}:{}", project.0, path.display())
}

/// Every focus key the rows of `model` can have, so
/// [`Sidebar::set_model`] keeps the handles of the rows still on show.
pub fn row_keys(model: &SidebarModel) -> BTreeSet<String> {
    let mut keys = BTreeSet::new();
    for project in &model.projects {
        keys.insert(header_key(&project.id));
        keys.insert(all_key(&project.id));
        keys.insert(folders_key(&project.id));
        for repo in &project.repositories {
            keys.insert(repository_key(&project.id, &repo.path));
        }
        for row in &project.tree {
            keys.insert(tree_key(&project.id, &row.node.path));
        }
    }
    keys
}

/// The sidebar view. Make it with [`Sidebar::new`] and hand it each new
/// model with [`Sidebar::set_model`]. Every row is focusable and keeps its
/// focus handle, by key, across models, so the row a user activated keeps
/// the focus after the re-render. Enter or space on a focused row does what
/// a click does; on a tree row, it toggles the folder.
pub struct Sidebar {
    dispatch: Dispatch,
    model: SidebarModel,
    focus: HashMap<String, FocusHandle>,
    filter: Entity<InputState>,
    query: String,
    /// The projects whose folder tree the `Folders` disclosure has open.
    folders: BTreeSet<ProjectId>,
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
            folders: BTreeSet::new(),
            _filter_subscription: subscription,
        }
    }

    /// Shows `model`, keeping the focus handles of the rows still in it.
    pub fn set_model(&mut self, model: SidebarModel, cx: &mut Context<Self>) {
        let keys = row_keys(&model);
        self.focus.retain(|key, _| keys.contains(key));
        for key in keys {
            self.focus
                .entry(key)
                .or_insert_with(|| cx.focus_handle().tab_stop(true));
        }
        self.folders
            .retain(|id| model.projects.iter().any(|project| &project.id == id));
        self.model = model;
        cx.notify();
    }

    /// The filter's text, trimmed: what narrows the sidebar's repositories.
    pub fn query(&self) -> &str {
        self.query.trim()
    }

    /// Whether the filter narrows the sidebar at all.
    pub fn is_filtering(&self) -> bool {
        !self.query().is_empty()
    }

    /// Whether the filter has the keyboard focus.
    pub fn filter_focused(&self, window: &Window, cx: &App) -> bool {
        self.filter.read(cx).focus_handle(cx).is_focused(window)
    }

    /// Focuses the filter, so the next keystroke jumps to a repository.
    pub fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let handle = self.filter.read(cx).focus_handle(cx);
        window.focus(&handle, cx);
        cx.notify();
    }

    /// Empties the filter and shows every repository again.
    pub fn clear_query(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.query.clear();
        self.filter
            .update(cx, |state, cx| state.set_value("", window, cx));
        cx.notify();
    }

    /// Opens or closes a project's folder tree.
    fn toggle_folders(&mut self, project: &ProjectId, cx: &mut Context<Self>) {
        if !self.folders.remove(project) {
            self.folders.insert(project.clone());
        }
        cx.notify();
    }

    /// The focus handle of the row with `key`, if the model has it.
    fn focus_of(&self, key: &str) -> Option<&FocusHandle> {
        self.focus.get(key)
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

    /// The filter field above the projects, with the shortcut that focuses it.
    fn filter_field(&self, p: &Palette) -> Div {
        div()
            .debug_selector(|| "sidebar-filter".into())
            .px(px(14.))
            .pb(px(6.))
            .child(
                ds::input_frame(ds::FieldState::default(), p)
                    .h(px(ds::CONTROL))
                    .child(
                        div()
                            .flex_1()
                            .child(Input::new(&self.filter).appearance(false).t_body()),
                    )
                    .child(
                        div()
                            .id("sidebar-filter-kbd")
                            .debug_selector(|| "sidebar-filter-kbd".into())
                            .tooltip(|window, cx| {
                                ds::Tooltip::new("Quick open a repository (⌘P)").build(window, cx)
                            })
                            .child(ds::kbd(QUICK_OPEN, p)),
                    ),
            )
    }

    /// A project's header: its name and folder count. Clicking it shows the
    /// project.
    fn project(&self, project: &SidebarProject, p: &Palette) -> Stateful<Div> {
        let dispatch = self.dispatch.clone();
        let id = project.id.clone();
        let activate: Activate =
            Rc::new(move |window, cx| dispatch(Action::SelectProject(id.clone()), window, cx));
        let selector = format!("sidebar-project-{}", project.id.0);
        let (raised, ink) = (p.surface_raised, p.ink);
        let row = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
            .mt(px(6.))
            .px(px(14.))
            .py(px(6.))
            .flex()
            .flex_col()
            .cursor_pointer()
            .hover(move |s| s.bg(raised))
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
            .child(small(plural(project.folder_count, "folder"), p));
        keyboard_row(
            row,
            self.focus_of(&header_key(&project.id)),
            activate,
            move |s| s.bg(raised).text_color(ink),
        )
    }

    /// The always-visible row that shows every repository of `project`.
    /// Selecting it empties the filter, so the whole list comes back.
    fn all_repositories_row(
        &self,
        project: &SidebarProject,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let selector = format!("sidebar-all-repos-{}", project.id.0);
        let id = project.id.clone();
        let this = cx.entity().downgrade();
        let activate: Activate = Rc::new(move |window, cx| {
            let id = id.clone();
            let _ = this.update(cx, |sidebar, cx| {
                sidebar.clear_query(window, cx);
                (sidebar.dispatch)(Action::SelectProject(id), window, cx);
            });
        });
        let selected = project.current && self.model.selected_repo.is_none();
        let (raised, ink) = (p.surface_raised, p.ink);
        let marker = format!("sidebar-selected-{}-all", project.id.0);
        let mut row = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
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
            .when(selected, |row| row.bg(p.surface_raised).text_color(p.ink))
            .child(div().w(px(10.)).flex_none())
            .child(
                div()
                    .flex_1()
                    .truncate()
                    .child(text(all_repositories_line(project.repositories.len()))),
            );
        if selected {
            row = row.child(selected_marker(marker, p));
        }
        keyboard_row(
            row,
            self.focus_of(&all_key(&project.id)),
            activate,
            move |s| s.bg(raised).text_color(ink),
        )
    }

    /// One repository in the flat list. Clicking it shows only its checks;
    /// the list never hides the selected repository behind a closed folder.
    fn repository_row(
        &self,
        project: &SidebarProject,
        node: &TreeNode,
        p: &Palette,
    ) -> Stateful<Div> {
        let selector = repository_selector(&project.id, &node.path);
        let selected = row_selected(project, self.model.selected_repo.as_deref(), &node.path);
        let (raised, ink) = (p.surface_raised, p.ink);
        let dispatch = self.dispatch.clone();
        let (project_id, repo) = (project.id.clone(), node.path.clone());
        let activate: Activate = Rc::new(move |window, cx| {
            dispatch(
                Action::SelectRepository {
                    project: project_id.clone(),
                    repo: repo.clone(),
                },
                window,
                cx,
            )
        });
        let marker = format!(
            "sidebar-selected-{}-repo:{}",
            project.id.0,
            node.path.display()
        );
        let mut row = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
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
            .when(selected, |row| row.bg(p.surface_raised).text_color(p.ink))
            .child(div().w(px(10.)).flex_none())
            .child(div().flex_1().truncate().child(node.name.clone()))
            .when(node.is_git, |row| row.child(git_badge(p)));
        if selected {
            row = row.child(selected_marker(marker, p));
        }
        keyboard_row(
            row,
            self.focus_of(&repository_key(&project.id, &node.path)),
            activate,
            move |s| s.bg(raised).text_color(ink),
        )
    }

    /// The `Folders` disclosure: the project's folder tree, opened and closed
    /// here and expanded by the store.
    fn folders_row(
        &self,
        project: &SidebarProject,
        p: &Palette,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let selector = format!("sidebar-folders-{}", project.id.0);
        let open = self.folders.contains(&project.id);
        let id = project.id.clone();
        let this = cx.entity().downgrade();
        let activate: Activate = Rc::new(move |_window, cx| {
            let id = id.clone();
            let _ = this.update(cx, |sidebar, cx| {
                sidebar.toggle_folders(&id, cx);
                cx.notify();
            });
        });
        let (raised, ink) = (p.surface_raised, p.ink);
        let row = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
            .flex()
            .items_center()
            .gap(px(6.))
            .pl(px(tree_indent(0)))
            .pr(px(14.))
            .py(px(3.))
            .t_small()
            .text_color(p.ink_faint)
            .cursor_pointer()
            .hover(move |s| s.bg(raised).text_color(ink))
            .child(
                div()
                    .w(px(10.))
                    .flex_none()
                    .child(if open { "▾" } else { "▸" }),
            )
            .child(text(FOLDERS));
        keyboard_row(
            row,
            self.focus_of(&folders_key(&project.id)),
            activate,
            move |s| s.bg(raised).text_color(ink),
        )
    }

    fn tree_row(&self, project: &SidebarProject, row: &TreeRow, p: &Palette) -> Stateful<Div> {
        let path = row.node.path.clone();
        let selector = tree_selector(&project.id, &path);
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
        let twisty_toggle = toggle.clone();
        let selected = row_selected(project, self.model.selected_repo.as_deref(), &path);
        let (raised, ink) = (p.surface_raised, p.ink);
        let twisty_selector = twisty_selector(&project.id, &path);
        let marker = format!("sidebar-selected-{}-tree:{}", project.id.0, path.display());
        let mut el = div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .relative()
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
            .when(row.node.is_git, |el| el.child(git_badge(p)));
        if selected {
            el = el.child(selected_marker(marker, p));
        }
        el = el.on_click(move |_, window, cx| activate(window, cx));
        if let Some(handle) = self.focus_of(&tree_key(&project.id, &path)) {
            el = el.track_focus(handle).tab_index(0);
        }
        el
    }
}

/// Gives `el` its focus handle so Tab reaches it. A focused clickable row
/// already activates on Enter or Space through GPUI's synthesized click, so
/// the row has no second activation path.
fn keyboard_row(
    el: Stateful<Div>,
    focus: Option<&FocusHandle>,
    activate: Activate,
    focused: impl FnOnce(StyleRefinement) -> StyleRefinement + 'static,
) -> Stateful<Div> {
    let el = el.on_click(move |_, window, cx| activate(window, cx));
    match focus {
        Some(handle) => el.track_focus(handle).tab_index(0).focus(focused),
        None => el,
    }
}

/// The accent bar that marks the row a project has selected.
fn selected_marker(selector: String, p: &Palette) -> Div {
    div()
        .debug_selector(move || selector)
        .absolute()
        .left_0()
        .top_0()
        .bottom_0()
        .w(px(2.))
        .bg(p.primary)
}

fn small(text: String, p: &Palette) -> Div {
    div()
        .t_caption()
        .text_color(p.ink_faint)
        .truncate()
        .child(text)
}

/// A text node tests can find by its content (`text:<content>`).
fn text(content: impl Into<SharedString>) -> Div {
    let content = content.into();
    let selector = format!("text:{content}");
    div().debug_selector(|| selector).child(content)
}

/// The `git` badge: ink fill, black text.
fn git_badge(p: &Palette) -> Div {
    div()
        .flex_none()
        .px(px(6.))
        .rounded(px(3.))
        .border_1()
        .border_color(p.line_strong)
        .text_color(p.ink_faint)
        .t_code_sm()
        .child("git")
}

impl Render for Sidebar {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let model = self.model.clone();
        let filtering = self.is_filtering();
        let mut list = div()
            .id("sidebar-list")
            .size_full()
            .overflow_y_scroll()
            .pt(px(6.))
            .pb(px(16.))
            .flex()
            .flex_col()
            .child(self.header(&p));
        if model.projects.is_empty() {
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
        if filtering {
            let mut any = false;
            for project in &model.projects {
                let total = project.repositories.len();
                let kept: Vec<&TreeNode> = project
                    .repositories
                    .iter()
                    .filter(|repo| matches_repository(repo, self.query()))
                    .collect();
                any |= !kept.is_empty();
                list = list
                    .child(self.project(project, &p))
                    .child(self.all_repositories_row(project, &p, cx))
                    .child(
                        div()
                            .pl(px(tree_indent(0)))
                            .pr(px(14.))
                            .pb(px(2.))
                            .t_caption()
                            .text_color(p.ink_faint)
                            .child(text(repositories_line(kept.len(), total))),
                    );
                let rows = div().pt(px(2.)).pb(px(4.)).flex().flex_col().children(
                    kept.into_iter()
                        .map(|repo| self.repository_row(project, repo, &p)),
                );
                list = list.child(rows);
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
        } else {
            for project in &model.projects {
                list = list
                    .child(self.project(project, &p))
                    .child(self.all_repositories_row(project, &p, cx));
                let rows = div().pt(px(2.)).flex().flex_col().children(
                    project
                        .repositories
                        .iter()
                        .map(|repo| self.repository_row(project, repo, &p)),
                );
                list = list.child(rows);
                if !project.tree.is_empty() {
                    list = list.child(self.folders_row(project, &p, cx));
                }
                if self.folders.contains(&project.id) {
                    let tree = div().flex().flex_col().children(
                        project
                            .tree
                            .iter()
                            .map(|row| self.tree_row(project, row, &p)),
                    );
                    list = list.child(tree);
                }
            }
        }
        list
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;

    use gpui_kit::{Bounds, Entity, Modifiers, Pixels, TestAppContext, VisualTestContext};
    use panoptes_core::model::{ProjectId, TreeNode};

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

    /// A repository row in the flat list, named by its path relative to the
    /// project folder.
    fn repository(path: &str, name: &str) -> TreeNode {
        TreeNode {
            path: PathBuf::from(path),
            name: name.into(),
            is_git: true,
            has_children: false,
        }
    }

    /// The prototype project with the repositories inside it, one of which
    /// only the filter lists.
    fn with_repositories() -> SidebarModel {
        let mut model = model(&[]);
        model.projects[0].repositories.push(repository(
            "/Users/uros/code/brenock/brenock.vendor",
            "brenock.vendor",
        ));
        model
    }

    fn project() -> ProjectId {
        fixtures::project().id
    }

    /// The current project's flat row for `path`, and its tree row and
    /// disclosure triangle.
    fn repo_row(path: &str) -> String {
        repository_selector(&project(), Path::new(path))
    }

    fn tree_row_selector(path: &str) -> String {
        tree_selector(&project(), Path::new(path))
    }

    fn twisty_row(path: &str) -> String {
        twisty_selector(&project(), Path::new(path))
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

        /// One physical press: GPUI turns a focused clickable row's KeyUp
        /// into a click, so the test dispatches both halves.
        fn press(&mut self, key: &'static str) {
            let keystroke = Keystroke::parse(key).unwrap();
            self.cx.simulate_event(KeyDownEvent {
                keystroke: keystroke.clone(),
                is_held: false,
                prefer_character_input: false,
            });
            self.cx.simulate_event(KeyUpEvent { keystroke });
            self.cx.run_until_parked();
        }

        fn shown(&mut self, selector: &str) -> bool {
            let selector: &'static str = Box::leak(selector.to_string().into_boxed_str());
            self.cx.run_until_parked();
            self.cx.debug_bounds(selector).is_some()
        }

        /// Whether the text node showing exactly `content` is drawn.
        fn text_shown(&mut self, content: &str) -> bool {
            self.shown(&format!("text:{content}"))
        }

        fn focused(&mut self, key: &str) -> bool {
            let sidebar = self.sidebar.clone();
            self.cx.update(|window, cx| {
                sidebar
                    .read(cx)
                    .focus_of(key)
                    .is_some_and(|handle| handle.is_focused(window))
            })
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

        fn filter_focused(&mut self) -> bool {
            let sidebar = self.sidebar.clone();
            self.cx
                .update(|window, cx| sidebar.read(cx).filter_focused(window, cx))
        }

        fn query(&mut self) -> String {
            let sidebar = self.sidebar.clone();
            self.cx.update(|_, cx| sidebar.read(cx).query().to_string())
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

        fn clear_query(&mut self) {
            let sidebar = self.sidebar.clone();
            self.cx.update(|window, cx| {
                sidebar.update(cx, |sidebar, cx| sidebar.clear_query(window, cx));
            });
            self.cx.run_until_parked();
        }

        fn set_model(&mut self, model: SidebarModel) {
            let sidebar = self.sidebar.clone();
            self.cx.update(|_, cx| {
                sidebar.update(cx, |sidebar, cx| sidebar.set_model(model, cx));
            });
            self.cx.run_until_parked();
        }

        /// Opens the current project's folder tree.
        fn open_folders(&mut self) {
            self.click("sidebar-folders-p1");
        }
    }

    #[::core::prelude::v1::test]
    fn counts_are_pluralised() {
        assert_eq!(plural(1, "folder"), "1 folder");
        assert_eq!(plural(0, "folder"), "0 folders");
        assert_eq!(plural(2, "folder"), "2 folders");
    }

    #[::core::prelude::v1::test]
    fn the_filter_and_repository_lines_count_what_is_on_show() {
        assert_eq!(all_repositories_line(3), "All repositories · 3");
        assert_eq!(all_repositories_line(0), "All repositories · 0");
        assert_eq!(repositories_line(1, 3), "1 of 3 repositories");
        assert_eq!(repositories_line(0, 2), "0 of 2 repositories");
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
    fn only_the_current_project_can_mark_a_repository_selected() {
        let mut model = model(&[]);
        let path = PathBuf::from(PROTOTYPES);
        assert!(row_selected(&model.projects[0], Some(&path), &path));
        assert!(!row_selected(&model.projects[0], None, &path));
        let mut other = model.projects[0].clone();
        other.id = ProjectId("p2".into());
        other.current = false;
        assert!(
            !row_selected(&other, Some(&path), &path),
            "the same path in another project is not the selected one"
        );
        model.projects.push(other);
        let keys = row_keys(&model);
        for project in &model.projects {
            assert!(keys.contains(&header_key(&project.id)));
            assert!(keys.contains(&all_key(&project.id)));
            assert!(keys.contains(&folders_key(&project.id)));
            assert!(keys.contains(&repository_key(&project.id, Path::new(PANOPTES))));
            assert!(keys.contains(&tree_key(&project.id, Path::new(PANOPTES))));
        }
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
        assert!(!f.shown("sidebar-filter"));
    }

    #[::core::prelude::v1::test]
    fn a_project_shows_its_repositories_before_its_folders() {
        let mut f = window(model(&[]));
        f.bounds("sidebar-filter-kbd");
        let header = f.bounds("sidebar-project-p1");
        let all = f.bounds("sidebar-all-repos-p1");
        let flat = f.bounds(&repo_row(PANOPTES));
        let folders = f.bounds("sidebar-folders-p1");
        assert!(header.origin.y < all.origin.y);
        assert!(all.origin.y < flat.origin.y && flat.origin.y < folders.origin.y);
        assert!(f.text_shown("All repositories · 2"));
        assert!(!f.shown(&tree_row_selector(PANOPTES)));
        assert!(
            f.shown("sidebar-selected-p1-all"),
            "every repository is the selection until one is picked"
        );
        assert!(!f.shown(&format!("sidebar-selected-p1-repo:{PANOPTES}")));
    }

    #[::core::prelude::v1::test]
    fn the_folders_disclosure_shows_the_tree_and_keeps_expanding() {
        let mut f = window(model(&[]));
        assert!(!f.shown(&tree_row_selector(PANOPTES)));
        f.open_folders();
        assert!(f.shown(&tree_row_selector(PANOPTES)));
        assert!(f.text_shown(FOLDERS));
        assert!(!f.shown(&tree_row_selector(&format!("{PANOPTES}/crates"))));
        f.click(&twisty_row(PANOPTES));
        f.set_model(model(&[PANOPTES]));
        assert!(f.shown(&tree_row_selector(&format!("{PANOPTES}/crates"))));
        f.click("sidebar-folders-p1");
        assert!(!f.shown(&tree_row_selector(PANOPTES)));
    }

    #[::core::prelude::v1::test]
    fn clicking_all_repositories_clears_the_query_and_selects_the_project() {
        let mut f = window(with_repositories());
        f.set_query("vendor");
        assert!(f.shown("sidebar-all-repos-p1"));
        assert!(f.text_shown("1 of 3 repositories"));
        f.click("sidebar-all-repos-p1");
        assert_eq!(f.query(), "");
        assert_eq!(*f.actions.borrow(), vec![Action::SelectProject(project())]);
        assert!(f.shown(&repo_row(PANOPTES)));
        assert!(!f.shown("sidebar-no-matches"));
    }

    #[::core::prelude::v1::test]
    fn the_flat_list_keeps_a_selected_repository_visible() {
        let mut model = model(&[]);
        model.selected_repo = Some(PathBuf::from(PROTOTYPES));
        let mut f = window(model);
        assert!(f.shown(&repo_row(PROTOTYPES)));
        assert!(f.shown(&format!("sidebar-selected-p1-repo:{PROTOTYPES}")));
        assert!(!f.shown("sidebar-selected-p1-all"));
        assert!(!f.shown(&tree_row_selector(PROTOTYPES)));
    }

    #[::core::prelude::v1::test]
    fn another_projects_same_repository_is_never_marked_selected() {
        let mut model = model(&[]);
        model.selected_repo = Some(PathBuf::from(PROTOTYPES));
        let mut other = model.projects[0].clone();
        other.id = ProjectId("p2".into());
        other.name = "other".into();
        other.current = false;
        model.projects.push(other);
        let mut f = window(model);
        f.open_folders();
        f.click("sidebar-folders-p2");
        assert!(f.shown(&repo_row(PROTOTYPES)));
        assert!(f.shown(&tree_row_selector(PROTOTYPES)));
        assert!(f.shown(&format!("sidebar-selected-p1-repo:{PROTOTYPES}")));
        assert!(
            !f.shown(&format!("sidebar-selected-p2-repo:{PROTOTYPES}")),
            "the flat row of another project is not selected"
        );
        assert!(
            !f.shown(&format!("sidebar-selected-p2-tree:{PROTOTYPES}")),
            "the tree row of another project is not selected"
        );
        assert!(f.shown(&format!("sidebar-selected-p1-tree:{PROTOTYPES}")));
    }

    #[::core::prelude::v1::test]
    fn the_same_repository_path_in_two_projects_keeps_its_own_row() {
        let mut model = model(&[]);
        let mut other = model.projects[0].clone();
        other.id = ProjectId("p2".into());
        other.name = "other".into();
        other.current = false;
        model.projects.push(other);
        let path = Path::new(PANOPTES);
        let p1 = repository_selector(&model.projects[0].id, path);
        let p2 = repository_selector(&model.projects[1].id, path);
        assert_ne!(p1, p2, "the project is part of the row's name");
        assert_ne!(
            tree_selector(&model.projects[0].id, path),
            tree_selector(&model.projects[1].id, path)
        );
        assert_ne!(
            twisty_selector(&model.projects[0].id, path),
            twisty_selector(&model.projects[1].id, path)
        );
        let mut f = window(model);
        assert!(f.shown(&p1));
        assert!(f.shown(&p2));
    }

    #[::core::prelude::v1::test]
    fn the_filter_shows_only_matching_repositories() {
        let mut f = window(with_repositories());
        f.bounds("sidebar-filter");
        f.focus_filter();
        assert!(f.filter_focused());
        f.cx.simulate_input("vendor");
        f.cx.run_until_parked();
        assert!(f.shown(&repo_row("/Users/uros/code/brenock/brenock.vendor")));
        assert!(!f.shown(&repo_row(PANOPTES)));
        assert!(!f.shown(&repo_row(PROTOTYPES)));
        assert!(!f.shown(&tree_row_selector(PANOPTES)));
        assert!(!f.shown("sidebar-no-matches"));
        assert!(f.shown("sidebar-project-p1"));
        assert!(f.text_shown("1 of 3 repositories"));
        f.click(&repo_row("/Users/uros/code/brenock/brenock.vendor"));
        assert_eq!(
            *f.actions.borrow(),
            vec![Action::SelectRepository {
                project: project(),
                repo: PathBuf::from("/Users/uros/code/brenock/brenock.vendor"),
            }]
        );
    }

    #[::core::prelude::v1::test]
    fn a_filter_with_no_match_keeps_the_headers_and_says_so() {
        let mut f = window(with_repositories());
        f.focus_filter();
        f.cx.simulate_input("nothing like this");
        f.cx.run_until_parked();
        assert!(f.shown("sidebar-no-matches"));
        assert!(f.shown("sidebar-project-p1"));
        assert!(f.text_shown("0 of 3 repositories"));
        assert!(!f.shown(&repo_row(PANOPTES)));
        assert!(
            f.shown("sidebar-all-repos-p1"),
            "the way back to every repository stays on show"
        );
    }

    #[::core::prelude::v1::test]
    fn clearing_the_filter_brings_the_tree_back() {
        let mut f = window(with_repositories());
        f.open_folders();
        f.set_query("panoptes");
        assert!(f.shown(&repo_row(PANOPTES)));
        assert!(!f.shown(&tree_row_selector(PANOPTES)));
        f.clear_query();
        assert!(f.shown(&tree_row_selector(PANOPTES)));
        assert!(f.shown("sidebar-filter"));
        assert_eq!(f.query(), "");
    }

    #[::core::prelude::v1::test]
    fn clicks_dispatch_their_actions() {
        let mut f = window(model(&[]));
        f.open_folders();
        f.click(&repo_row(PANOPTES));
        f.click(&repo_row(PROTOTYPES));
        f.click(&tree_row_selector(PANOPTES));
        f.click(&twisty_row(PANOPTES));
        f.click("sidebar-all-repos-p1");
        f.click("sidebar-project-p1");
        f.click("sidebar-new-project");
        let id = project();
        assert_eq!(
            *f.actions.borrow(),
            vec![
                Action::SelectRepository {
                    project: id.clone(),
                    repo: PathBuf::from(PANOPTES),
                },
                Action::SelectRepository {
                    project: id.clone(),
                    repo: PathBuf::from(PROTOTYPES),
                },
                Action::SelectRepository {
                    project: id.clone(),
                    repo: PathBuf::from(PANOPTES),
                },
                Action::ToggleTree(PathBuf::from(PANOPTES)),
                Action::SelectProject(id.clone()),
                Action::SelectProject(id),
                Action::OpenNewProject,
            ]
        );
    }

    #[::core::prelude::v1::test]
    fn the_toggled_row_keeps_the_focus() {
        let mut f = window(model(&[]));
        f.open_folders();
        f.click(&twisty_row(PANOPTES));
        assert!(f.focused(&tree_key(&project(), Path::new(PANOPTES))));
        f.set_model(model(&[PANOPTES]));
        f.bounds(&tree_row_selector(&format!("{PANOPTES}/crates")));
        assert!(f.focused(&tree_key(&project(), Path::new(PANOPTES))));
    }

    #[::core::prelude::v1::test]
    fn enter_on_a_focused_folder_row_toggles_it_once() {
        let mut f = window(model(&[PANOPTES]));
        f.open_folders();
        let crates = tree_row_selector(&format!("{PANOPTES}/crates"));
        f.click(&crates);
        assert!(f.focused(&tree_key(
            &project(),
            Path::new(&format!("{PANOPTES}/crates"))
        )));
        f.actions.borrow_mut().clear();
        f.press("enter");
        let toggle = Action::ToggleTree(PathBuf::from(format!("{PANOPTES}/crates")));
        assert_eq!(
            *f.actions.borrow(),
            vec![toggle],
            "one Enter press toggles the folder once"
        );
    }

    #[::core::prelude::v1::test]
    fn enter_and_space_activate_a_focused_repository_row_once_each() {
        let mut f = window(model(&[]));
        let selector = repo_row(PANOPTES);
        f.click(&selector);
        assert!(f.focused(&repository_key(&project(), Path::new(PANOPTES))));
        f.actions.borrow_mut().clear();
        f.press("enter");
        f.press("space");
        let select = Action::SelectRepository {
            project: project(),
            repo: PathBuf::from(PANOPTES),
        };
        assert_eq!(
            *f.actions.borrow(),
            vec![select.clone(), select],
            "each physical press activates the row once"
        );
    }

    #[::core::prelude::v1::test]
    fn tab_reaches_the_sidebar_controls() {
        let mut f = window(model(&[]));
        f.cx.update(|window, cx| window.blur(cx));
        f.cx.run_until_parked();
        let (mut repo, mut all, mut folders) = (false, false, false);
        for _ in 0..128 {
            f.cx.update(|window, cx| window.focus_next(cx));
            f.cx.run_until_parked();
            repo |= f.focused(&repository_key(&project(), Path::new(PANOPTES)));
            all |= f.focused(&all_key(&project()));
            folders |= f.focused(&folders_key(&project()));
        }
        assert!(repo, "Tab reaches a repository row");
        assert!(all, "Tab reaches All repositories");
        assert!(folders, "Tab reaches the Folders disclosure");
    }

    #[::core::prelude::v1::test]
    fn the_filter_can_be_focused_and_the_folders_opened_by_keyboard() {
        let mut f = window(model(&[]));
        assert!(!f.filter_focused());
        let sidebar = f.sidebar.clone();
        f.cx.update(|window, cx| {
            sidebar.update(cx, |sidebar, cx| sidebar.focus_filter(window, cx));
        });
        f.cx.run_until_parked();
        assert!(f.filter_focused());
        f.click("sidebar-folders-p1");
        assert!(f.focused(&folders_key(&project())));
        assert!(f.shown(&tree_row_selector(PANOPTES)));
    }
}
