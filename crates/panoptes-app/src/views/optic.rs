//! The optic, the session state mark: the logo's eye, glancing while a
//! session runs and dimmed while it is idle. One function for every size,
//! 18 px in the sidebar and 56 px in the heroes.

use gpui_kit::prelude::*;
use gpui_kit::*;
use panoptes_core::model::SessionState;

use crate::ds::{LoopState, loop_mark};
use crate::theme::PaletteExt as _;
use crate::zoom::px;

/// How dim an idle optic is, as in the prototype.
pub const IDLE_OPACITY: f32 = 0.4;

/// How an optic looks for a state: whether its eye glances and how opaque
/// it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub glancing: bool,
    pub opacity: f32,
}

/// The look for a session state.
pub fn look(state: SessionState) -> Look {
    match state {
        SessionState::Running => Look {
            glancing: true,
            opacity: 1.,
        },
        SessionState::Idle => Look {
            glancing: false,
            opacity: IDLE_OPACITY,
        },
    }
}

/// The optic for `state`, centred in a `size` px square.
pub fn optic(state: SessionState, size: f32) -> Optic {
    Optic { state, size }
}

/// An optic, ready to render; made by [`optic`].
#[derive(IntoElement)]
pub struct Optic {
    state: SessionState,
    size: f32,
}

impl RenderOnce for Optic {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let look = look(self.state);
        let (name, mark) = if look.glancing {
            ("optic-running", LoopState::Thinking)
        } else {
            ("optic-idle", LoopState::Idle)
        };
        div()
            .debug_selector(|| name.into())
            .flex_none()
            .size(px(self.size))
            .flex()
            .items_center()
            .justify_center()
            .opacity(look.opacity)
            .child(loop_mark(name, self.size, mark, cx.palette().running))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn running_glances_and_idle_is_dimmed() {
        assert_eq!(
            look(SessionState::Running),
            Look {
                glancing: true,
                opacity: 1.
            }
        );
        assert_eq!(
            look(SessionState::Idle),
            Look {
                glancing: false,
                opacity: IDLE_OPACITY
            }
        );
    }
}
