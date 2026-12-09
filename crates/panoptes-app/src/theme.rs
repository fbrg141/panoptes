//! The app's colours and fonts: neutral greys, the system fonts and the
//! system's light or dark appearance. No colours or type of its own.

use crate::zoom::px;
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;

/// The platform's interface font.
pub const FONT_SANS: &str = ".SystemUIFont";
/// The platform's monospace font, for commands and paths.
pub const FONT_MONO: &str = "Menlo";

/// The colours the app's screens use.
#[derive(Debug, Clone, Copy)]
pub struct Palette {
    /// Whether this is the dark appearance.
    pub dark: bool,
    pub bg: Hsla,
    pub surface: Hsla,
    pub surface_raised: Hsla,
    /// What floats over the window, such as the toast.
    pub surface_overlay: Hsla,
    pub line: Hsla,
    pub line_strong: Hsla,
    pub ink: Hsla,
    pub ink_muted: Hsla,
    pub ink_faint: Hsla,
    pub primary: Hsla,
    pub primary_hover: Hsla,
    pub on_primary: Hsla,
    pub focus: Hsla,
    pub link: Hsla,
    pub on_focus: Hsla,
    pub selection: Hsla,
    pub running: Hsla,
    pub waiting: Hsla,
    pub error: Hsla,
    pub done: Hsla,
    pub scrim: Hsla,
    /// The drop shadow under floating surfaces.
    pub shadow: Hsla,
}

impl Global for Palette {}

impl Palette {
    /// The palette for a light or a dark window: plain neutral greys and the
    /// platform's usual blue, with no colour of its own.
    pub fn load(dark: bool) -> Self {
        if dark {
            Self {
                dark,
                bg: hex("#1E1E1E"),
                surface: hex("#252525"),
                surface_raised: hex("#2E2E2E"),
                surface_overlay: hex("#333333"),
                line: hex("#3A3A3A"),
                line_strong: hex("#4A4A4A"),
                ink: hex("#E6E6E6"),
                ink_muted: hex("#A0A0A0"),
                ink_faint: hex("#707070"),
                primary: hex("#0A84FF"),
                primary_hover: hex("#3395FF"),
                on_primary: hex("#FFFFFF"),
                focus: hex("#0A84FF"),
                link: hex("#409CFF"),
                on_focus: hex("#FFFFFF"),
                selection: hex("#0A84FF40"),
                running: hex("#30D158"),
                waiting: hex("#FFD60A"),
                error: hex("#FF453A"),
                done: hex("#30D158"),
                scrim: hex("#00000080"),
                shadow: hex("#00000080"),
            }
        } else {
            Self {
                dark,
                bg: hex("#FFFFFF"),
                surface: hex("#F5F5F5"),
                surface_raised: hex("#EBEBEB"),
                surface_overlay: hex("#FFFFFF"),
                line: hex("#E0E0E0"),
                line_strong: hex("#C8C8C8"),
                ink: hex("#1D1D1F"),
                ink_muted: hex("#6E6E73"),
                ink_faint: hex("#9A9AA0"),
                primary: hex("#007AFF"),
                primary_hover: hex("#0066D6"),
                on_primary: hex("#FFFFFF"),
                focus: hex("#007AFF"),
                link: hex("#0066D6"),
                on_focus: hex("#FFFFFF"),
                selection: hex("#007AFF33"),
                running: hex("#28A745"),
                waiting: hex("#B58100"),
                error: hex("#D70015"),
                done: hex("#28A745"),
                scrim: hex("#00000040"),
                shadow: hex("#00000033"),
            }
        }
    }

    /// The drop shadow under floating surfaces, such as the toast.
    pub fn shadow_pop(&self) -> Vec<BoxShadow> {
        vec![BoxShadow {
            color: self.shadow,
            offset: point(px(0.), px(6.)),
            blur_radius: px(16.),
            spread_radius: px(0.),
            inset: false,
        }]
    }
}

