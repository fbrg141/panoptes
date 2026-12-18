//! The app's shared components: buttons, keyboard hints, tooltips,
//! checkboxes and inputs.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

use gpui_kit::prelude::*;
use gpui_kit::*;

use crate::optic::OpticState;
use crate::theme::{FONT_MONO, FONT_SANS, Palette, PaletteExt as _};
use crate::zoom::px;

pub type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The focus handle of each shared button, by its element id, so a button
/// keeps the keyboard focus across re-renders and is a tab stop.
#[derive(Default)]
struct ButtonFocus(HashMap<ElementId, FocusHandle>);

impl Global for ButtonFocus {}

/// The focus handle the shared button with `id` tracks, if it was drawn.
pub(crate) fn button_focus_handle(id: impl Into<ElementId>, cx: &App) -> Option<FocusHandle> {
    cx.try_global::<ButtonFocus>()?.0.get(&id.into()).cloned()
}

/// The focus handle of the button with `id`, made once per id.
fn button_focus(id: &ElementId, cx: &mut App) -> FocusHandle {
    if let Some(handle) = cx.default_global::<ButtonFocus>().0.get(id) {
        return handle.clone();
    }
    // Buttons are controls, so Tab reaches them; only the element that
    // really is a control is a tab stop.
    let handle = cx.focus_handle().tab_stop(true);
    cx.default_global::<ButtonFocus>()
        .0
        .insert(id.clone(), handle.clone());
    handle
}

// Control sizes and corner radii.
pub const CONTROL_SM: f32 = 24.;
pub const CONTROL: f32 = 28.;
pub const CONTROL_LG: f32 = 32.;
pub const RADIUS_XS: f32 = 2.;
pub const RADIUS_SM: f32 = 4.;
pub const RADIUS_MD: f32 = 6.;
pub const RADIUS_LG: f32 = 8.;

/// The type scale, as style shorthands. The chrome (labels, controls,
/// counts, commands and paths) is IBM Plex Mono; titles and sentences meant
/// to be read are Inter.
pub trait Type: Styled + Sized {
    fn type_style(self, family: &'static str, size: f32, line: f32, weight: FontWeight) -> Self {
        self.font_family(family)
            .text_size(px(size))
            .line_height(px(line))
            .font_weight(weight)
    }
    fn t_title(self) -> Self {
        self.type_style(FONT_SANS, 18., 24., FontWeight::SEMIBOLD)
    }
    fn t_heading(self) -> Self {
        self.type_style(FONT_SANS, 14., 20., FontWeight::SEMIBOLD)
    }
    fn t_body(self) -> Self {
        self.type_style(FONT_MONO, 12.5, 20., FontWeight::NORMAL)
    }
    fn t_body_strong(self) -> Self {
        self.type_style(FONT_MONO, 12.5, 20., FontWeight::MEDIUM)
    }
    fn t_label(self) -> Self {
        self.type_style(FONT_MONO, 12., 16., FontWeight::MEDIUM)
    }
    fn t_small(self) -> Self {
        self.type_style(FONT_MONO, 11.5, 16., FontWeight::NORMAL)
    }
    /// Caption: uppercase is the caller's, as GPUI has no text transform.
    fn t_caption(self) -> Self {
        self.type_style(FONT_MONO, 11., 14., FontWeight::NORMAL)
    }
    /// The welcome headline.
    fn t_hero(self) -> Self {
        self.type_style(FONT_SANS, 22., 26., FontWeight::SEMIBOLD)
    }
    /// A project page's name.
    fn t_page_title(self) -> Self {
        self.type_style(FONT_SANS, 20., 24., FontWeight::SEMIBOLD)
    }
    /// "Panoptes" in the title bar.
    fn t_app_name(self) -> Self {
        self.type_style(FONT_SANS, 13.5, 18., FontWeight::SEMIBOLD)
    }
    /// A paragraph meant to be read, such as the hero's.
    fn t_prose(self) -> Self {
        self.type_style(FONT_SANS, 14., 21., FontWeight::NORMAL)
    }
    /// A short sentence in small print, such as what a check does.
    fn t_prose_sm(self) -> Self {
        self.type_style(FONT_SANS, 12.5, 18., FontWeight::NORMAL)
    }
    fn t_code(self) -> Self {
        self.type_style(FONT_MONO, 12.5, 19., FontWeight::NORMAL)
    }
    fn t_code_strong(self) -> Self {
        self.type_style(FONT_MONO, 12.5, 19., FontWeight::MEDIUM)
    }
    fn t_code_sm(self) -> Self {
        self.type_style(FONT_MONO, 11.5, 16., FontWeight::NORMAL)
    }
}

