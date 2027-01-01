import SwiftUI

// The colour schemes of the Scholara shell: the three desktop palettes
// (Midnight / Parchment / Ink, copied value-for-value from
// `crates/scholara-ui/src/theme.rs`) plus user-made custom themes.
// Android and iOS share the same roles and the same custom-theme JSON
// interchange shape, so a theme exported on one phone imports on the other:
// {"name":...,"is_dark":bool,"colors":{"app_bg":"#0A1018",...}}

extension Color {
    init(hex: UInt32) {
        let red = Double((hex >> 16) & 0xFF) / 255.0
        let green = Double((hex >> 8) & 0xFF) / 255.0
        let blue = Double(hex & 0xFF) / 255.0
        self.init(red: red, green: green, blue: blue)
    }
}

/// One complete colour scheme; every role the shell paints with.
struct Palette {
    let appBg: Color
    let panelBg: Color
    let barBg: Color
    let cardBg: Color
    let cardActiveBg: Color
    let border: Color
    let text: Color
    let textMuted: Color
    let textFaint: Color
    let accent: Color
    let tagBg: Color
    let tagText: Color
    let buttonBg: Color
    let buttonHoverBg: Color
    let codeBg: Color
    let logoStroke: Color
    let logoBadgeBg: Color
    let onAccent: Color
    let isDark: Bool
}

/// The schemes the user can choose between. Raw values match the names the
/// desktop stores in settings.json ("midnight" / "parchment" / "ink").
enum ThemeId: String, CaseIterable {
    case midnight
    case parchment
    case ink

    var label: String {
        switch self {
        case .midnight: return "Midnight"
        case .parchment: return "Parchment"
        case .ink: return "Ink"
        }
    }

    var themeDescription: String {
        switch self {
        case .midnight: return "Blue-slate dark theme · matches the app mockup"
        case .parchment: return "Warm paper light theme · the logo in ink"
        case .ink: return "Warm dark theme · the logo in cream, gold accent"
        }
    }

    var palette: Palette {
        switch self {
        case .midnight: return ThemeId.midnightPalette
        case .parchment: return ThemeId.parchmentPalette
        case .ink: return ThemeId.inkPalette
        }
    }

    // Midnight — the original blue-slate scheme.
    private static let midnightPalette = Palette(
        appBg: Color(hex: 0x0a1018),
        panelBg: Color(hex: 0x0e1622),
        barBg: Color(hex: 0x0b131e),
        cardBg: Color(hex: 0x141d2b),
        cardActiveBg: Color(hex: 0x1e2c42),
        border: Color(hex: 0x1d2a3d),
        text: Color(hex: 0xe6edf7),
        textMuted: Color(hex: 0x8397b0),
        textFaint: Color(hex: 0x5d708a),
        accent: Color(hex: 0x38bdf8),
        tagBg: Color(hex: 0x153043),
        tagText: Color(hex: 0x7dd3fc),
        buttonBg: Color(hex: 0x1a2637),
        buttonHoverBg: Color(hex: 0x24344a),
        codeBg: Color(hex: 0x0b1220),
        logoStroke: Color(hex: 0xf2e4d4),
        logoBadgeBg: Color(hex: 0x16293b),
        onAccent: Color(hex: 0x06121c),
        isDark: true
    )

    // Parchment — warm paper light scheme, the mark drawn in ink.
    private static let parchmentPalette = Palette(
        appBg: Color(hex: 0xf7eee2),
        panelBg: Color(hex: 0xf2e4d4),
        barBg: Color(hex: 0xecdcc6),
        cardBg: Color(hex: 0xfbf5ec),
        cardActiveBg: Color(hex: 0xe8d3b4),
        border: Color(hex: 0xdcc6a5),
        text: Color(hex: 0x2b2118),
        textMuted: Color(hex: 0x6b5a49),
        textFaint: Color(hex: 0x947f68),
        accent: Color(hex: 0x9a6333),
        tagBg: Color(hex: 0xeadcc4),
        tagText: Color(hex: 0x7a4f28),
        buttonBg: Color(hex: 0xecdfca),
        buttonHoverBg: Color(hex: 0xe1cdb0),
        codeBg: Color(hex: 0xf8f1e6),
        logoStroke: Color(hex: 0x1f2937),
        logoBadgeBg: Color(hex: 0xeadcc4),
        onAccent: Color(hex: 0xfdf8f2),
        isDark: false
    )

