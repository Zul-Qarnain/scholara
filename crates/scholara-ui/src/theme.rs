//! The colour schemes of the Scholara shell.
//!
//! The shell used to be hard-wired to a single dark-slate palette. That
//! palette matched `docs/app-ui-mockup.png` (AGENTS.md §2), but it did not
//! match the *logo*: the official Scholara mark is a warm cream "S" drawn
//! from an open book, and a cold blue canvas made it look like a sticker
//! from another product.
//!
//! So the palettes live here, next to each other, and the user picks one:
//!
//! * **Midnight** — the original blue-slate scheme (the mockup's hierarchy).
//! * **Parchment** — a light, warm paper scheme built around the logo's
//!   cream; the mark is drawn in ink, the way a book title is.
//! * **Ink** — a dark, warm scheme where the logo's cream *is* the brand
//!   colour, with gold as the accent.
//!
//! Every scheme keeps the same role for every colour, so the shell code
//! never has to know which one is active — it asks [`crate::palette`].

use std::sync::{OnceLock, RwLock};

use gpui::Rgba;
use scholara_models::{CustomTheme, parse_hex_color};
use serde::{Deserialize, Serialize};

/// A complete colour scheme for the shell.
///
/// The roles are the ones the mockup defines: a canvas, panels, a bar, a
/// card, a selected card, hairlines, three levels of text, one accent, a
/// tag pill, two button surfaces and a monospace block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// Window canvas.
    pub app_bg: Rgba,
    /// Sidebar and inspector panel background.
    pub panel_bg: Rgba,
    /// Top bar background.
    pub bar_bg: Rgba,
    /// Library card background.
    pub card_bg: Rgba,
    /// Selected library card background.
    pub card_active_bg: Rgba,
    /// Hairline separators.
    pub border: Rgba,
    /// Primary body text.
    pub text: Rgba,
    /// Secondary / metadata text.
    pub text_muted: Rgba,
    /// Faint text (section labels, hints).
    pub text_faint: Rgba,
    /// The single accent colour.
    pub accent: Rgba,
    /// Tag pill background.
    pub tag_bg: Rgba,
    /// Tag pill text.
    pub tag_text: Rgba,
    /// Neutral button surface.
    pub button_bg: Rgba,
    /// Button surface on hover.
    pub button_hover_bg: Rgba,
    /// Monospace block background (citation, notes).
    pub code_bg: Rgba,
    /// The colour of the Scholara mark itself.
    pub logo_stroke: Rgba,
    /// The badge the mark sits on.
    pub logo_badge_bg: Rgba,
    /// Text drawn on top of the accent colour.
    pub on_accent: Rgba,
    /// Whether this is a dark scheme.
    pub is_dark: bool,
}

impl Palette {
    /// The palette a shared-format theme describes, or `None` when a
    /// colour is not `#RRGGBB` (validation reports that properly; the
    /// painter just refuses to guess).
    pub fn from_custom(theme: &CustomTheme) -> Option<Palette> {
        let color = |role: &str| {
            let (r, g, b) = parse_hex_color(theme.colors.get(role)?)?;
            Some(gpui::rgb(
                (u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b),
            ))
        };
        Some(Palette {
            app_bg: color("app_bg")?,
            panel_bg: color("panel_bg")?,
            bar_bg: color("bar_bg")?,
            card_bg: color("card_bg")?,
            card_active_bg: color("card_active_bg")?,
            border: color("border")?,
            text: color("text")?,
            text_muted: color("text_muted")?,
            text_faint: color("text_faint")?,
            accent: color("accent")?,
            tag_bg: color("tag_bg")?,
            tag_text: color("tag_text")?,
            button_bg: color("button_bg")?,
            button_hover_bg: color("button_hover_bg")?,
            code_bg: color("code_bg")?,
            logo_stroke: color("logo_stroke")?,
            logo_badge_bg: color("logo_badge_bg")?,
            on_accent: color("on_accent")?,
            is_dark: theme.is_dark,
        })
    }
}

