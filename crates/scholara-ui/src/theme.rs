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

/// The scheme and its colours, as they are right now.
#[derive(Clone, Copy, Debug)]
struct Active {
    id: ThemeId,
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
            id: ThemeId::default(),
            palette: ThemeId::default().palette(),
        })
    })
}

/// The scheme that is active right now.
pub fn active_theme() -> ThemeId {
    // A poisoned lock only means a previous thread panicked while changing
    // the theme; the colours are still perfectly usable.
    slot().read().unwrap_or_else(|e| e.into_inner()).id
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
    guard.id = id;
    guard.palette = id.palette();
}

/// The scheme a component library should use for the active one.
///
/// The component library draws its own widgets (inputs, buttons) from its
/// own theme, so it has to follow the shell's light/dark choice.
pub fn component_theme_mode() -> gpui_component::theme::ThemeMode {
    if active_theme().is_dark() {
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
    fn scheme_names_round_trip() {
        for theme in ThemeId::ALL {
            assert_eq!(ThemeId::parse(theme.as_str()), theme);
        }
        assert_eq!(ThemeId::parse("nonsense"), ThemeId::Midnight);
    }
}
