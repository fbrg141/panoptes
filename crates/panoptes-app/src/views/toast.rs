//! The toast: a short note at the bottom centre of the window, such as
//! "Created panoptes". The store decides when it shows and when it goes.

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ds::{RADIUS_MD, Type as _};
use crate::theme::PaletteExt as _;
use crate::zoom::px;

/// The toast, laid over the window 22 px above its bottom edge.
pub fn toast(message: impl Into<SharedString>, cx: &App) -> Div {
    let p = cx.palette();
    div()
        .absolute()
        .left_0()
        .right_0()
        .bottom(px(22.))
        .flex()
        .justify_center()
        .child(
            div()
                .debug_selector(|| "toast".into())
                .px(px(14.))
                .py(px(8.))
                .bg(p.surface_overlay)
                .border_1()
                .border_color(p.line_strong)
                .rounded(px(RADIUS_MD))
                .shadow(p.shadow_pop())
                .text_color(p.ink)
                .t_small()
                .text_size(px(12.5))
                .child(message.into()),
        )
}