impl<T: Styled> Type for T {}

/// A Lucide icon at a 1.5px stroke, in the current text colour.
pub fn icon(name: &str, size: f32) -> Icon {
    Icon(
        svg()
            .path(SharedString::from(format!("icons/{name}.svg")))
            .size(px(size))
            .flex_none(),
    )
}

/// An SVG that takes the surrounding text colour unless given its own, as
/// `currentColor` does on the web. GPUI's own `Svg` paints only in a colour
/// set on itself.
pub struct Icon(Svg);

impl Styled for Icon {
    fn style(&mut self) -> &mut StyleRefinement {
        self.0.style()
    }
}

impl IntoElement for Icon {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for Icon {
    type RequestLayoutState = <Svg as Element>::RequestLayoutState;
    type PrepaintState = <Svg as Element>::PrepaintState;

    fn id(&self) -> Option<ElementId> {
        Element::id(&self.0)
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        Element::source_location(&self.0)
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.0.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.0
            .prepaint(id, inspector_id, bounds, layout, window, cx)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.0.style().text.color.is_none() {
            self.0.style().text.color = Some(window.text_style().color);
        }
        self.0
            .paint(id, inspector_id, bounds, layout, prepaint, window, cx)
    }
}

// --- Optic -----------------------------------------------------------------

thread_local! {
    /// Rasterised optics, by state, pixel size and appearance, so each is
    /// drawn once. GPUI draws on one thread.
    static OPTICS: std::cell::RefCell<HashMap<(OpticState, u32, bool), Arc<Image>>> =
        std::cell::RefCell::new(HashMap::new());
}

/// The pixels per point optics are drawn at: enough for a Retina display.
const OPTIC_SCALE: f32 = 2.;

/// The optic for `state`, `size` points wide, drawn on the window's ground.
/// It is a still frame: the watchroom has nothing that runs.
pub fn optic(name: &'static str, state: OpticState, size: f32, p: &Palette) -> Div {
    let scale = OPTIC_SCALE * crate::zoom::zoom();
    let side = (size * scale).round().max(4.) as u32;
    let ground = p.optic_ground();
    let image = OPTICS.with(|cache| {
        cache
            .borrow_mut()
            .entry((state, side, p.dark))
            .or_insert_with(|| {
                let raster =
                    crate::optic::raster(state, side, scale, crate::optic::STILL_TIME, ground);
                Arc::new(Image::from_bytes(
                    ImageFormat::Bmp,
                    crate::optic::bmp(&raster),
                ))
            })
            .clone()
    });
    div()
        .debug_selector(move || format!("optic-{name}"))
        .flex_none()
        .size(px(size))
        .child(img(ImageSource::Image(image)).size(px(size)))
}

// --- Kbd -------------------------------------------------------------------

/// The keys of a shortcut, one small cap each.
pub fn kbd(keys: &[&str], p: &Palette) -> Div {
    kbd_in(keys, p.ink_faint, p.line_strong)
}

/// A shortcut set on a primary fill.
pub fn kbd_on_primary(keys: &[&str], p: &Palette) -> Div {
    kbd_in(keys, p.on_primary, p.on_primary.opacity(0.35))
}

fn kbd_in(keys: &[&str], ink: Hsla, border: Hsla) -> Div {
    h_flex_gap(2.).children(keys.iter().map(|k| {
        div()
            .min_w(px(16.))
            .px(px(4.))
            .flex()
            .items_center()
            .justify_center()
            .border_1()
            .border_color(border)
            .rounded(px(3.))
            .text_color(ink)
            .font_family(FONT_MONO)
            .text_size(px(11.))
            .line_height(px(15.))
            .child(k.to_string())
    }))
}

pub fn h_flex_gap(gap: f32) -> Div {
    div().flex().flex_row().items_center().gap(px(gap))
}

pub fn v_flex_gap(gap: f32) -> Div {
    div().flex().flex_col().gap(px(gap))
}

// --- Button ----------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Variant {
    Primary,
    #[default]
    Secondary,
    Ghost,
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Size {
    Sm,
    #[default]
    Md,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: Option<SharedString>,
    icon: Option<&'static str>,
    variant: Variant,
    size: Size,
    disabled: bool,
    tooltip: Option<SharedString>,
    on_click: Option<ClickHandler>,
    /// The shortcut shown after the label.
    keys: Vec<&'static str>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            label: None,
            icon: None,
            variant: Variant::Secondary,
            size: Size::Md,
            disabled: false,
            tooltip: None,
            on_click: None,
            keys: Vec::new(),
        }
    }
    /// Shows the button's shortcut after its label, as `New project ⌘N`.
    pub fn kbd(mut self, keys: &[&'static str]) -> Self {
        self.keys = keys.to_vec();
        self
    }
    pub fn label(mut self, label: impl Into<SharedString>) -> Self {
        self.label = Some(label.into());
        self
    }
    pub fn icon(mut self, icon: &'static str) -> Self {
        self.icon = Some(icon);
        self
    }
    pub fn primary(mut self) -> Self {
        self.variant = Variant::Primary;
        self
    }
    pub fn ghost(mut self) -> Self {
        self.variant = Variant::Ghost;
        self
    }
    pub fn small(mut self) -> Self {
        self.size = Size::Sm;
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
    pub fn tooltip(mut self, text: impl Into<SharedString>) -> Self {
        self.tooltip = Some(text.into());
        self
    }
    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(f));
        self
    }
}

