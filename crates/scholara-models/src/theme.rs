//! The shared, headless colour-theme model.
//!
//! A theme is plain data — a name, whether it is a dark scheme, and one
//! `#RRGGBB` hex colour for every role the shell paints with — so the
//! desktop app, the CLI and the mobile shells all speak the same format
//! and a theme can travel between them as a small JSON file:
//!
//! ```json
//! {"name":"Example","is_dark":true,"colors":{"app_bg":"#0A1018","panel_bg":"#0E1622","bar_bg":"#0B131E","card_bg":"#141D2B","card_active_bg":"#1E2C42","border":"#1D2A3D","text":"#E6EDF7","text_muted":"#8397B0","text_faint":"#5D708A","accent":"#38BDF8","tag_bg":"#153043","tag_text":"#7DD3FC","button_bg":"#1A2637","button_hover_bg":"#24344A","code_bg":"#0B1220","logo_stroke":"#F2E4D4","logo_badge_bg":"#16293B","on_accent":"#06121C"}}
//! ```
//!
//! The three built-in schemes (Midnight, Parchment, Ink) are expressed in
//! exactly this format ([`builtin_themes`]), so exporting a built-in and
//! importing it back as a custom theme is a round trip, not a conversion.
//!
//! Deserialising does not validate: a settings file holding one broken
//! custom theme must not take the whole file down with it. Callers that
//! accept a theme from a person or a file call [`CustomTheme::validate`]
//! (and usually [`CustomTheme::normalized`]) before saving or applying it.

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Every colour role, in the order the JSON format lists them.
pub const THEME_ROLES: [&str; 18] = [
    "app_bg",
    "panel_bg",
    "bar_bg",
    "card_bg",
    "card_active_bg",
    "border",
    "text",
    "text_muted",
    "text_faint",
    "accent",
    "tag_bg",
    "tag_text",
    "button_bg",
    "button_hover_bg",
    "code_bg",
    "logo_stroke",
    "logo_badge_bg",
    "on_accent",
];

/// Why a theme was refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ThemeError {
    /// The name is empty, too long, or holds control characters.
    #[error("invalid theme name: {0}")]
    InvalidName(String),
    /// A colour is not `#RRGGBB`.
    #[error("invalid colour for {role}: {value:?} (want #RRGGBB)")]
    InvalidColor {
        /// The role whose colour is broken.
        role: &'static str,
        /// The offending value, as given.
        value: String,
    },
    /// The name belongs to a built-in scheme.
    #[error("{0:?} is a built-in theme name; pick another name for a custom theme")]
    ReservedName(String),
}

/// One `#RRGGBB` colour per shell role.
///
/// Field order is the JSON format's order; do not reorder casually.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ThemeColors {
    /// Window canvas.
    pub app_bg: String,
    /// Sidebar and inspector panel background.
    pub panel_bg: String,
    /// Top bar background.
    pub bar_bg: String,
    /// Library card background.
    pub card_bg: String,
    /// Selected library card background.
    pub card_active_bg: String,
    /// Hairline separators.
    pub border: String,
    /// Primary body text.
    pub text: String,
    /// Secondary / metadata text.
    pub text_muted: String,
    /// Faint text (section labels, hints).
    pub text_faint: String,
    /// The single accent colour.
    pub accent: String,
    /// Tag pill background.
    pub tag_bg: String,
    /// Tag pill text.
    pub tag_text: String,
    /// Neutral button surface.
    pub button_bg: String,
    /// Button surface on hover.
    pub button_hover_bg: String,
    /// Monospace block background (citation, notes).
    pub code_bg: String,
    /// The colour of the Scholara mark itself.
    pub logo_stroke: String,
    /// The badge the mark sits on.
    pub logo_badge_bg: String,
    /// Text drawn on top of the accent colour.
    pub on_accent: String,
}

