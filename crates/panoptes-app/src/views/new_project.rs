//! The new-project view: add the folders a project's agents work in, name
//! it, and create it.
//!
//! Call [`init`] once to bind its keys. Build the view with
//! `cx.new(|cx| NewProjectView::new(dispatch, window, cx))`. Add folders (or
//! ⌘O) opens the system folder picker; every folder picked is listed and
//! checked, and a click unchecks it. The view dispatches
//! [`Action::CreateProject`] on ⌘↵ or Create project, and
//! [`Action::LeaveNewProject`] on Esc or Back.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{Input, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ds::{self, Button, RADIUS_SM, Type as _};
use crate::state::{Action, Dispatch};
use crate::theme::{Palette, PaletteExt as _};
use crate::zoom::px;

actions!(new_project, [Create, Leave, AddFolders]);

/// The key context the view's bindings live in.
const CONTEXT: &str = "NewProject";

/// Binds ⌘↵, ⌘O and Esc inside the view.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-enter", Create, Some(CONTEXT)),
        KeyBinding::new("cmd-o", AddFolders, Some(CONTEXT)),
        KeyBinding::new("escape", Leave, Some(CONTEXT)),
    ]);
}

/// What the folder picker asks for: one or more folders, no files.
pub fn picker_options() -> PathPromptOptions {
    PathPromptOptions {
        files: false,
        directories: true,
        multiple: true,
        prompt: Some("Add".into()),
    }
}

/// A folder's last path component, or the whole path when it has none.
pub fn base_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// The project's name: what was typed, trimmed, or else the first checked
/// folder's base name. `None` while nothing is checked.
pub fn project_name(typed: &str, checked: &[PathBuf]) -> Option<String> {
    let first = checked.first()?;
    let typed = typed.trim();
    Some(if typed.is_empty() {
        base_name(first)
    } else {
        typed.to_string()
    })
}

/// Checks a folder that is not checked, unchecks one that is.
pub fn toggle(checked: &mut Vec<PathBuf>, path: &Path) {
    match checked.iter().position(|p| p == path) {
        Some(at) => {
            checked.remove(at);
        }
        None => checked.push(path.to_path_buf()),
    }
}

/// Adds the picked folders to the list, each once, and checks them all.
pub fn add_picked(listed: &mut Vec<PathBuf>, checked: &mut Vec<PathBuf>, picked: Vec<PathBuf>) {
    for path in picked {
        if !listed.contains(&path) {
            listed.push(path.clone());
        }
        if !checked.contains(&path) {
            checked.push(path);
        }
    }
}

/// The new-project form, centred in the main area.
pub struct NewProjectView {
    dispatch: Dispatch,
    focus: FocusHandle,
    name: Entity<InputState>,
    /// Every folder picked so far, in the order picked.
    listed: Vec<PathBuf>,
    /// The listed folders that go into the project, in the order checked.
    checked: Vec<PathBuf>,
}

