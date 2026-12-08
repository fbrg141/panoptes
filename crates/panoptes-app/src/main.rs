//! Panoptes: opens the window.

use gpui_kit::*;
use panoptes_app::{assets, theme};

struct Empty;

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full()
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
            let options = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                    None,
                    size(px(1200.), px(800.)),
                    cx,
                ))),
                titlebar: Some(TitlebarOptions {
                    title: Some("Panoptes".into()),
                    ..Default::default()
                }),
                ..Default::default()
            };
            gpui_kit::open_window(options, cx, |window, cx| {
                window
                    .observe_window_appearance(|window, cx| theme::follow(window.appearance(), cx))
                    .detach();
                cx.new(|_| Empty)
            })
            .expect("failed to open the window");
            cx.activate(true);
        });
}
