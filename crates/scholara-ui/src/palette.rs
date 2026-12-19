//! The colour palette of the Scholara shell.
//!
//! These are the names the shell code uses. They do not name a fixed set of
//! colours any more: every call asks the *active* scheme (see
//! [`crate::theme`]), so switching the theme repaints the whole app without
//! touching a single call site.
//!
//! The roles are the ones `docs/app-ui-mockup.png` defines: a canvas, panels,
//! a bar, a card, a selected card, hairlines, three levels of text, one
//! accent, a tag pill, two button surfaces and a monospace block.

use gpui::Rgba;

use crate::theme;

/// Window canvas.
pub fn app_bg() -> Rgba {
    theme::active_palette().app_bg
}

/// Sidebar and inspector panel background.
pub fn panel_bg() -> Rgba {
    theme::active_palette().panel_bg
}

/// Top bar background.
pub fn bar_bg() -> Rgba {
    theme::active_palette().bar_bg
}

/// Library card background.
pub fn card_bg() -> Rgba {
    theme::active_palette().card_bg
}

/// Selected library card background.
pub fn card_active_bg() -> Rgba {
    theme::active_palette().card_active_bg
}

/// Hairline separators.
pub fn border() -> Rgba {
    theme::active_palette().border
}

/// Primary body text.
pub fn text() -> Rgba {
    theme::active_palette().text
}

/// Secondary / metadata text.
pub fn text_muted() -> Rgba {
    theme::active_palette().text_muted
}

/// Faint text (section labels, hints).
pub fn text_faint() -> Rgba {
    theme::active_palette().text_faint
}

/// The accent colour.
pub fn accent() -> Rgba {
    theme::active_palette().accent
}

/// Text drawn on top of the accent colour.
pub fn on_accent() -> Rgba {
    theme::active_palette().on_accent
}

/// Tag pill background.
pub fn tag_bg() -> Rgba {
    theme::active_palette().tag_bg
}

/// Tag pill text.
pub fn tag_text() -> Rgba {
    theme::active_palette().tag_text
}

/// Neutral button surface.
pub fn button_bg() -> Rgba {
    theme::active_palette().button_bg
}

/// Button surface on hover.
pub fn button_hover_bg() -> Rgba {
    theme::active_palette().button_hover_bg
}

/// Monospace block background (citation, notes).
pub fn code_bg() -> Rgba {
    theme::active_palette().code_bg
}

/// The colour of the Scholara mark.
pub fn logo_stroke() -> Rgba {
    theme::active_palette().logo_stroke
}

/// The badge the Scholara mark sits on.
pub fn logo_badge_bg() -> Rgba {
    theme::active_palette().logo_badge_bg
}
