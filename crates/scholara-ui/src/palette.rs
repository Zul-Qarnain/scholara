//! The dark-slate colour palette of the Scholara shell.
//!
//! Mirrors `docs/app-ui-mockup.png`: a deep blue-black canvas, slightly
//! lighter panels, cyan accents and muted slate text. Kept in one place so the
//! three panes stay visually consistent.

use gpui::Rgba;

/// Window canvas.
pub fn app_bg() -> Rgba {
    gpui::rgb(0x0a1018)
}

/// Sidebar and inspector panel background.
pub fn panel_bg() -> Rgba {
    gpui::rgb(0x0e1622)
}

/// Top bar background.
pub fn bar_bg() -> Rgba {
    gpui::rgb(0x0b131e)
}

/// Library card background.
pub fn card_bg() -> Rgba {
    gpui::rgb(0x141d2b)
}

/// Selected library card background.
pub fn card_active_bg() -> Rgba {
    gpui::rgb(0x1e2c42)
}

/// Hairline separators.
pub fn border() -> Rgba {
    gpui::rgb(0x1d2a3d)
}

/// Primary body text.
pub fn text() -> Rgba {
    gpui::rgb(0xe6edf7)
}

/// Secondary / metadata text.
pub fn text_muted() -> Rgba {
    gpui::rgb(0x8397b0)
}

/// Faint text (section labels, hints).
pub fn text_faint() -> Rgba {
    gpui::rgb(0x5d708a)
}

/// Cyan accent.
pub fn accent() -> Rgba {
    gpui::rgb(0x38bdf8)
}

/// Tag pill background.
pub fn tag_bg() -> Rgba {
    gpui::rgb(0x153043)
}

/// Tag pill text.
pub fn tag_text() -> Rgba {
    gpui::rgb(0x7dd3fc)
}

/// Neutral button surface.
pub fn button_bg() -> Rgba {
    gpui::rgb(0x1a2637)
}

/// Button surface on hover.
pub fn button_hover_bg() -> Rgba {
    gpui::rgb(0x24344a)
}

/// Monospace block background (citation, notes).
pub fn code_bg() -> Rgba {
    gpui::rgb(0x0b1220)
}