impl NewProjectView {
    /// An empty form, focused so its keys work at once.
    pub fn new(dispatch: Dispatch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx));
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            dispatch,
            focus,
            name,
            listed: Vec::new(),
            checked: Vec::new(),
        }
    }

    /// What ⌘↵ dispatches, once something is checked.
    fn creation(&self, cx: &App) -> Option<Action> {
        let name = project_name(&self.name.read(cx).value(), &self.checked)?;
        let folders = self.checked.clone();
        Some(Action::CreateProject { name, folders })
    }

    /// Opens the system folder picker; the folders picked are added.
    fn pick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(picker_options());
        cx.spawn_in(window, async move |this, cx| {
            let Ok(Ok(Some(paths))) = picked.await else {
                return;
            };
            let _ = this.update_in(cx, |view, window, cx| view.add(paths, window, cx));
        })
        .detach();
    }

    fn add(&mut self, picked: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        add_picked(&mut self.listed, &mut self.checked, picked);
        self.name_changed(window, cx);
    }

    fn toggle(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        toggle(&mut self.checked, path);
        self.name_changed(window, cx);
    }

    /// Shows the default name as the name field's placeholder.
    fn name_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let placeholder = project_name("", &self.checked)
            .map(|name| format!("name: {name}"))
            .unwrap_or_default();
        self.name
            .update(cx, |n, cx| n.set_placeholder(placeholder, window, cx));
        cx.notify();
    }

    fn row(&self, path: &Path, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let path = path.to_path_buf();
        let this = cx.entity().downgrade();
        let selector = format!("folder:{}", path.display());
        let checkbox = ds::checkbox(
            SharedString::from(selector.clone()),
            self.checked.contains(&path),
            base_name(&path),
            Some(path.display().to_string().into()),
            false,
            p,
            move |_, window, cx| {
                let _ = this.update(cx, |view, cx| view.toggle(&path, window, cx));
            },
        );
        let hover = p.surface_raised;
        div()
            .debug_selector(move || selector)
            .child(
                checkbox
                    .w_full()
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(RADIUS_SM))
                    .hover(move |s| s.bg(hover)),
            )
            .into_any_element()
    }

    /// The name field once something is checked, else a quiet note.
    fn name_field(&self, p: &Palette) -> Div {
        if self.checked.is_empty() {
            return div()
                .flex_1()
                .t_small()
                .text_color(p.ink_faint)
                .child("nothing checked yet");
        }
        ds::input_frame(ds::FieldState::default(), p)
            .flex_1()
            .child(div().flex_1().child(field(&self.name)))
    }

    fn add_button(&self, cx: &Context<Self>) -> Div {
        let this = cx.entity().downgrade();
        let add = Button::new("add-folders")
            .label("Add folders…")
            .kbd(&["⌘O"])
            .on_click(move |_, window, cx| {
                let _ = this.update(cx, |view, cx| view.pick(window, cx));
            });
        div().debug_selector(|| "add-folders".into()).child(add)
    }

    fn buttons(&self, cx: &Context<Self>) -> Div {
        let (this, dispatch) = (cx.entity().downgrade(), self.dispatch.clone());
        let create = Button::new("create-project")
            .primary()
            .label("Create project")
            .kbd(&["⌘↵"])
            .disabled(self.checked.is_empty())
            .on_click(move |_, window, cx| {
                if let Some(action) = this.upgrade().and_then(|v| v.read(cx).creation(cx)) {
                    dispatch(action, window, cx);
                }
            });
        let dispatch = self.dispatch.clone();
        let back = Button::new("back")
            .label("Back")
            .on_click(move |_, window, cx| dispatch(Action::LeaveNewProject, window, cx));
        ds::h_flex_gap(8.)
            .child(
                div()
                    .debug_selector(|| "create-project".into())
                    .child(create),
            )
            .child(div().debug_selector(|| "back".into()).child(back))
    }
}

fn field(state: &Entity<InputState>) -> Input {
    Input::new(state).appearance(false).t_body()
}