impl RenderOnce for Button {
    fn render(mut self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let p = *cx.palette();
        let icon_only = self.label.is_none() && self.icon.is_some();
        // The label names the button to assistive technology; an icon-only
        // button falls back to its tooltip.
        let accessible = self.label.clone().or_else(|| self.tooltip.clone());
        let focus = (!self.disabled).then(|| button_focus(&self.id, cx));
        let click = self.on_click.take();
        let (height, pad, gap, font) = match self.size {
            Size::Sm => (CONTROL_SM, 8., 4., 12.),
            Size::Md => (CONTROL_LG, 14., 8., 12.5),
        };
        let (bg, ink, border, hover_bg, hover_ink, hover_border) = match self.variant {
            Variant::Primary => (
                p.primary,
                p.on_primary,
                transparent_black(),
                p.primary_hover,
                p.on_primary,
                transparent_black(),
            ),
            Variant::Secondary => (
                transparent_black(),
                p.ink,
                p.line_strong,
                p.surface_raised,
                p.ink,
                p.line_strong,
            ),
            Variant::Ghost => (
                transparent_black(),
                p.ink_muted,
                transparent_black(),
                p.surface_raised,
                p.ink,
                transparent_black(),
            ),
        };
        // Icon-only ghost buttons change ink, not fill, on hover.
        let hover_bg = if self.variant == Variant::Ghost && icon_only {
            transparent_black()
        } else {
            hover_bg
        };
        let mut el = div()
            .id(self.id)
            .role(Role::Button)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(gap))
            .h(px(height))
            .border_1()
            .border_color(border)
            .rounded(px(RADIUS_SM))
            .bg(bg)
            .text_color(ink)
            .font_family(FONT_MONO)
            .font_weight(FontWeight::NORMAL)
            .text_size(px(font))
            .line_height(px(18.))
            .whitespace_nowrap()
            .when(self.disabled, |el| el.opacity(0.35));
        el = if icon_only {
            el.w(px(height))
        } else {
            el.px(px(pad))
        };
        if let Some(label) = accessible {
            el = el.aria_label(label);
        }
        if !self.disabled {
            el = el.cursor_pointer().hover(move |s| {
                s.bg(hover_bg)
                    .text_color(hover_ink)
                    .border_color(hover_border)
            });
            if let Some(handle) = &focus {
                // GPUI synthesizes the click on the activation key's KeyUp
                // when a clickable element is focused, so the click handler
                // below is the single activation path for mouse and keyboard.
                el = el
                    .track_focus(handle)
                    .tab_index(0)
                    .focus(move |s| s.border_color(p.focus));
            }
            if let Some(handler) = click {
                // A button often sits over a clickable row. Its click is
                // the button's alone, so it must not also reach the row
                // underneath and open it.
                el = el.on_click(move |event, window, cx| {
                    cx.stop_propagation();
                    handler(event, window, cx)
                });
            }
        }
        if let Some(tip) = self.tooltip {
            el = el.tooltip(move |window, cx| Tooltip::new(tip.clone()).build(window, cx));
        }
        let keys = (!self.keys.is_empty()).then(|| {
            if self.variant == Variant::Primary {
                kbd_on_primary(&self.keys, &p)
            } else {
                kbd(&self.keys, &p)
            }
        });
        el.children(self.icon.map(|name| icon(name, 16.)))
            .children(self.label.map(|l| div().child(l)))
            .children(keys)
    }
}

