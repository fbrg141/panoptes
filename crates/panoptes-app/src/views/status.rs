//! A session's state mark: a filled dot while it runs, a dimmed outline
//! while it is idle, centred in a square of the given size.

use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::model::SessionState;

use crate::ds::status_dot;
use crate::theme::PaletteExt as _;
use crate::zoom::px;

/// How a state mark looks: whether its dot is filled and how opaque it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub filled: bool,
    pub opacity: f32,
}

/// How dim an idle mark is.
pub const IDLE_OPACITY: f32 = 0.6;

/// The look for a session state.
pub fn look(state: SessionState) -> Look {
    match state {
        SessionState::Running => Look {
            filled: true,
            opacity: 1.,
        },
        SessionState::Idle => Look {
            filled: false,
            opacity: IDLE_OPACITY,
        },
    }
}

/// The state mark for `state`, centred in a `size` px square.
pub fn status_mark(state: SessionState, size: f32) -> StatusMark {
    StatusMark { state, size }
}

/// A state mark, ready to render; made by [`status_mark`].
#[derive(IntoElement)]
pub struct StatusMark {
    state: SessionState,
    size: f32,
}

impl RenderOnce for StatusMark {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look(self.state);
        let p = cx.palette();
        let (name, color) = match self.state {
            SessionState::Running => ("status-running", p.running),
            SessionState::Idle => ("status-idle", p.ink_muted),
        };
        div()
            .debug_selector(|| name.into())
            .flex_none()
            .size(px(self.size))
            .flex()
            .items_center()
            .justify_center()
            .opacity(look.opacity)
            .child(status_dot(8., color, look.filled))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn running_is_filled_and_idle_is_dimmed() {
        assert_eq!(
            look(SessionState::Running),
            Look {
                filled: true,
                opacity: 1.
            }
        );
        assert_eq!(
            look(SessionState::Idle),
            Look {
                filled: false,
                opacity: IDLE_OPACITY
            }
        );
    }
}