/// A palette colour back in `#RRGGBB` form.
pub fn rgba_hex(color: Rgba) -> String {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!(
        "#{:02X}{:02X}{:02X}",
        channel(color.r),
        channel(color.g),
        channel(color.b)
    )
}

/// The schemes the user can choose between.
///
/// The names are stored in `settings.json`, so they are part of the app's
/// on-disk format and must not change casually.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum ThemeId {
    /// The original blue-slate scheme (the mockup's hierarchy).
    #[default]
    Midnight,
    /// A light, warm paper scheme built around the logo's cream.
    Parchment,
    /// A dark, warm scheme where the logo's cream is the brand colour.
    Ink,
}

impl ThemeId {
    /// Every scheme, in the order the picker shows them.
    pub const ALL: [ThemeId; 3] = [ThemeId::Midnight, ThemeId::Parchment, ThemeId::Ink];

    /// The name shown in the picker.
    pub fn label(self) -> &'static str {
        match self {
            ThemeId::Midnight => "Midnight",
            ThemeId::Parchment => "Parchment",
            ThemeId::Ink => "Ink",
        }
    }

    /// One line saying what the scheme is for.
    pub fn description(self) -> &'static str {
        match self {
            ThemeId::Midnight => "Blue-slate dark theme · matches the app mockup",
            ThemeId::Parchment => "Warm paper light theme · the logo in ink",
            ThemeId::Ink => "Warm dark theme · the logo in cream, gold accent",
        }
    }

    /// Whether the scheme is a dark one.
    pub fn is_dark(self) -> bool {
        self.palette().is_dark
    }

    /// The colours of this scheme.
    pub fn palette(self) -> Palette {
        match self {
            ThemeId::Midnight => midnight(),
            ThemeId::Parchment => parchment(),
            ThemeId::Ink => ink(),
        }
    }

    /// The stable name used in `settings.json`.
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeId::Midnight => "midnight",
            ThemeId::Parchment => "parchment",
            ThemeId::Ink => "ink",
        }
    }

    /// This scheme in the shared theme format (docs/THEMES.md) — the
    /// same values the headless model ships, so export is a copy.
    pub fn custom_theme(self) -> CustomTheme {
        scholara_models::builtin_theme(self.label()).expect("builtin scheme is in the model")
    }

    /// Read a name back, falling back to the default scheme.
    pub fn parse(name: &str) -> ThemeId {
        match name.trim().to_ascii_lowercase().as_str() {
            "parchment" => ThemeId::Parchment,
            "ink" => ThemeId::Ink,
            _ => ThemeId::Midnight,
        }
    }
}

/// The blue-slate scheme of `docs/app-ui-mockup.png`.
///
/// The logo is drawn in the brand's cream here too — a cream mark on a cold
/// canvas is exactly the mismatch this module exists to fix.
fn midnight() -> Palette {
    Palette {
        app_bg: gpui::rgb(0x0a1018),
        panel_bg: gpui::rgb(0x0e1622),
        bar_bg: gpui::rgb(0x0b131e),
        card_bg: gpui::rgb(0x141d2b),
        card_active_bg: gpui::rgb(0x1e2c42),
        border: gpui::rgb(0x1d2a3d),
        text: gpui::rgb(0xe6edf7),
        text_muted: gpui::rgb(0x8397b0),
        text_faint: gpui::rgb(0x5d708a),
        accent: gpui::rgb(0x38bdf8),
        tag_bg: gpui::rgb(0x153043),
        tag_text: gpui::rgb(0x7dd3fc),
        button_bg: gpui::rgb(0x1a2637),
        button_hover_bg: gpui::rgb(0x24344a),
        code_bg: gpui::rgb(0x0b1220),
        // The brand cream of the official mark.
        logo_stroke: gpui::rgb(0xf2e4d4),
        logo_badge_bg: gpui::rgb(0x16293b),
        on_accent: gpui::rgb(0x06121c),
        is_dark: true,
    }
}