impl ThemeColors {
    /// The colour for `role` (one of [`THEME_ROLES`]), if it is a role.
    #[must_use]
    pub fn get(&self, role: &str) -> Option<&str> {
        Some(match role {
            "app_bg" => &self.app_bg,
            "panel_bg" => &self.panel_bg,
            "bar_bg" => &self.bar_bg,
            "card_bg" => &self.card_bg,
            "card_active_bg" => &self.card_active_bg,
            "border" => &self.border,
            "text" => &self.text,
            "text_muted" => &self.text_muted,
            "text_faint" => &self.text_faint,
            "accent" => &self.accent,
            "tag_bg" => &self.tag_bg,
            "tag_text" => &self.tag_text,
            "button_bg" => &self.button_bg,
            "button_hover_bg" => &self.button_hover_bg,
            "code_bg" => &self.code_bg,
            "logo_stroke" => &self.logo_stroke,
            "logo_badge_bg" => &self.logo_badge_bg,
            "on_accent" => &self.on_accent,
            _ => return None,
        })
    }

    /// Set the colour for `role`. Returns `false` for an unknown role.
    pub fn set(&mut self, role: &str, value: String) -> bool {
        let slot = match role {
            "app_bg" => &mut self.app_bg,
            "panel_bg" => &mut self.panel_bg,
            "bar_bg" => &mut self.bar_bg,
            "card_bg" => &mut self.card_bg,
            "card_active_bg" => &mut self.card_active_bg,
            "border" => &mut self.border,
            "text" => &mut self.text,
            "text_muted" => &mut self.text_muted,
            "text_faint" => &mut self.text_faint,
            "accent" => &mut self.accent,
            "tag_bg" => &mut self.tag_bg,
            "tag_text" => &mut self.tag_text,
            "button_bg" => &mut self.button_bg,
            "button_hover_bg" => &mut self.button_hover_bg,
            "code_bg" => &mut self.code_bg,
            "logo_stroke" => &mut self.logo_stroke,
            "logo_badge_bg" => &mut self.logo_badge_bg,
            "on_accent" => &mut self.on_accent,
            _ => return false,
        };
        *slot = value;
        true
    }

    /// Every `(role, colour)` pair, in [`THEME_ROLES`] order.
    pub fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        THEME_ROLES
            .iter()
            .map(move |role| (*role, self.get(role).expect("role is known")))
    }
}

/// A complete colour scheme: a built-in, or one the user made.
///
/// Serialises as exactly `{"name":…,"is_dark":…,"colors":{…}}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CustomTheme {
    /// Display name. Custom names must not collide with a built-in.
    pub name: String,
    /// Whether this is a dark scheme (drives light/dark widget modes).
    pub is_dark: bool,
    /// One `#RRGGBB` colour per role.
    pub colors: ThemeColors,
}

impl CustomTheme {
    /// Check the name and every colour. Does not reject built-in names —
    /// the built-ins themselves must validate; use
    /// [`CustomTheme::validate_custom`] for a user-made theme.
    pub fn validate(&self) -> Result<(), ThemeError> {
        let name = self.name.trim();
        if name.is_empty() {
            return Err(ThemeError::InvalidName("the name is empty".into()));
        }
        if name.chars().count() > 64 {
            return Err(ThemeError::InvalidName(
                "the name is longer than 64 characters".into(),
            ));
        }
        if name.chars().any(char::is_control) {
            return Err(ThemeError::InvalidName(
                "the name holds control characters".into(),
            ));
        }
        for (role, value) in self.colors.iter() {
            if parse_hex_color(value).is_none() {
                return Err(ThemeError::InvalidColor {
                    role,
                    value: value.to_owned(),
                });
            }
        }
        Ok(())
    }

    /// [`CustomTheme::validate`], plus the name must not be a built-in's
    /// (name or id, any case) — `theme apply Midnight` must never be
    /// ambiguous about which scheme it means.
    pub fn validate_custom(&self) -> Result<(), ThemeError> {
        self.validate()?;
        if is_builtin_name(&self.name) {
            return Err(ThemeError::ReservedName(self.name.trim().to_owned()));
        }
        Ok(())
    }

    /// The same theme with the name trimmed and every colour in canonical
    /// uppercase `#RRGGBB` form. Call after validation; invalid colours
    /// are left as they are.
    #[must_use]
    pub fn normalized(&self) -> Self {
        let mut out = self.clone();
        out.name = self.name.trim().to_owned();
        for role in THEME_ROLES {
            if let Some(value) = out.colors.get(role)
                && let Some((r, g, b)) = parse_hex_color(value)
            {
                out.colors.set(role, format!("#{r:02X}{g:02X}{b:02X}"));
            }
        }
        out
    }