// --- Tooltip ---------------------------------------------------------------

pub struct Tooltip {
    label: SharedString,
}

impl Tooltip {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self {
            label: label.into(),
        }
    }
    pub fn build(self, _: &mut Window, cx: &mut App) -> AnyView {
        cx.new(|_| self).into()
    }
}

impl Render for Tooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = *cx.palette();
        h_flex_gap(8.)
            .debug_selector(|| "tooltip".into())
            .px(px(8.))
            .py(px(4.))
            .rounded(px(RADIUS_SM))
            .bg(p.ink)
            .text_color(p.bg)
            .t_label()
            .whitespace_nowrap()
            .child(self.label.clone())
    }
}

// --- Checkbox --------------------------------------------------------------

pub fn checkbox(
    id: impl Into<ElementId>,
    checked: bool,
    label: impl Into<SharedString>,
    hint: Option<SharedString>,
    disabled: bool,
    p: &Palette,
    on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let (bg, border) = if disabled {
        (transparent_black(), p.line)
    } else if checked {
        (p.focus, p.focus)
    } else {
        (p.surface_raised, p.line_strong)
    };
    div()
        .id(id.into())
        .flex()
        .items_start()
        .gap(px(8.))
        .text_color(if disabled { p.ink_faint } else { p.ink })
        .when(!disabled, |el| {
            el.cursor_pointer()
                .on_click(move |_, window, cx| on_toggle(!checked, window, cx))
        })
        .child(
            div()
                .mt(px(2.))
                .size(px(16.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .border(px(1.5))
                .border_color(border)
                .rounded(px(RADIUS_XS))
                .bg(bg)
                .when(checked, |el| {
                    el.child(icon("check", 14.).text_color(p.on_focus))
                }),
        )
        .child(
            v_flex_gap(0.)
                .child(div().t_body().child(label.into()))
                .children(hint.map(|h| div().t_small().text_color(p.ink_muted).child(h))),
        )
}

/// How a field looks: whether it has the focus, and whether it is showing an
/// error. Named fields, so neither flag can be passed for the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FieldState {
    pub focused: bool,
    pub error: bool,
}

/// The bordered box an input sits in.
pub fn input_frame(state: FieldState, p: &Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .min_h(px(CONTROL))
        .px(px(8.))
        .bg(p.surface)
        .border_1()
        .border_color(if state.error {
            p.error
        } else if state.focused {
            p.focus
        } else {
            p.line_strong
        })
        .rounded(px(RADIUS_SM))
        .text_color(p.ink_muted)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use gpui_kit::{Entity, Modifiers, TestAppContext, VisualTestContext};

    use super::*;

    /// A window whose one control is a shared button.
    struct Root {
        clicks: Rc<Cell<u32>>,
    }

    impl Render for Root {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let clicks = self.clicks.clone();
            div().debug_selector(|| "root".into()).child(
                div().debug_selector(|| "shared-button".into()).child(
                    Button::new("shared-button")
                        .label("Run")
                        .on_click(move |_, _, _| clicks.set(clicks.get() + 1)),
                ),
            )
        }
    }

    fn window() -> (Entity<Root>, VisualTestContext, Rc<Cell<u32>>) {
        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx, None);
        });
        let clicks = Rc::new(Cell::new(0));
        let seen = clicks.clone();
        let (view, cx) = app.add_window_view(move |_, _| Root {
            clicks: seen.clone(),
        });
        let cx = cx.clone();
        cx.run_until_parked();
        (view, cx, clicks)
    }

    /// One physical press: GPUI turns a focused clickable element's KeyUp
    /// into a click, so the test dispatches both halves.
    fn press(cx: &mut VisualTestContext, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        cx.simulate_event(KeyUpEvent { keystroke });
        cx.run_until_parked();
    }

    #[::core::prelude::v1::test]
    fn a_shared_button_is_reached_by_tab_and_a_press_activates_it_once() {
        let (_, mut cx, clicks) = window();
        assert!(cx.debug_bounds("shared-button").is_some());
        let handle = cx
            .update(|_, cx| button_focus_handle("shared-button", cx))
            .expect("the shared button tracks a focus handle");
        cx.update(|window, cx| window.blur(cx));
        cx.run_until_parked();
        cx.update(|window, cx| window.focus_next(cx));
        cx.run_until_parked();
        assert!(
            cx.update(|window, _| handle.is_focused(window)),
            "Tab reaches the shared button"
        );

        press(&mut cx, "enter");
        assert_eq!(clicks.get(), 1, "one Enter press activates the button once");
        press(&mut cx, "space");
        assert_eq!(clicks.get(), 2, "one Space press activates the button once");
        let at = cx.debug_bounds("shared-button").unwrap().center();
        cx.simulate_click(at, Modifiers::none());
        cx.run_until_parked();
        assert_eq!(clicks.get(), 3, "a click still activates it");
        assert!(
            cx.update(|window, _| handle.is_focused(window)),
            "a click leaves the focus on the button it pressed"
        );
    }

    #[::core::prelude::v1::test]
    fn a_disabled_shared_button_is_not_a_tab_stop_and_ignores_the_keyboard() {
        struct Disabled;

        impl Render for Disabled {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .debug_selector(|| "disabled-button".into())
                    .child(Button::new("disabled-button").label("Run").disabled(true))
            }
        }

        let mut app = TestAppContext::single();
        app.update(|cx| {
            gpui_kit::init(cx);
            crate::theme::init(cx, None);
        });
        let (_, cx) = app.add_window_view(|_, _| Disabled);
        cx.run_until_parked();
        assert!(cx.debug_bounds("disabled-button").is_some());
        assert!(
            cx.update(|_, cx| button_focus_handle("disabled-button", cx))
                .is_none(),
            "a disabled button never takes the focus"
        );
    }
}