/// A light, warm paper scheme: the logo's cream is the panel colour and the
/// mark itself is drawn in ink.
fn parchment() -> Palette {
    Palette {
        app_bg: gpui::rgb(0xf7eee2),
        panel_bg: gpui::rgb(0xf2e4d4),
        bar_bg: gpui::rgb(0xecdcc6),
        card_bg: gpui::rgb(0xfbf5ec),
        card_active_bg: gpui::rgb(0xe8d3b4),
        border: gpui::rgb(0xdcc6a5),
        text: gpui::rgb(0x2b2118),
        text_muted: gpui::rgb(0x6b5a49),
        text_faint: gpui::rgb(0x947f68),
        accent: gpui::rgb(0x9a6333),
        tag_bg: gpui::rgb(0xeadcc4),
        tag_text: gpui::rgb(0x7a4f28),
        button_bg: gpui::rgb(0xecdfca),
        button_hover_bg: gpui::rgb(0xe1cdb0),
        code_bg: gpui::rgb(0xf8f1e6),
        // The dark variant of the mark, as the SVG documents it.
        logo_stroke: gpui::rgb(0x1f2937),
        logo_badge_bg: gpui::rgb(0xeadcc4),
        on_accent: gpui::rgb(0xfdf8f2),
        is_dark: false,
    }
}

/// A dark, warm scheme: the brand cream becomes the primary text colour and
/// the accent becomes gold.
fn ink() -> Palette {
    Palette {
        app_bg: gpui::rgb(0x14110e),
        panel_bg: gpui::rgb(0x1b1713),
        bar_bg: gpui::rgb(0x181410),
        card_bg: gpui::rgb(0x231e19),
        card_active_bg: gpui::rgb(0x352c23),
        border: gpui::rgb(0x342c23),
        text: gpui::rgb(0xf2e4d4),
        text_muted: gpui::rgb(0xb9a58c),
        text_faint: gpui::rgb(0x8a7862),
        accent: gpui::rgb(0xd9a441),
        tag_bg: gpui::rgb(0x3a2f1c),
        tag_text: gpui::rgb(0xe8c789),
        button_bg: gpui::rgb(0x2a231c),
        button_hover_bg: gpui::rgb(0x3a3026),
        code_bg: gpui::rgb(0x0f0d0b),
        logo_stroke: gpui::rgb(0xf2e4d4),
        logo_badge_bg: gpui::rgb(0x2c241c),
        on_accent: gpui::rgb(0x241a08),
        is_dark: true,
    }
}

/// The scheme and its colours, as they are right now: a built-in, or a
/// custom theme by name.
#[derive(Clone, Debug)]
struct Active {
    name: String,
    builtin: Option<ThemeId>,
    palette: Palette,
}

/// The single place the active scheme is kept.
///
/// The shell asks for colours while it paints, so this has to be readable
/// from anywhere; a lock is enough, because the scheme changes only when
/// the user picks another one.
fn slot() -> &'static RwLock<Active> {
    static SLOT: OnceLock<RwLock<Active>> = OnceLock::new();
    SLOT.get_or_init(|| {
        RwLock::new(Active {
            name: ThemeId::default().label().to_owned(),
            builtin: Some(ThemeId::default()),
            palette: ThemeId::default().palette(),
        })
    })
}

/// The built-in scheme that is active right now, when one is. `None`
/// while a custom theme is active.
pub fn active_theme() -> Option<ThemeId> {
    // A poisoned lock only means a previous thread panicked while changing
    // the theme; the colours are still perfectly usable.
    slot().read().unwrap_or_else(|e| e.into_inner()).builtin
}

/// The name of the scheme that is active right now, built-in or custom.
pub fn active_theme_name() -> String {
    slot()
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .name
        .clone()
}

/// The colours that are active right now.
pub fn active_palette() -> Palette {
    slot().read().unwrap_or_else(|e| e.into_inner()).palette
}

/// Switch to another scheme.
///
/// The change is applied to the process-wide palette immediately; the caller
/// is responsible for persisting the choice (see [`crate::settings`]).
pub fn set_active_theme(id: ThemeId) {
    let mut guard = slot().write().unwrap_or_else(|e| e.into_inner());
    guard.name = id.label().to_owned();
    guard.builtin = Some(id);
    guard.palette = id.palette();
}