impl Render for NewProjectView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        let rows: Vec<AnyElement> = self
            .listed
            .iter()
            .map(|path| self.row(path, &p, cx))
            .collect();
        let empty = rows.is_empty();
        let this = cx.entity().downgrade();
        let dispatch = self.dispatch.clone();
        let leave = self.dispatch.clone();
        let picker = cx.entity().downgrade();
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(move |_: &Create, window, cx| {
                if let Some(action) = this.upgrade().and_then(|v| v.read(cx).creation(cx)) {
                    dispatch(action, window, cx);
                }
            })
            .on_action(move |_: &AddFolders, window, cx| {
                let _ = picker.update(cx, |view, cx| view.pick(window, cx));
            })
            .on_action(move |_: &Leave, window, cx| leave(Action::LeaveNewProject, window, cx))
            .size_full()
            .flex()
            .justify_center()
            .pt(px(48.))
            .child(
                ds::v_flex_gap(0.)
                    .w(px(560.))
                    .items_center()
                    .child(
                        div()
                            .mb(px(6.))
                            .t_hero()
                            .text_color(p.ink)
                            .child("New project"),
                    )
                    .child(
                        div()
                            .mb(px(18.))
                            .t_prose()
                            .text_color(p.ink_muted)
                            .child("Add the folders your agents work in."),
                    )
                    .child(self.add_button(cx))
                    .child(
                        div()
                            .id("folders")
                            .w_full()
                            .mt(px(8.))
                            .max_h(px(360.))
                            .overflow_y_scroll()
                            .children(rows)
                            .when(empty, |el| {
                                el.child(
                                    div()
                                        .debug_selector(|| "no-folders".into())
                                        .px(px(12.))
                                        .py(px(10.))
                                        .t_small()
                                        .text_color(p.ink_faint)
                                        .text_center()
                                        .child("No folders added yet."),
                                )
                            }),
                    )
                    .child(
                        ds::h_flex_gap(8.)
                            .w_full()
                            .mt(px(14.))
                            .child(self.name_field(&p))
                            .child(self.buttons(cx)),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::fixtures::{PANOPTES, PROTOTYPES};
    use crate::state::Action;

    #[::core::prelude::v1::test]
    fn the_name_defaults_to_the_first_checked_folder() {
        let checked = vec![PathBuf::from(PROTOTYPES), PathBuf::from(PANOPTES)];
        assert_eq!(project_name("", &[]), None);
        assert_eq!(project_name("x", &[]), None);
        assert_eq!(
            project_name("   ", &checked).as_deref(),
            Some("brenock.one.prototypes")
        );
        assert_eq!(project_name(" mine ", &checked).as_deref(), Some("mine"));
        assert_eq!(base_name(Path::new("/")), "/");
    }

    #[::core::prelude::v1::test]
    fn toggle_checks_then_unchecks() {
        let mut checked = Vec::new();
        toggle(&mut checked, Path::new(PANOPTES));
        assert_eq!(checked, vec![PathBuf::from(PANOPTES)]);
        toggle(&mut checked, Path::new(PANOPTES));
        assert!(checked.is_empty());
    }

    #[::core::prelude::v1::test]
    fn picked_folders_are_listed_once_and_checked() {
        let (mut listed, mut checked) = (Vec::new(), Vec::new());
        add_picked(&mut listed, &mut checked, vec![PathBuf::from(PANOPTES)]);
        toggle(&mut checked, Path::new(PANOPTES));
        add_picked(
            &mut listed,
            &mut checked,
            vec![PathBuf::from(PROTOTYPES), PathBuf::from(PANOPTES)],
        );
        assert_eq!(
            listed,
            vec![PathBuf::from(PANOPTES), PathBuf::from(PROTOTYPES)]
        );
        assert_eq!(
            checked,
            vec![PathBuf::from(PROTOTYPES), PathBuf::from(PANOPTES)]
        );
    }

    #[::core::prelude::v1::test]
    fn the_picker_asks_for_several_folders_and_no_files() {
        let options = picker_options();
        assert!(options.directories && options.multiple && !options.files);
    }

    struct Fixture {
        view: Entity<NewProjectView>,
        cx: VisualTestContext,
        actions: Rc<RefCell<Vec<Action>>>,
    }

    fn window() -> Fixture {
        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx, None);
            super::init(cx);
        });
        let actions = Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| seen.borrow_mut().push(action));
        let (view, cx) =
            app.add_window_view(|window, cx| NewProjectView::new(dispatch, window, cx));
        let cx = cx.clone();
        cx.run_until_parked();
        Fixture { view, cx, actions }
    }

    impl Fixture {
        fn shown(&mut self, selector: &'static str) -> bool {
            self.cx.run_until_parked();
            self.cx.debug_bounds(selector).is_some()
        }

        fn checked(&mut self) -> Vec<PathBuf> {
            self.view.read_with(&self.cx, |v, _| v.checked.clone())
        }

        fn click(&mut self, selector: &'static str) {
            self.cx.run_until_parked();
            let at = self.cx.debug_bounds(selector).expect("rendered").center();
            self.cx.simulate_click(at, Modifiers::none());
            self.cx.run_until_parked();
        }

        /// Answers the open folder picker with `paths`.
        fn pick(&mut self, paths: &[&str]) {
            self.cx.run_until_parked();
            assert!(self.cx.did_prompt_for_paths(), "the picker is open");
            let paths: Vec<PathBuf> = paths.iter().map(PathBuf::from).collect();
            self.cx.simulate_path_prompt_response(move |_| Some(paths));
            self.cx.run_until_parked();
        }

        /// One physical press: GPUI turns a focused button's KeyUp into a
        /// click, so the test dispatches both halves.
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
    }

    #[::core::prelude::v1::test]
    fn the_button_opens_the_picker_and_lists_the_picked_folders() {
        let mut f = window();
        assert!(f.shown("no-folders"));
        f.click("add-folders");
        f.pick(&[PROTOTYPES, PANOPTES]);
        assert!(!f.shown("no-folders"));
        assert!(f.shown("folder:/Users/uros/code/personal/panoptes"));
        assert_eq!(
            f.checked(),
            vec![PathBuf::from(PROTOTYPES), PathBuf::from(PANOPTES)]
        );
    }

    #[::core::prelude::v1::test]
    fn a_cancelled_picker_adds_nothing() {
        let mut f = window();
        f.cx.simulate_keystrokes("cmd-o");
        f.cx.run_until_parked();
        assert!(f.cx.did_prompt_for_paths());
        f.cx.simulate_path_prompt_response(|_| None);
        assert!(f.shown("no-folders"));
        assert!(f.checked().is_empty());
    }

    #[::core::prelude::v1::test]
    fn clicking_a_row_unchecks_it_and_keeps_it_listed() {
        let mut f = window();
        f.cx.simulate_keystrokes("cmd-o");
        f.pick(&[PANOPTES]);
        f.click("folder:/Users/uros/code/personal/panoptes");
        assert!(f.checked().is_empty());
        assert!(f.shown("folder:/Users/uros/code/personal/panoptes"));
        f.click("folder:/Users/uros/code/personal/panoptes");
        assert_eq!(f.checked(), vec![PathBuf::from(PANOPTES)]);
    }

    #[::core::prelude::v1::test]
    fn cmd_enter_creates_the_project_with_the_default_name() {
        let mut f = window();
        f.cx.simulate_keystrokes("cmd-enter");
        f.cx.run_until_parked();
        assert!(f.actions.borrow().is_empty(), "nothing checked yet");
        f.click("add-folders");
        f.pick(&[PROTOTYPES, PANOPTES]);
        f.cx.simulate_keystrokes("cmd-enter");
        f.cx.run_until_parked();
        assert_eq!(
            *f.actions.borrow(),
            vec![Action::CreateProject {
                name: "brenock.one.prototypes".into(),
                folders: vec![PathBuf::from(PROTOTYPES), PathBuf::from(PANOPTES)],
            }]
        );
    }

    #[::core::prelude::v1::test]
    fn the_button_creates_the_project_with_the_typed_name() {
        let mut f = window();
        f.click("create-project");
        assert!(f.actions.borrow().is_empty(), "the button is disabled");
        f.click("add-folders");
        f.pick(&[PANOPTES]);
        f.view.update_in(&mut f.cx, |v, window, cx| {
            let focus = v.name.read(cx).focus_handle(cx);
            window.focus(&focus, cx);
        });
        f.cx.simulate_input("  watchroom ");
        f.click("create-project");
        assert_eq!(
            *f.actions.borrow(),
            vec![Action::CreateProject {
                name: "watchroom".into(),
                folders: vec![PathBuf::from(PANOPTES)],
            }]
        );
    }

    #[::core::prelude::v1::test]
    fn one_press_on_create_creates_one_project() {
        let mut f = window();
        f.click("add-folders");
        f.pick(&[PANOPTES]);
        let handle =
            f.cx.update(|_, cx| ds::button_focus_handle("create-project", cx))
                .expect("the Create project button");
        f.cx.update(|window, cx| window.focus(&handle, cx));
        f.cx.run_until_parked();
        f.press("enter");
        assert_eq!(
            *f.actions.borrow(),
            vec![Action::CreateProject {
                name: "panoptes".into(),
                folders: vec![PathBuf::from(PANOPTES)],
            }],
            "one press creates once"
        );
    }

    #[::core::prelude::v1::test]
    fn escape_and_back_leave() {
        let mut f = window();
        f.cx.simulate_keystrokes("escape");
        f.cx.run_until_parked();
        f.click("back");
        assert_eq!(
            *f.actions.borrow(),
            vec![Action::LeaveNewProject, Action::LeaveNewProject]
        );
    }
}