/// `#RRGGBB` or `#RRGGBBAA`.
pub fn hex(value: &str) -> Hsla {
    let digits = value.trim_start_matches('#');
    let n = u32::from_str_radix(digits, 16).unwrap_or(0);
    match digits.len() {
        6 => rgb(n).into(),
        8 => rgba(n).into(),
        _ => hsla(0., 0., 0., 1.),
    }
}

pub trait PaletteExt {
    fn palette(&self) -> &Palette;
}

impl PaletteExt for App {
    fn palette(&self) -> &Palette {
        self.global::<Palette>()
    }
}

/// Sets the palette and maps it onto the component library's theme so its
/// inputs, scrollbars and text views match. `dark_mode` overrides the
/// system appearance, for tests.
pub fn init(cx: &mut App, dark_mode: Option<bool>) {
    let dark = dark_mode.unwrap_or_else(|| is_dark(cx.window_appearance()));
    apply(dark, cx);
}

/// Whether a window appearance is a dark one.
pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Switches the palette, and the component theme with it.
pub fn apply(dark: bool, cx: &mut App) {
    let palette = Palette::load(dark);
    cx.set_global(palette);
    Theme::change(
        if dark {
            ThemeMode::Dark
        } else {
            ThemeMode::Light
        },
        None,
        cx,
    );
    Theme::update(cx, |theme| {
        let p = palette;
        let c = &mut theme.colors;
        c.background = p.bg;
        c.foreground = p.ink;
        c.border = p.line;
        c.input = p.line_strong;
        c.ring = p.focus;
        c.caret = p.ink;
        c.selection = p.selection;
        c.muted = p.surface_raised;
        c.muted_foreground = p.ink_muted;
        c.accent = p.surface_raised;
        c.accent_foreground = p.ink;
        c.popover = p.surface_raised;
        c.popover_foreground = p.ink;
        c.primary = p.primary;
        c.primary_hover = p.primary_hover;
        c.primary_active = p.primary_hover;
        c.primary_foreground = p.on_primary;
        c.secondary = p.surface_raised;
        c.secondary_hover = p.selection;
        c.secondary_active = p.selection;
        c.secondary_foreground = p.ink;
        c.danger = p.error;
        c.danger_foreground = p.bg;
        c.danger_hover = p.error;
        c.danger_active = p.error;
        c.link = p.link;
        c.link_hover = p.link;
        c.link_active = p.link;
        c.list = p.surface;
        c.list_hover = p.surface_raised;
        c.list_active = p.selection;
        c.list_active_border = p.focus;
        c.sidebar = p.surface;
        c.sidebar_foreground = p.ink;
        c.sidebar_border = p.line;
        c.sidebar_accent = p.surface_raised;
        c.sidebar_accent_foreground = p.ink;
        c.scrollbar = gpui_kit::transparent_black();
        c.scrollbar_thumb = p.line_strong.opacity(0.5);
        c.scrollbar_thumb_hover = p.line_strong;
        c.success = p.done;
        c.success_foreground = p.bg;
        c.warning = p.waiting;
        c.warning_foreground = p.bg;
        c.info = p.running;
        c.info_foreground = p.bg;
        theme.font_family = FONT_SANS.into();
        theme.font_size = px(13.);
        theme.mono_font_family = FONT_MONO.into();
        theme.mono_font_size = px(12.5);
        theme.radius = px(4.);
        theme.radius_lg = px(6.);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn light_and_dark_differ() {
        assert!(Palette::load(true).dark);
        assert!(!Palette::load(false).dark);
        assert_ne!(Palette::load(false).bg, Palette::load(true).bg);
        assert_ne!(Palette::load(false).ink, Palette::load(true).ink);
    }

    #[::core::prelude::v1::test]
    fn dark_appearances_are_dark() {
        assert!(is_dark(WindowAppearance::Dark));
        assert!(is_dark(WindowAppearance::VibrantDark));
        assert!(!is_dark(WindowAppearance::Light));
        assert!(!is_dark(WindowAppearance::VibrantLight));
    }
}
