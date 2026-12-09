//! Panoptes: starts the backend over the real sources and opens the
//! window with the workspace as its root.

use std::path::PathBuf;

use gpui_kit::*;
use panoptes_app::backend::Backend;
use panoptes_app::views::new_project;
use panoptes_app::workspace::{self, Workspace};
use panoptes_app::{assets, theme, ui};
use panoptes_core::{store, tree};
use panoptes_pi::PiSource;

fn main() {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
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
            new_project::init(cx);
            let sources = workspace::sources(Box::new(PiSource::from_pi()), store::default_path());
            let backend = Backend::start(sources, workspace::POLL_EVERY);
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
                // Follow the system's light or dark appearance.
                window
                    .observe_window_appearance(|window, cx| {
                        theme::apply(theme::is_dark(window.appearance()), cx);
                        window.refresh();
                    })
                    .detach();
                let list = Box::new(tree::children);
                cx.new(|cx| Workspace::new(Box::new(backend), list, home, window, cx))
            })
            .expect("failed to open the window");
            cx.activate(true);
        });
}