    /// WCAG contrast warnings for the pairs that decide readability:
    /// body text on the canvas (AA normal text, 4.5:1) and the accent on
    /// the canvas (AA large text / UI components, 3:1). Empty when both
    /// pass — or when a colour is not valid hex, which validation
    /// reports separately.
    #[must_use]
    pub fn contrast_warnings(&self) -> Vec<ContrastWarning> {
        let mut warnings = Vec::new();
        for (foreground, minimum) in [("text", 4.5), ("accent", 3.0)] {
            let (Some(fg), Some(bg)) = (self.colors.get(foreground), self.colors.get("app_bg"))
            else {
                continue;
            };
            if let Some(ratio) = contrast_ratio(fg, bg)
                && ratio < minimum
            {
                warnings.push(ContrastWarning {
                    foreground,
                    background: "app_bg",
                    ratio,
                    minimum,
                });
            }
        }
        warnings
    }
}

/// One low-contrast pair in a theme.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ContrastWarning {
    /// The foreground role (e.g. `text`).
    pub foreground: &'static str,
    /// The background role it sits on (e.g. `app_bg`).
    pub background: &'static str,
    /// The measured WCAG contrast ratio, 1.0–21.0.
    pub ratio: f64,
    /// The ratio it should reach.
    pub minimum: f64,
}

impl std::fmt::Display for ContrastWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} on {} is {:.2}:1, below the {:.1}:1 readability minimum",
            self.foreground, self.background, self.ratio, self.minimum
        )
    }
}

/// Parse exactly `#RRGGBB` (either case) into `(r, g, b)` bytes.
///
/// `#RGB`, a missing `#`, alpha forms and stray whitespace are refused:
/// the theme format is one canonical spelling so files compare cleanly.
#[must_use]
pub fn parse_hex_color(value: &str) -> Option<(u8, u8, u8)> {
    let hex = value.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let packed = u32::from_str_radix(hex, 16).ok()?;
    Some((
        ((packed >> 16) & 0xff) as u8,
        ((packed >> 8) & 0xff) as u8,
        (packed & 0xff) as u8,
    ))
}

/// Whether `value` is a `#RRGGBB` colour.
#[must_use]
pub fn is_hex_color(value: &str) -> bool {
    parse_hex_color(value).is_some()
}

/// The WCAG 2.x contrast ratio between two `#RRGGBB` colours,
/// 1.0 (identical) to 21.0 (black on white). `None` for invalid hex.
#[must_use]
pub fn contrast_ratio(foreground: &str, background: &str) -> Option<f64> {
    fn luminance(value: &str) -> Option<f64> {
        let (r, g, b) = parse_hex_color(value)?;
        let linear = |channel: u8| {
            let c = f64::from(channel) / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        };
        Some(0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b))
    }
    let (a, b) = (luminance(foreground)?, luminance(background)?);
    let (lighter, darker) = if a >= b { (a, b) } else { (b, a) };
    Some((lighter + 0.05) / (darker + 0.05))
}

/// The built-in scheme names, as shown to the user.
pub const BUILTIN_THEME_NAMES: [&str; 3] = ["Midnight", "Parchment", "Ink"];

/// The built-in scheme ids, as stored in `settings.json` (`theme`).
pub const BUILTIN_THEME_IDS: [&str; 3] = ["midnight", "parchment", "ink"];

/// Whether `name` names a built-in scheme, by display name or id, in
/// any case.
#[must_use]
pub fn is_builtin_name(name: &str) -> bool {
    let name = name.trim();
    BUILTIN_THEME_NAMES
        .iter()
        .chain(BUILTIN_THEME_IDS.iter())
        .any(|builtin| builtin.eq_ignore_ascii_case(name))
}

/// The built-in scheme `name` refers to (display name or id, any case).
#[must_use]
pub fn builtin_theme(name: &str) -> Option<CustomTheme> {
    let name = name.trim();
    builtin_themes().into_iter().find(|theme| {
        theme.name.eq_ignore_ascii_case(name)
            || BUILTIN_THEME_IDS
                .iter()
                .zip(BUILTIN_THEME_NAMES.iter())
                .any(|(id, label)| {
                    label.eq_ignore_ascii_case(&theme.name) && id.eq_ignore_ascii_case(name)
                })
    })
}