    // Ink — dark warm scheme, brand cream text, gold accent.
    private static let inkPalette = Palette(
        appBg: Color(hex: 0x14110e),
        panelBg: Color(hex: 0x1b1713),
        barBg: Color(hex: 0x181410),
        cardBg: Color(hex: 0x231e19),
        cardActiveBg: Color(hex: 0x352c23),
        border: Color(hex: 0x342c23),
        text: Color(hex: 0xf2e4d4),
        textMuted: Color(hex: 0xb9a58c),
        textFaint: Color(hex: 0x8a7862),
        accent: Color(hex: 0xd9a441),
        tagBg: Color(hex: 0x3a2f1c),
        tagText: Color(hex: 0xe8c789),
        buttonBg: Color(hex: 0x2a231c),
        buttonHoverBg: Color(hex: 0x3a3026),
        codeBg: Color(hex: 0x0f0d0b),
        logoStroke: Color(hex: 0xf2e4d4),
        logoBadgeBg: Color(hex: 0x2c241c),
        onAccent: Color(hex: 0x241a08),
        isDark: true
    )
}


// MARK: - Custom themes

/// Colour roles of a custom theme, in editor/export order. Identical
/// to Android's MobileLogic.THEME_ROLES.
enum ThemeRoles {
    static let all: [String] = [
        "app_bg", "panel_bg", "bar_bg", "card_bg", "card_active_bg",
        "border", "text", "text_muted", "text_faint", "accent",
        "tag_bg", "tag_text", "button_bg", "button_hover_bg", "code_bg",
        "logo_stroke", "logo_badge_bg", "on_accent"
    ]

    static let labels: [String: String] = [
        "app_bg": "App background", "panel_bg": "Panel background",
        "bar_bg": "Bar background", "card_bg": "Card background",
        "card_active_bg": "Card active background", "border": "Border",
        "text": "Text", "text_muted": "Text muted", "text_faint": "Text faint",
        "accent": "Accent", "tag_bg": "Tag background", "tag_text": "Tag text",
        "button_bg": "Button background",
        "button_hover_bg": "Button hover background",
        "code_bg": "Code background", "logo_stroke": "Logo stroke",
        "logo_badge_bg": "Logo badge background", "on_accent": "On accent"
    ]
}

/// One custom theme — the exact interchange shape both platforms use.
/// CodingKeys keep the JSON keys snake_case (`is_dark`, role names).
struct CustomTheme: Codable, Equatable, Identifiable {
    var name: String
    var isDark: Bool
    var colors: [String: String]

    var id: String { name }

    enum CodingKeys: String, CodingKey {
        case name
        case isDark = "is_dark"
        case colors
    }

    /// Valid only with a non-empty name and a hex colour for every role;
    /// a partial theme is never applied.
    var isValid: Bool {
        !name.trimmingCharacters(in: .whitespaces).isEmpty
            && ThemeRoles.all.allSatisfy { HexColor.normalise(colors[$0] ?? "") != nil }
    }

    var palette: Palette {
        Palette(colors: colors, isDark: isDark)
    }

    /// Builtin names a custom theme may not take (case-insensitive):
    /// "custom:Midnight" next to the builtin Midnight is a trap.
    static func isReservedName(_ raw: String) -> Bool {
        let name = raw.trimmingCharacters(in: .whitespaces).lowercased()
        return ThemeId.allCases.contains { $0.label.lowercased() == name }
    }

    /// A copy of this palette under a new name (new-theme starting
    /// point clones the ACTIVE palette, not always Midnight).
    func cloned(named newName: String) -> CustomTheme {
        CustomTheme(name: newName, isDark: isDark, colors: colors)
    }

    /// Export JSON. JSONSerialization escapes control characters in
    /// the name, so an imported name with a newline re-exports as
    /// valid JSON that imports again.
    func exportJSON() -> String {
        var colours: [String: String] = [:]
        for role in ThemeRoles.all {
            colours[role] = HexColor.normalise(colors[role] ?? "") ?? "#000000"
        }
        let object: [String: Any] = [
            "name": name, "is_dark": isDark, "colors": colours
        ]
        guard let data = try? JSONSerialization.data(
                withJSONObject: object, options: [.sortedKeys]),
              let text = String(data: data, encoding: .utf8) else {
            return "{}"
        }
        return text
    }

    /// Import a theme JSON. Accepts the shared shape
    /// {"name","is_dark","colors":{roles}} and the flat shape with
    /// roles at the top level; a missing is_dark is inferred from
    /// the app_bg luminance (same rule as Android).
    static func fromJSON(_ data: Data) -> CustomTheme? {
        guard let object = try? JSONSerialization.jsonObject(with: data),
              let root = object as? [String: Any] else {
            return nil
        }
        let name = ((root["name"] as? String) ?? "")
            .trimmingCharacters(in: .whitespaces)
        var colours: [String: String] = [:]
        let nested = root["colors"] as? [String: Any] ?? [:]
        for role in ThemeRoles.all {
            let raw = (nested[role] as? String) ?? (root[role] as? String) ?? ""
            guard let hex = HexColor.normalise(raw) else { return nil }
            colours[role] = hex
        }
        let dark: Bool
        if let flag = root["is_dark"] as? Bool {
            dark = flag
        } else if let flag = root["isDark"] as? Bool {
            dark = flag
        } else {
            dark = HexColor.isDark(colours["app_bg"] ?? "#000000")
        }
        let theme = CustomTheme(name: name, isDark: dark, colors: colours)
        return theme.isValid ? theme : nil
    }
}

