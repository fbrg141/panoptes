//! The window chrome: a 34 px title bar with the app's name and a crumb,
//! then a 260 px sidebar column beside the main area, and the toast over
//! both. ⌘N, bound here, asks for a new project from anywhere in the window.

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ds::Type as _;
use crate::state::{Action, Dispatch};
use crate::theme::PaletteExt as _;
use crate::views::toast::toast;
use crate::zoom::px;

actions!(panoptes, [NewProject]);

/// The title bar's height.
pub const TITLE_BAR: f32 = 34.;
/// The sidebar column's width.
pub const SIDEBAR: f32 = 260.;
/// Room on the title bar's left for the window's traffic lights.
pub const TRAFFIC_LIGHTS: f32 = 80.;

/// Binds the window's shortcuts. They have no key context, so they fire
/// wherever the focus is.
pub fn init(cx: &mut App) {
    cx.bind_keys([KeyBinding::new("cmd-n", NewProject, None)]);
}

/// The whole window: the title bar showing `crumb`, `sidebar` in its column,
/// `main` beside it and `toast_message` over both. ⌘N dispatches
/// [`Action::OpenNewProject`] while the focus is in the shell, so the root
/// view gives the shell its focus handle.
pub fn shell(
    crumb: impl Into<SharedString>,
    sidebar: impl IntoElement,
    main: impl IntoElement,
    toast_message: Option<SharedString>,
    dispatch: Dispatch,
    cx: &App,
) -> Div {
    let p = cx.palette();
    div()
        .relative()
        .size_full()
        .flex()
        .flex_col()
        .bg(p.bg)
        .text_color(p.ink)
        .t_body()
        .on_action(move |_: &NewProject, window, cx| dispatch(Action::OpenNewProject, window, cx))
        .child(title_bar(crumb.into(), cx))
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_row()
                .child(
                    div()
                        .debug_selector(|| "sidebar".into())
                        .flex_none()
                        .w(px(SIDEBAR))
                        .h_full()
                        .border_r_1()
                        .border_color(p.line)
                        .child(sidebar),
                )
                .child(
                    div()
                        .debug_selector(|| "main".into())
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .child(main),
                ),
        )
        .children(toast_message.map(|message| toast(message, cx)))
}

/// "Panoptes" in bold, then the crumb in muted ink. Dragging it moves the
/// window.
fn title_bar(crumb: SharedString, cx: &App) -> Div {
    let p = cx.palette();
    div()
        .debug_selector(|| "title-bar".into())
        .flex_none()
        .h(px(TITLE_BAR))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.))
        .pl(px(TRAFFIC_LIGHTS))
        .pr(px(14.))
        .border_b_1()
        .border_color(p.line)
        .window_control_area(WindowControlArea::Drag)
        .child(div().t_app_name().text_color(p.ink).child("Panoptes"))
        .child(div().text_color(p.ink_muted).child(crumb))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::rc::Rc;

    use gpui_kit::*;
    use panoptes_core::model::SessionState;

    use crate::state::{Action, Dispatch};
    use crate::views::optic::optic;
    use crate::views::welcome::welcome;

    /// The shell as `main.rs` opens it, with a running and an idle optic in
    /// the sidebar and, optionally, a toast.
    struct Root {
        focus: FocusHandle,
        dispatch: Dispatch,
        toast: Option<SharedString>,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let sidebar = div()
                .child(optic(SessionState::Running, 18.))
                .child(optic(SessionState::Idle, 18.));
            let main = welcome(false, self.dispatch.clone(), cx);
            super::shell(
                "projects",
                sidebar,
                main,
                self.toast.clone(),
                self.dispatch.clone(),
                cx,
            )
            .track_focus(&self.focus)
        }
    }

    struct Fixture {
        cx: VisualTestContext,
        actions: Rc<RefCell<Vec<Action>>>,
    }

    fn window(toast: Option<&str>) -> Fixture {
        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx, None);
            super::init(cx);
        });
        let actions = Rc::new(RefCell::new(Vec::new()));
        let seen = actions.clone();
        let dispatch: Dispatch = Rc::new(move |action, _, _| seen.borrow_mut().push(action));
        let toast = toast.map(SharedString::from);
        let (_, cx) = app.add_window_view(|window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Root {
                focus,
                dispatch,
                toast,
            }
        });
        let cx = cx.clone();
        cx.run_until_parked();
        Fixture { cx, actions }
    }

    impl Fixture {
        fn bounds(&mut self, selector: &'static str) -> Bounds<Pixels> {
            self.cx
                .debug_bounds(selector)
                .unwrap_or_else(|| panic!("{selector} is rendered"))
        }
    }

    #[::core::prelude::v1::test]
    fn the_shell_renders_the_title_bar_sidebar_and_welcome() {
        let mut f = window(None);
        let bar = f.bounds("title-bar");
        assert_eq!(bar.size.height, px(super::TITLE_BAR));
        let sidebar = f.bounds("sidebar");
        assert_eq!(sidebar.size.width, px(super::SIDEBAR));
        assert_eq!(sidebar.origin.y, bar.size.height);
        let main = f.bounds("main");
        assert_eq!(main.origin.x, sidebar.size.width);
        assert!(main.contains(&f.bounds("welcome-new-project").center()));
        assert!(f.cx.debug_bounds("toast").is_none());
    }

    #[::core::prelude::v1::test]
    fn the_optic_renders_running_and_idle() {
        let mut f = window(None);
        let running = f.bounds("optic-running");
        assert_eq!(running.size, size(px(18.), px(18.)));
        // The sidebar's idle optic is 18 px, the hero's 56 px.
        let idle = f.bounds("optic-idle").size.width;
        assert!([px(18.), px(56.)].contains(&idle), "{idle:?}");
    }

    #[::core::prelude::v1::test]
    fn clicking_new_project_opens_the_new_project_view() {
        let mut f = window(None);
        let button = f.bounds("welcome-new-project").center();
        f.cx.simulate_click(button, Modifiers::none());
        f.cx.run_until_parked();
        assert_eq!(*f.actions.borrow(), vec![Action::OpenNewProject]);
    }

    #[::core::prelude::v1::test]
    fn cmd_n_opens_the_new_project_view() {
        let mut f = window(None);
        f.cx.simulate_keystrokes("cmd-n");
        f.cx.run_until_parked();
        assert_eq!(*f.actions.borrow(), vec![Action::OpenNewProject]);
    }

    #[::core::prelude::v1::test]
    fn the_toast_renders_at_the_bottom_centre() {
        let mut f = window(Some("Created panoptes"));
        let toast = f.bounds("toast");
        let width = f.bounds("title-bar").size.width;
        let bottom = f.bounds("sidebar").bottom();
        assert!(toast.size.width > px(0.));
        let centre = toast.center().x;
        assert!(
            (centre - width / 2.).abs() < px(1.),
            "{centre:?} vs {width:?}"
        );
        assert_eq!(toast.bottom(), bottom - px(22.));
    }
}
