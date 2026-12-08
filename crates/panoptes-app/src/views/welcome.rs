//! The welcome hero the main area shows when no project is selected.

use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::model::SessionState;

use crate::ds::{Button, Type as _};
use crate::state::{Action, Dispatch};
use crate::theme::PaletteExt as _;
use crate::views::optic::optic;
use crate::zoom::px;

/// What the hero explains, word for word from the prototype.
pub const PARAGRAPH: &str = "A project is the folders your agents work in. Pi sessions that run \
inside them show up here. Panoptes only reads them, it never changes anything.";

/// The hero's headline: start one when there are none, else pick one.
pub fn headline(has_projects: bool) -> &'static str {
    if has_projects {
        "Pick a project"
    } else {
        "Start with a project"
    }
}

/// The hero, centred in the main area. Its button dispatches
/// [`Action::OpenNewProject`], as ⌘N does.
pub fn welcome(has_projects: bool, dispatch: Dispatch, cx: &App) -> Div {
    let p = cx.palette();
    div()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .flex()
                .flex_col()
                .items_center()
                .child(optic(SessionState::Idle, 56.))
                .child(
                    div()
                        .mt(px(16.))
                        .mb(px(6.))
                        .t_hero()
                        .text_color(p.ink)
                        .child(headline(has_projects)),
                )
                .child(
                    div()
                        .mb(px(18.))
                        .max_w(px(420.))
                        .t_prose()
                        .text_center()
                        .text_color(p.ink_muted)
                        .child(PARAGRAPH),
                )
                .child(
                    div().debug_selector(|| "welcome-new-project".into()).child(
                        Button::new("welcome-new-project")
                            .primary()
                            .label("New project")
                            .kbd(&["⌘N"])
                            .on_click(move |_, window, cx| {
                                dispatch(Action::OpenNewProject, window, cx)
                            }),
                    ),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn the_headline_follows_whether_projects_exist() {
        assert_eq!(headline(false), "Start with a project");
        assert_eq!(headline(true), "Pick a project");
    }
}
