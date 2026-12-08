//! The new-project view: check the folders a project's agents work in, name
//! it, and create it.
//!
//! Call [`init`] once to bind its keys. Build the view with
//! `cx.new(|cx| NewProjectView::new(model, dispatch, window, cx))` and hand
//! it a fresh [`NewProjectModel`] with `set_model(model, cx)`; the view keeps
//! its own query, checked folders and typed name across models. It
//! dispatches [`Action::CreateProject`] on ⌘↵ or Create project, and
//! [`Action::LeaveNewProject`] on Esc or Back. Typing in the search filters
//! the folders; Enter there checks the first match and clears the query.

use std::path::{Path, PathBuf};

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::model::{KnownFolder, SessionState};

use crate::ds::{self, Button, RADIUS_SM, Type as _};
use crate::state::{Action, Dispatch, NewProjectModel};
use crate::theme::{Palette, PaletteExt as _};
use crate::views::optic::optic;
use crate::zoom::px;

actions!(new_project, [Create, Leave]);

/// The key context the view's bindings live in.
const CONTEXT: &str = "NewProject";

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// Binds ⌘↵ and Esc inside the view.
pub fn init(cx: &mut App) {
    cx.bind_keys([
        KeyBinding::new("cmd-enter", Create, Some(CONTEXT)),
        KeyBinding::new("escape", Leave, Some(CONTEXT)),
    ]);
}

/// The folders whose path contains the query, case-insensitively, in the
/// model's order. A blank query matches every folder.
pub fn filter_folders<'a>(folders: &'a [KnownFolder], query: &str) -> Vec<&'a KnownFolder> {
    let query = query.trim().to_lowercase();
    folders
        .iter()
        .filter(|f| f.path.to_string_lossy().to_lowercase().contains(&query))
        .collect()
}

/// A folder's last path component, or the whole path when it has none.
pub fn base_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

/// "today", "yesterday" or a date like "Oct 22", counted in UTC days from
/// `now`. Both are Unix milliseconds.
pub fn day_label(time: i64, now: i64) -> String {
    let (day, today) = (time.div_euclid(DAY_MS), now.div_euclid(DAY_MS));
    match today - day {
        0 => "today".into(),
        1 => "yesterday".into(),
        _ => {
            let (month, day) = month_day(day);
            format!("{} {day}", MONTHS[month as usize - 1])
        }
    }
}

/// The month (1 to 12) and day of a count of days since 1970-01-01, by
/// Howard Hinnant's civil-from-days algorithm.
fn month_day(days: i64) -> (i64, i64) {
    let doe = (days + 719_468).rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (month, day)
}

