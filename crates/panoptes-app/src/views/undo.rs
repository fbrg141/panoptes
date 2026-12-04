//! The undo dock above the composer: what removing a turn would do, and what
//! it did together with the two answers a removal has, ⌘Z to put the turn back
//! and a note to tell the agent.
//!
//! It is not a modal. The transcript and the field stay usable while it waits,
//! Enter answers the offer and Escape closes it, and a removal that would
//! conflict shows the files instead of a button that writes nothing. The dock
//! of a finished removal waits for the next prompt to be sent, which is the
//! message the removal was made for.

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::ds::{Button, RADIUS_MD, Type as _, icon, kbd};
use crate::model::undo::UndoDock;
use crate::store::AppStore;
use crate::theme::Palette;
use crate::zoom::px;

/// Puts the dock's note in the message field, for the user to edit and send.
/// The dock is a view of the state, so it asks the view that owns the field.
pub type OnTellAgent = Box<dyn Fn(&mut Window, &mut App)>;

/// The dock for a session's undo state.
pub fn dock_view(
    dock: &UndoDock,
    store: &Entity<AppStore>,
    key: &str,
    tell_agent: OnTellAgent,
    p: &Palette,
) -> AnyElement {
    let label = dock.label();
    let mut actions = div().flex().flex_none().items_center().gap(px(6.));
    match dock {
        UndoDock::Reading { .. } => {
            let store = store.clone();
            let key = key.to_string();
            actions = actions.child(
                Button::new("undo-cancel")
                    .ghost()
                    .small()
                    .label("Cancel")
                    .on_click(move |_, _, cx| {
                        store.update(cx, |store, cx| store.cancel_undo(key.clone(), cx));
                    }),
            );
        }
        UndoDock::Offer(offer) => {
            let (cancel_store, remove_store) = (store.clone(), store.clone());
            let cancel_key = key.to_string();
            let remove_key = key.to_string();
            let can_remove = offer.can_remove();
            actions = actions
                .child(
                    Button::new("undo-cancel")
                        .ghost()
                        .small()
                        .label("Cancel")
                        .tooltip("Keep the turn (Esc)")
                        .on_click(move |_, _, cx| {
                            let key = cancel_key.clone();
                            cancel_store.update(cx, |store, cx| store.cancel_undo(key, cx));
                        }),
                )
                .child(
                    Button::new("undo-remove")
                        .primary()
                        .small()
                        .disabled(!can_remove)
                        .label(offer.confirm_label())
                        .tooltip(if can_remove {
                            "Remove the turn's changes (Enter)"
                        } else {
                            "Nothing is written: a removal has no partial apply"
                        })
                        .on_click(move |_, _, cx| {
                            let key = remove_key.clone();
                            remove_store.update(cx, |store, cx| store.confirm_undo(key, cx));
                        }),
                );
        }
        // A removal being written cannot be called back; it is one moment.
        UndoDock::Removing { .. } => {}
        UndoDock::Refused { .. } => {
            let store = store.clone();
            let key = key.to_string();
            actions = actions.child(
                Button::new("undo-dismiss")
                    .ghost()
                    .small()
                    .label("Dismiss")
                    .on_click(move |_, _, cx| {
                        let key = key.clone();
                        store.update(cx, |store, cx| store.cancel_undo(key, cx));
                    }),
            );
        }
        UndoDock::Removed(removal) => {
            let restore_store = store.clone();
            let restore_key = key.to_string();
            let undo_id = removal.undo_id;
            let turn = removal.turn;
            actions = actions
                .child(
                    Button::new("undo-restore")
                        .ghost()
                        .small()
                        .icon("rotate-ccw")
                        .label("Restore")
                        .tooltip(format!("Put turn {turn} back (\u{2318}Z)"))
                        .on_click(move |_, _, cx| {
                            let key = restore_key.clone();
                            restore_store
                                .update(cx, |store, cx| store.restore_undo(key, undo_id, cx));
                        }),
                )
                .child(
                    Button::new("undo-tell")
                        .ghost()
                        .small()
                        .icon("message-square")
                        .label("Tell the agent")
                        .tooltip(
                            "Put a note about the removal in the message field, to edit and send",
                        )
                        .on_click(move |_, window, cx| tell_agent(window, cx)),
                );
        }
    }
    let blocked = matches!(dock, UndoDock::Offer(offer) if !offer.can_remove());
    div()
        .id("undo-dock")
        .mx_auto()
        .mb(px(8.))
        .flex()
        .items_center()
        .gap(px(8.))
        .w_full()
        .max_w(px(768.))
        .rounded(px(RADIUS_MD))
        .border_1()
        .border_color(if blocked { p.waiting } else { p.line })
        .bg(p.surface_raised)
        .px(px(12.))
        .py(px(8.))
        .child(icon("rotate-ccw", 14.).flex_none().text_color(if blocked {
            p.waiting
        } else {
            p.ink_muted
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .t_code_sm()
                .text_color(if blocked { p.waiting } else { p.ink })
                .child(label),
        )
        .when(matches!(dock, UndoDock::Offer(_)), |el| {
            el.child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .t_small()
                    .text_color(p.ink_faint)
                    .child(kbd(&["↵"], p)),
            )
        })
        .child(actions)
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use panoptes_core::service::{UndoPreview, UndoWorktreePreview};

    use super::*;
    use crate::model::undo::UndoOffer;

    #[::core::prelude::v1::test]
    fn the_dock_labels_what_it_is_about_to_do() {
        let offer = UndoOffer::from_preview(&UndoPreview {
            lane_id: 7,
            turn: 4,
            worktrees: vec![UndoWorktreePreview {
                project_id: 1,
                project_name: "web".into(),
                files: Some(2),
                added: Some(61),
                removed: Some(40),
                later_turns: vec![5, 6],
                human_edits_kept: true,
                conflicts: Vec::new(),
                unavailable: None,
            }],
        });
        let dock = UndoDock::Offer(offer);
        assert_eq!(
            dock.label(),
            "Remove turn 4 · reverts 2 files in web +61 −40 · keeps t5 to t6, your edits · conflicts none"
        );
    }
}