/// Switch to a custom scheme. The caller persists the choice; this only
/// repaints. Returns `false` (and changes nothing) when a colour is not
/// valid hex.
pub fn set_active_custom_theme(theme: &CustomTheme) -> bool {
    let Some(palette) = Palette::from_custom(theme) else {
        return false;
    };
    let mut guard = slot().write().unwrap_or_else(|e| e.into_inner());
    guard.name = theme.name.clone();
    guard.builtin = None;
    guard.palette = palette;
    true
}

/// The scheme a component library should use for the active one.
///
/// The component library draws its own widgets (inputs, buttons) from its
/// own theme, so it has to follow the shell's light/dark choice.
pub fn component_theme_mode() -> gpui_component::theme::ThemeMode {
    if active_palette().is_dark {
        gpui_component::theme::ThemeMode::Dark
    } else {
        gpui_component::theme::ThemeMode::Light
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_scheme_is_distinct_and_named() {
        let mut names: Vec<&str> = ThemeId::ALL.iter().map(|t| t.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), ThemeId::ALL.len());

        let midnight = ThemeId::Midnight.palette();
        let parchment = ThemeId::Parchment.palette();
        let ink = ThemeId::Ink.palette();
        assert_ne!(midnight.app_bg, parchment.app_bg);
        assert_ne!(midnight.app_bg, ink.app_bg);
        // Midnight and Ink are the dark schemes, Parchment is the light one.
        // The test used to claim the opposite, and it never caught it: the
        // desktop crate was excluded from the headless gate, so its tests
        // were never run.
        assert!(midnight.is_dark);
        assert!(!parchment.is_dark);
        assert!(ink.is_dark);
    }

    #[test]
    fn the_brand_cream_is_used_by_the_logo_colours() {
        // The official mark is a warm cream; both dark schemes draw it in
        // that cream and the light scheme draws it in ink.
        assert_eq!(ThemeId::Midnight.palette().logo_stroke, gpui::rgb(0xf2e4d4));
        assert_eq!(ThemeId::Ink.palette().logo_stroke, gpui::rgb(0xf2e4d4));
        assert_eq!(
            ThemeId::Parchment.palette().logo_stroke,
            gpui::rgb(0x1f2937)
        );
    }

    #[test]
    fn gpui_palettes_match_the_shared_theme_model() {
        // The headless model is what the CLI exports and mobile shells
        // read; the GPUI palettes are what the desktop paints. They
        // must never drift apart.
        for id in ThemeId::ALL {
            let shared = id.custom_theme();
            assert_eq!(shared.name, id.label());
            assert_eq!(shared.is_dark, id.is_dark());
            let palette = id.palette();
            for (role, hex) in shared.colors.iter() {
                let painted = match role {
                    "app_bg" => palette.app_bg,
                    "panel_bg" => palette.panel_bg,
                    "bar_bg" => palette.bar_bg,
                    "card_bg" => palette.card_bg,
                    "card_active_bg" => palette.card_active_bg,
                    "border" => palette.border,
                    "text" => palette.text,
                    "text_muted" => palette.text_muted,
                    "text_faint" => palette.text_faint,
                    "accent" => palette.accent,
                    "tag_bg" => palette.tag_bg,
                    "tag_text" => palette.tag_text,
                    "button_bg" => palette.button_bg,
                    "button_hover_bg" => palette.button_hover_bg,
                    "code_bg" => palette.code_bg,
                    "logo_stroke" => palette.logo_stroke,
                    "logo_badge_bg" => palette.logo_badge_bg,
                    "on_accent" => palette.on_accent,
                    other => panic!("unknown role {other}"),
                };
                assert_eq!(rgba_hex(painted), hex, "{} {role}", id.label());
            }
            // And back: the shared format paints the same palette.
            assert_eq!(Palette::from_custom(&shared), Some(palette));
        }
    }

    #[test]
    fn scheme_names_round_trip() {
        for theme in ThemeId::ALL {
            assert_eq!(ThemeId::parse(theme.as_str()), theme);
        }
        assert_eq!(ThemeId::parse("nonsense"), ThemeId::Midnight);
    }
}