/// "1 session" or "N sessions".
pub fn session_count(n: u32) -> String {
    format!("{n} session{}", if n == 1 { "" } else { "s" })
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

/// The live line under the form, for `sessions` sessions in `folders`
/// checked folders.
pub fn sessions_line(sessions: u32, folders: usize) -> String {
    let plural = if sessions == 1 { "" } else { "s" };
    let place = if folders == 1 {
        "this folder".to_string()
    } else {
        format!("these {folders} folders")
    };
    format!("{sessions} Pi session{plural} already ran in {place}")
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

/// The new-project form, centred in the main area.
pub struct NewProjectView {
    model: NewProjectModel,
    dispatch: Dispatch,
    focus: FocusHandle,
    search: Entity<InputState>,
    name: Entity<InputState>,
    checked: Vec<PathBuf>,
}

impl NewProjectView {
    /// The form over `model`'s folders, with the search focused.
    pub fn new(
        model: NewProjectModel,
        dispatch: Dispatch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let placeholder = format!("search {} folders", model.folders.len());
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
        cx.subscribe_in(&search, window, |this, _, event, window, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter {
                secondary: false, ..
            } => this.check_first(window, cx),
            _ => {}
        })
        .detach();
        let name = cx.new(|cx| InputState::new(window, cx));
        search.update(cx, |s, cx| s.focus(window, cx));
        Self {
            model,
            dispatch,
            focus: cx.focus_handle(),
            search,
            name,
            checked: Vec::new(),
        }
    }

    /// Shows a newer model, keeping the query, checks and name.
    pub fn set_model(&mut self, model: NewProjectModel, cx: &mut Context<Self>) {
        self.model = model;
        cx.notify();
    }

    fn visible(&self, cx: &App) -> Vec<KnownFolder> {
        let query = self.search.read(cx).value();
        filter_folders(&self.model.folders, &query)
            .into_iter()
            .cloned()
            .collect()
    }

    fn line(&self) -> Option<String> {
        (!self.checked.is_empty()).then(|| {
            let sessions = (self.model.count_sessions)(&self.checked);
            sessions_line(sessions, self.checked.len())
        })
    }

    /// What ⌘↵ dispatches, once something is checked.
    fn creation(&self, cx: &App) -> Option<Action> {
        let name = project_name(&self.name.read(cx).value(), &self.checked)?;
        let folders = self.checked.clone();
        Some(Action::CreateProject { name, folders })
    }

    fn toggle(&mut self, path: &Path, window: &mut Window, cx: &mut Context<Self>) {
        toggle(&mut self.checked, path);
        let placeholder = project_name("", &self.checked)
            .map(|name| format!("name: {name}"))
            .unwrap_or_default();
        self.name
            .update(cx, |n, cx| n.set_placeholder(placeholder, window, cx));
        cx.notify();
    }

    /// Enter in the search: check the first match and clear the query.
    fn check_first(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(first) = self.visible(cx).into_iter().next() else {
            return;
        };
        if !self.checked.contains(&first.path) {
            self.toggle(&first.path, window, cx);
        }
        self.search.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn row(&self, folder: &KnownFolder, p: &Palette, cx: &Context<Self>) -> AnyElement {
        let path = folder.path.clone();
        let this = cx.entity().downgrade();
        let selector = format!("folder:{}", path.display());
        let meta = div()
            .ml_auto()
            .flex_none()
            .flex()
            .flex_col()
            .items_end()
            .t_small()
            .text_color(p.ink_faint)
            .child(session_count(folder.session_count))
            .child(day_label(folder.last_active, self.model.now));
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
                    .hover(move |s| s.bg(hover))
                    .child(meta),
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
            .visible(cx)
            .iter()
            .map(|f| self.row(f, &p, cx))
            .collect();
        let empty = rows.is_empty();
        let this = cx.entity().downgrade();
        let dispatch = self.dispatch.clone();
        let leave = self.dispatch.clone();
        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(move |_: &Create, window, cx| {
                if let Some(action) = this.upgrade().and_then(|v| v.read(cx).creation(cx)) {
                    dispatch(action, window, cx);
                }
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
                    .child(optic(SessionState::Idle, 56.))
                    .child(
                        div()
                            .mt(px(16.))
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
                            .child("Check the folders your agents work in."),
                    )
                    .child(
                        ds::input_frame(ds::FieldState::default(), &p)
                            .w_full()
                            .child(div().flex_1().child(field(&self.search))),
                    )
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
                                        .px(px(12.))
                                        .py(px(10.))
                                        .t_small()
                                        .text_color(p.ink_faint)
                                        .child("No folder matches."),
                                )
                            }),
                    )
                    .child(
                        ds::h_flex_gap(8.)
                            .w_full()
                            .mt(px(14.))
                            .child(self.name_field(&p))
                            .child(self.buttons(cx)),
                    )
                    .children(self.line().map(|line| {
                        div()
                            .debug_selector(|| "sessions-line".into())
                            .w_full()
                            .mt(px(10.))
                            .t_small()
                            .text_color(p.ink_faint)
                            .child(line)
                    })),
            )
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::{Modifiers, TestAppContext, VisualTestContext};

    use super::*;
    use crate::fixtures::{self, PANOPTES, PROTOTYPES};
    use crate::state::Action;
    use crate::state::SessionCounter;

    /// 2026-12-08 20:00 UTC, two hours after the newest fixture folder.
    const NOW: i64 = 1_796_760_000_000;

    fn model() -> NewProjectModel {
        let folders = fixtures::folders();
        let counted = folders.clone();
        let count_sessions: SessionCounter = Rc::new(move |checked: &[PathBuf]| {
            counted
                .iter()
                .filter(|f| checked.contains(&f.path))
                .map(|f| f.session_count)
                .sum()
        });
        NewProjectModel {
            folders,
            now: NOW,
            count_sessions,
        }
    }

    #[::core::prelude::v1::test]
    fn the_filter_matches_a_case_insensitive_substring_of_the_path() {
        let folders = fixtures::folders();
        assert_eq!(filter_folders(&folders, "  ").len(), folders.len());
        let found: Vec<&Path> = filter_folders(&folders, "PANOPT")
            .iter()
            .map(|f| f.path.as_path())
            .collect();
        assert!(found.contains(&Path::new(PANOPTES)), "{found:?}");
        assert!(found.iter().all(|p| p.to_string_lossy().contains("panopt")));
        assert!(filter_folders(&folders, "no such folder").is_empty());
    }

    #[::core::prelude::v1::test]
    fn days_count_in_utc_from_now() {
        assert_eq!(day_label(NOW - 3_600_000, NOW), "today");
        // 2026-12-07 23:59 UTC is yesterday, though only 20 hours ago.
        assert_eq!(day_label(1_796_687_940_000, NOW), "yesterday");
        // 2026-10-22 12:00 UTC.
        assert_eq!(day_label(1_792_670_400_000, NOW), "Oct 22");
        assert_eq!(day_label(0, NOW), "Jan 1");
        assert_eq!(day_label(951_782_400_000, NOW), "Feb 29");
    }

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
    fn counts_and_the_live_line_read_naturally() {
        assert_eq!(session_count(1), "1 session");
        assert_eq!(session_count(27), "27 sessions");
        assert_eq!(
            sessions_line(1, 1),
            "1 Pi session already ran in this folder"
        );
        assert_eq!(
            sessions_line(28, 2),
            "28 Pi sessions already ran in these 2 folders"
        );
    }

    #[::core::prelude::v1::test]
    fn toggle_checks_then_unchecks() {
        let mut checked = Vec::new();
        toggle(&mut checked, Path::new(PANOPTES));
        assert_eq!(checked, vec![PathBuf::from(PANOPTES)]);
        toggle(&mut checked, Path::new(PANOPTES));
        assert!(checked.is_empty());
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
            app.add_window_view(|window, cx| NewProjectView::new(model(), dispatch, window, cx));
        let cx = cx.clone();
        cx.run_until_parked();
        Fixture { view, cx, actions }
    }

    impl Fixture {
        fn shown(&mut self, selector: &'static str) -> bool {
            self.cx.run_until_parked();
            self.cx.debug_bounds(selector).is_some()
        }

        fn row_shown(&mut self, path: &str) -> bool {
            let selector: &'static str = format!("folder:{path}").leak();
            self.shown(selector)
        }

        fn visible(&mut self) -> Vec<PathBuf> {
            self.view.read_with(&self.cx, |v, cx| {
                v.visible(cx).into_iter().map(|f| f.path).collect()
            })
        }

        fn line(&mut self) -> Option<String> {
            self.view.read_with(&self.cx, |v, _| v.line())
        }

        fn click(&mut self, selector: &'static str) {
            self.cx.run_until_parked();
            let at = self.cx.debug_bounds(selector).expect("rendered").center();
            self.cx.simulate_click(at, Modifiers::none());
            self.cx.run_until_parked();
        }
    }

    #[::core::prelude::v1::test]
    fn typing_filters_the_rows() {
        let mut f = window();
        assert_eq!(f.visible().len(), 26);
        f.cx.simulate_input("PROTO");
        f.cx.run_until_parked();
        assert_eq!(f.visible(), vec![PathBuf::from(PROTOTYPES)]);
        assert!(f.row_shown(PROTOTYPES));
        assert!(!f.row_shown(PANOPTES));
        assert_eq!(f.line(), None);
        assert!(!f.shown("sessions-line"));
    }

    #[::core::prelude::v1::test]
    fn enter_checks_the_first_match_and_clears_the_query() {
        let mut f = window();
        f.cx.simulate_input("personal/panoptes");
        f.cx.simulate_keystrokes("enter");
        f.cx.run_until_parked();
        assert_eq!(f.visible().len(), 26);
        assert_eq!(
            f.view.read_with(&f.cx, |v, _| v.checked.clone()),
            vec![PathBuf::from(PANOPTES)]
        );
        assert_eq!(
            f.line().as_deref(),
            Some("27 Pi sessions already ran in this folder")
        );
        assert!(f.shown("sessions-line"));
        assert!(f.actions.borrow().is_empty());
    }

    #[::core::prelude::v1::test]
    fn clicking_rows_toggles_them_and_updates_the_line() {
        let mut f = window();
        f.click("folder:/Users/uros/code/brenock/brenock.one.prototypes");
        f.click("folder:/Users/uros/code/personal/panoptes");
        assert_eq!(
            f.line().as_deref(),
            Some("28 Pi sessions already ran in these 2 folders")
        );
        f.click("folder:/Users/uros/code/personal/panoptes");
        assert_eq!(
            f.line().as_deref(),
            Some("1 Pi session already ran in this folder")
        );
    }

    #[::core::prelude::v1::test]
    fn cmd_enter_creates_the_project_with_the_default_name() {
        let mut f = window();
        f.cx.simulate_keystrokes("cmd-enter");
        f.cx.run_until_parked();
        assert!(f.actions.borrow().is_empty(), "nothing checked yet");
        f.click("folder:/Users/uros/code/brenock/brenock.one.prototypes");
        f.click("folder:/Users/uros/code/personal/panoptes");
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
        f.click("folder:/Users/uros/code/personal/panoptes");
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
