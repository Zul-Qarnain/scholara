import SwiftUI

// The colour schemes of the Scholara shell, copied value-for-value from
// `crates/scholara-ui/src/theme.rs` (the desktop palettes). Android and iOS
// are the same design as desktop, so the roles and hex values must not drift:
// if a palette changes in theme.rs, change it here too.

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
