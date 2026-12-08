//! Panoptes: opens the window.

use std::rc::Rc;

use gpui_kit::*;
use panoptes_app::state::Dispatch;
use panoptes_app::views::welcome::welcome;
use panoptes_app::{assets, theme, ui};

/// The window's root: the shell with an empty sidebar and the welcome hero,
/// until the store drives it.
struct Root {
    focus: FocusHandle,
    dispatch: Dispatch,
}

impl Render for Root {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let main = welcome(false, self.dispatch.clone(), cx);
        ui::shell("projects", div(), main, None, self.dispatch.clone(), cx).track_focus(&self.focus)
    }
}

fn main() {
    gpui_kit::application()
        .with_assets(assets::Assets)
        // Panoptes is a single-window app without dock-reopen support, so
        // closing the last window quits instead of leaving a headless app
        // that no click brings back.
        .with_quit_mode(QuitMode::LastWindowClosed)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.set_app_identity("dev.panoptes.app", "Panoptes");
            theme::init(cx, None);
            ui::init(cx);
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(800.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Panoptes".into()),
                    // The shell draws its own 34 px title bar; the traffic
                    // lights sit centred in it.
                    appears_transparent: true,
                    traffic_light_position: Some(point(px(12.), px(11.))),
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                let focus = cx.focus_handle();
                window.focus(&focus, cx);
                let dispatch: Dispatch = Rc::new(|_, _, _| {});
                cx.new(|_| Root { focus, dispatch })
            })
            .expect("failed to open the window");
            cx.activate(true);
        });
}