extension CustomTheme {
    private struct DynamicKey: CodingKey {
        var stringValue: String
        var intValue: Int? { nil }
        init?(stringValue: String) { self.stringValue = stringValue }
        init?(intValue: Int) { return nil }
    }

    /// Tolerant decoding: missing keys take defaults, roles may sit
    /// at the top level instead of under "colors", and a missing
    /// is_dark is inferred from app_bg luminance. A theme saved by
    /// an older/newer build must never make the whole library
    /// undecodable.
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: DynamicKey.self)
        func string(_ key: String) -> String? {
            guard let codingKey = DynamicKey(stringValue: key) else { return nil }
            return (try? container.decodeIfPresent(String.self, forKey: codingKey)) ?? nil
        }
        func bool(_ key: String) -> Bool? {
            guard let codingKey = DynamicKey(stringValue: key) else { return nil }
            return (try? container.decodeIfPresent(Bool.self, forKey: codingKey)) ?? nil
        }
        name = string("name") ?? ""
        var decoded: [String: String] = [:]
        if let coloursKey = DynamicKey(stringValue: "colors"),
           let nested = (try? container.decodeIfPresent(
                [String: String].self, forKey: coloursKey)) ?? nil {
            decoded = nested
        }
        for role in ThemeRoles.all where decoded[role] == nil {
            if let value = string(role) { decoded[role] = value }
        }
        colors = decoded
        if let flag = bool("is_dark") ?? bool("isDark") {
            isDark = flag
        } else {
            isDark = HexColor.isDark(decoded["app_bg"] ?? "#000000")
        }
    }
}

extension Palette {
    /// Build a palette from role hex strings (custom themes, previews).
    init(colors: [String: String], isDark: Bool) {
        func color(_ role: String) -> Color {
            Color(hexString: colors[role] ?? "#000000")
        }
        self.init(
            appBg: color("app_bg"), panelBg: color("panel_bg"),
            barBg: color("bar_bg"), cardBg: color("card_bg"),
            cardActiveBg: color("card_active_bg"), border: color("border"),
            text: color("text"), textMuted: color("text_muted"),
            textFaint: color("text_faint"), accent: color("accent"),
            tagBg: color("tag_bg"), tagText: color("tag_text"),
            buttonBg: color("button_bg"),
            buttonHoverBg: color("button_hover_bg"), codeBg: color("code_bg"),
            logoStroke: color("logo_stroke"),
            logoBadgeBg: color("logo_badge_bg"), onAccent: color("on_accent"),
            isDark: isDark
        )
    }
}

extension ThemeId {
    /// The builtin as a custom-theme record (editor starting point).
    var themeData: CustomTheme {
        switch self {
        case .midnight:
            return CustomTheme(name: "Midnight", isDark: true, colors: [
                "app_bg": "#0A1018", "panel_bg": "#0E1622", "bar_bg": "#0B131E",
                "card_bg": "#141D2B", "card_active_bg": "#1E2C42",
                "border": "#1D2A3D", "text": "#E6EDF7", "text_muted": "#8397B0",
                "text_faint": "#5D708A", "accent": "#38BDF8", "tag_bg": "#153043",
                "tag_text": "#7DD3FC", "button_bg": "#1A2637",
                "button_hover_bg": "#24344A", "code_bg": "#0B1220",
                "logo_stroke": "#F2E4D4", "logo_badge_bg": "#16293B",
                "on_accent": "#06121C"
            ])
        case .parchment:
            return CustomTheme(name: "Parchment", isDark: false, colors: [
                "app_bg": "#F7EEE2", "panel_bg": "#F2E4D4", "bar_bg": "#ECDCC6",
                "card_bg": "#FBF5EC", "card_active_bg": "#E8D3B4",
                "border": "#DCC6A5", "text": "#2B2118", "text_muted": "#6B5A49",
                "text_faint": "#947F68", "accent": "#9A6333", "tag_bg": "#EADCC4",
                "tag_text": "#7A4F28", "button_bg": "#ECDFCA",
                "button_hover_bg": "#E1CDB0", "code_bg": "#F8F1E6",
                "logo_stroke": "#1F2937", "logo_badge_bg": "#EADCC4",
                "on_accent": "#FDF8F2"
            ])
        case .ink:
            return CustomTheme(name: "Ink", isDark: true, colors: [
                "app_bg": "#14110E", "panel_bg": "#1B1713", "bar_bg": "#181410",
                "card_bg": "#231E19", "card_active_bg": "#352C23",
                "border": "#342C23", "text": "#F2E4D4", "text_muted": "#B9A58C",
                "text_faint": "#8A7862", "accent": "#D9A441", "tag_bg": "#3A2F1C",
                "tag_text": "#E8C789", "button_bg": "#2A231C",
                "button_hover_bg": "#3A3026", "code_bg": "#0F0D0B",
                "logo_stroke": "#F2E4D4", "logo_badge_bg": "#2C241C",
                "on_accent": "#241A08"
            ])
        }
    }
}