/// The three built-in schemes, in picker order, in the shared format.
///
/// These values are the desktop shell's palettes; the UI crate tests that
/// its GPUI palettes and these never drift apart.
#[must_use]
pub fn builtin_themes() -> Vec<CustomTheme> {
    vec![
        CustomTheme {
            name: "Midnight".into(),
            is_dark: true,
            colors: ThemeColors {
                app_bg: "#0A1018".into(),
                panel_bg: "#0E1622".into(),
                bar_bg: "#0B131E".into(),
                card_bg: "#141D2B".into(),
                card_active_bg: "#1E2C42".into(),
                border: "#1D2A3D".into(),
                text: "#E6EDF7".into(),
                text_muted: "#8397B0".into(),
                text_faint: "#5D708A".into(),
                accent: "#38BDF8".into(),
                tag_bg: "#153043".into(),
                tag_text: "#7DD3FC".into(),
                button_bg: "#1A2637".into(),
                button_hover_bg: "#24344A".into(),
                code_bg: "#0B1220".into(),
                logo_stroke: "#F2E4D4".into(),
                logo_badge_bg: "#16293B".into(),
                on_accent: "#06121C".into(),
            },
        },
        CustomTheme {
            name: "Parchment".into(),
            is_dark: false,
            colors: ThemeColors {
                app_bg: "#F7EEE2".into(),
                panel_bg: "#F2E4D4".into(),
                bar_bg: "#ECDCC6".into(),
                card_bg: "#FBF5EC".into(),
                card_active_bg: "#E8D3B4".into(),
                border: "#DCC6A5".into(),
                text: "#2B2118".into(),
                text_muted: "#6B5A49".into(),
                text_faint: "#947F68".into(),
                accent: "#9A6333".into(),
                tag_bg: "#EADCC4".into(),
                tag_text: "#7A4F28".into(),
                button_bg: "#ECDFCA".into(),
                button_hover_bg: "#E1CDB0".into(),
                code_bg: "#F8F1E6".into(),
                logo_stroke: "#1F2937".into(),
                logo_badge_bg: "#EADCC4".into(),
                on_accent: "#FDF8F2".into(),
            },
        },
        CustomTheme {
            name: "Ink".into(),
            is_dark: true,
            colors: ThemeColors {
                app_bg: "#14110E".into(),
                panel_bg: "#1B1713".into(),
                bar_bg: "#181410".into(),
                card_bg: "#231E19".into(),
                card_active_bg: "#352C23".into(),
                border: "#342C23".into(),
                text: "#F2E4D4".into(),
                text_muted: "#B9A58C".into(),
                text_faint: "#8A7862".into(),
                accent: "#D9A441".into(),
                tag_bg: "#3A2F1C".into(),
                tag_text: "#E8C789".into(),
                button_bg: "#2A231C".into(),
                button_hover_bg: "#3A3026".into(),
                code_bg: "#0F0D0B".into(),
                logo_stroke: "#F2E4D4".into(),
                logo_badge_bg: "#2C241C".into(),
                on_accent: "#241A08".into(),
            },
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> CustomTheme {
        let mut theme = builtin_theme("Midnight").expect("builtin");
        theme.name = "Example".into();
        theme
    }

    #[test]
    fn theme_json_round_trips_in_the_documented_shape() {
        let theme = example();
        let text = serde_json::to_string(&theme).expect("serialise");
        // Exact top-level shape and key order: name, is_dark, colors.
        assert!(
            text.starts_with(r##"{"name":"Example","is_dark":true,"colors":{"app_bg":"#0A1018""##),
            "got: {text}"
        );
        let value: serde_json::Value = serde_json::from_str(&text).expect("json");
        let colors = value["colors"].as_object().expect("colors object");
        assert_eq!(colors.len(), THEME_ROLES.len());
        for role in THEME_ROLES {
            assert!(colors.contains_key(role), "missing {role}");
        }
        let back: CustomTheme = serde_json::from_str(&text).expect("parse back");
        assert_eq!(theme, back);
        back.validate_custom().expect("valid custom theme");
    }

    #[test]
    fn theme_json_rejects_missing_and_unknown_roles() {
        let text = serde_json::to_string(&example()).expect("serialise");
        let missing = text.replace(r##""accent":"#38BDF8","##, "");
        assert!(serde_json::from_str::<CustomTheme>(&missing).is_err());
        let unknown = text.replace(r#""accent""#, r#""highlight""#);
        assert!(serde_json::from_str::<CustomTheme>(&unknown).is_err());
        let extra = text.replace(r#""is_dark":true"#, r#""is_dark":true,"author":"x""#);
        assert!(serde_json::from_str::<CustomTheme>(&extra).is_err());
    }

    #[test]
    fn hex_validation_is_exactly_rrggbb() {
        assert_eq!(parse_hex_color("#0A1018"), Some((10, 16, 24)));
        assert_eq!(parse_hex_color("#abcdef"), Some((0xab, 0xcd, 0xef)));
        for bad in [
            "0A1018",
            "#ABC",
            "#AABBCCDD",
            "#GGGGGG",
            " #AABBCC",
            "#AABBC",
            "",
        ] {
            assert_eq!(parse_hex_color(bad), None, "{bad:?} must be refused");
        }
        let mut theme = example();
        theme.colors.accent = "sky".into();
        assert!(matches!(
            theme.validate(),
            Err(ThemeError::InvalidColor { role: "accent", .. })
        ));
    }

    #[test]
    fn normalization_canonicalises_name_and_colours() {
        let mut theme = example();
        theme.name = "  Example  ".into();
        theme.colors.app_bg = "#0a1018".into();
        let normalized = theme.normalized();
        assert_eq!(normalized.name, "Example");
        assert_eq!(normalized.colors.app_bg, "#0A1018");
    }

    #[test]
    fn builtin_names_are_reserved_for_custom_themes() {
        for name in ["Midnight", "midnight", "PARCHMENT", "ink"] {
            let mut theme = example();
            theme.name = name.into();
            theme.validate().expect("the format itself is fine");
            assert!(
                matches!(theme.validate_custom(), Err(ThemeError::ReservedName(_))),
                "{name} must be reserved"
            );
            assert!(builtin_theme(name).is_some(), "{name} resolves");
        }
        assert!(builtin_theme("Example").is_none());
    }

    #[test]
    fn builtins_validate_and_pass_contrast() {
        let builtins = builtin_themes();
        assert_eq!(builtins.len(), 3);
        for theme in &builtins {
            theme.validate().expect("builtin validates");
            assert!(
                theme.contrast_warnings().is_empty(),
                "{} must be readable: {:?}",
                theme.name,
                theme.contrast_warnings()
            );
        }
        assert!(builtins[0].is_dark && !builtins[1].is_dark && builtins[2].is_dark);
    }

    #[test]
    fn contrast_ratio_matches_wcag_reference_points() {
        let black_on_white = contrast_ratio("#000000", "#FFFFFF").expect("valid");
        assert!((black_on_white - 21.0).abs() < 0.01, "got {black_on_white}");
        let same = contrast_ratio("#123456", "#123456").expect("valid");
        assert!((same - 1.0).abs() < 0.001, "got {same}");
        // Order does not matter.
        assert_eq!(
            contrast_ratio("#000000", "#FFFFFF"),
            contrast_ratio("#FFFFFF", "#000000")
        );
        assert_eq!(contrast_ratio("black", "#FFFFFF"), None);
    }

    #[test]
    fn low_contrast_text_and_accent_warn() {
        let mut theme = example();
        theme.colors.text = theme.colors.app_bg.clone();
        theme.colors.accent = "#101820".into();
        let warnings = theme.contrast_warnings();
        assert_eq!(warnings.len(), 2);
        assert_eq!(warnings[0].foreground, "text");
        assert_eq!(warnings[0].minimum, 4.5);
        assert_eq!(warnings[1].foreground, "accent");
        assert_eq!(warnings[1].minimum, 3.0);
        assert!(warnings[0].to_string().contains("text on app_bg"));
    }
}