/// Hex colour validation/normalisation and WCAG contrast, matching
/// Android's MobileLogic.
enum HexColor {
    /// "#RGB" / "#RRGGBB" (any case) -> "#RRGGBB" uppercase, else nil.
    static func normalise(_ raw: String) -> String? {
        let value = raw.trimmingCharacters(in: .whitespaces)
        let hexDigits = CharacterSet(charactersIn: "0123456789abcdefABCDEF")
        if value.count == 4, value.hasPrefix("#"),
           value.dropFirst().unicodeScalars.allSatisfy({ hexDigits.contains($0) }) {
            var out = "#"
            for character in value.dropFirst() {
                out.append(character)
                out.append(character)
            }
            return out.uppercased()
        }
        if value.count == 7, value.hasPrefix("#"),
           value.dropFirst().unicodeScalars.allSatisfy({ hexDigits.contains($0) }) {
            return value.uppercased()
        }
        return nil
    }

    /// True when the colour reads as a dark background (relative
    /// luminance below the mid-point), for inferring is_dark.
    static func isDark(_ hex: String) -> Bool {
        luminance(hex) < 0.18
    }

    /// Why a draft theme cannot save, or nil when it can. A bad hex
    /// value is reported as a hex error naming the role — never
    /// disguised as a contrast warning.
    static func validationError(name: String,
                                colors: [String: String]) -> String? {
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        if trimmed.isEmpty { return "Give the theme a name." }
        if CustomTheme.isReservedName(trimmed) {
            return "\"\(trimmed)\" is a built-in theme name — pick another."
        }
        for role in ThemeRoles.all
        where normalise(colors[role] ?? "") == nil {
            let label = ThemeRoles.labels[role] ?? role
            return "\(label) is not a valid hex colour (use #RRGGBB)."
        }
        return nil
    }

    /// Contrast warning for a draft whose hex values are all valid,
    /// or nil when text/accent contrast is readable.
    static func contrastWarning(colors: [String: String]) -> String? {
        guard let text = normalise(colors["text"] ?? ""),
              let appBg = normalise(colors["app_bg"] ?? ""),
              let accent = normalise(colors["accent"] ?? ""),
              let onAccent = normalise(colors["on_accent"] ?? "") else {
            return nil
        }
        if contrastRatio(text, appBg) < 4.5 {
            return "Text on the app background has low contrast."
        }
        if contrastRatio(onAccent, accent) < 3.0 {
            return "Text on the accent colour has low contrast."
        }
        return nil
    }

    static func luminance(_ hex: String) -> Double {
        guard let value = normalise(hex) else { return 0 }
        let digits = Array(value.dropFirst())
        var channels: [Double] = []
        for index in 0..<3 {
            let pair = String(digits[index * 2]) + String(digits[index * 2 + 1])
            let component = Double(Int(pair, radix: 16) ?? 0) / 255.0
            channels.append(component <= 0.03928
                ? component / 12.92
                : pow((component + 0.055) / 1.055, 2.4))
        }
        return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2]
    }

    /// WCAG contrast ratio between two hex colours (1.0 ... 21.0).
    static func contrastRatio(_ a: String, _ b: String) -> Double {
        let light = max(luminance(a), luminance(b))
        let dark = min(luminance(a), luminance(b))
        return (light + 0.05) / (dark + 0.05)
    }
}

extension Color {
    init(hexString: String) {
        let value = HexColor.normalise(hexString) ?? "#000000"
        let digits = Array(value.dropFirst())
        func component(_ index: Int) -> Double {
            let pair = String(digits[index * 2]) + String(digits[index * 2 + 1])
            return Double(Int(pair, radix: 16) ?? 0) / 255.0
        }
        self.init(red: component(0), green: component(1), blue: component(2))
    }
}
