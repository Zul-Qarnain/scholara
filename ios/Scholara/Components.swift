import SwiftUI

// Shared pieces of the shell, identical to the desktop/Android design:
// no bottom tab bar, no floating action button, no Cupertino redesign.

/// The Scholara mark on its badge, as in the desktop top bar.
struct LogoBadge: View {
    let palette: Palette
    var size: CGFloat = 38

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 9)
                .fill(palette.logoBadgeBg)
            Image("ScholaraLogo")
                .resizable()
                .scaledToFit()
                .padding(5)
        }
        .frame(width: size, height: size)
        .overlay(
            RoundedRectangle(cornerRadius: 9)
                .stroke(palette.border, lineWidth: 1)
        )
    }
}

/// A neutral top-bar / toolbar button ("⌘K", "+ Add", "Import", ...).
struct BarButton: View {
    let palette: Palette
    let title: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 12, weight: .semibold))
                .foregroundColor(palette.text)
                .lineLimit(1)
                .fixedSize()
                .padding(.horizontal, 6)
                .padding(.vertical, 8)
                .background(palette.buttonBg)
                .cornerRadius(8)
        }
        .buttonStyle(.plain)
    }
}

/// A filled accent button ("Add", "Save note" is neutral; this is accent).
struct AccentButton: View {
    let palette: Palette
    let title: String
    var enabled: Bool = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 14, weight: .semibold))
                .foregroundColor(enabled ? palette.onAccent : palette.textFaint)
                .padding(.horizontal, 18)
                .padding(.vertical, 9)
                .background(enabled ? palette.accent : palette.buttonBg)
                .cornerRadius(8)
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
    }
}

/// Small uppercase section label ("LIBRARY", "ABSTRACT", "TAGS", ...).
struct SectionLabel: View {
    let palette: Palette
    let title: String

    var body: some View {
        Text(title)
            .font(.system(size: 11, weight: .semibold))
            .foregroundColor(palette.textFaint)
            .kerning(0.6)
    }
}

/// A #tag pill.
struct TagPill: View {
    let palette: Palette
    let title: String

    var body: some View {
        Text(title)
            .font(.system(size: 13, weight: .medium))
            .foregroundColor(palette.tagText)
            .padding(.horizontal, 10)
            .padding(.vertical, 5)
            .background(palette.tagBg)
            .cornerRadius(999)
    }
}

/// Text field with the shell's colours and a muted placeholder.
struct StyledTextField: View {
    let palette: Palette
    let placeholder: String
    @Binding var text: String
    var mono: Bool = false
    var autoCapitalize: Bool = true
    var onSubmit: (() -> Void)? = nil

    var body: some View {
        ZStack(alignment: .leading) {
            if text.isEmpty {
                Text(placeholder)
                    .font(mono ? .system(size: 14, design: .monospaced)
                               : .system(size: 15))
                    .foregroundColor(palette.textFaint)
                    .lineLimit(1)
            }
            TextField("", text: $text)
                .font(mono ? .system(size: 14, design: .monospaced)
                           : .system(size: 15))
                .foregroundColor(palette.text)
                .autocorrectionDisabled(!autoCapitalize)
                .onSubmit { onSubmit?() }
                .textInputAutocapitalization(autoCapitalize ? .sentences : .never)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
        .background(palette.codeBg)
        .cornerRadius(8)
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .stroke(palette.border, lineWidth: 1)
        )
    }
}

/// The top bar: logo badge, name + version line, and the desktop actions.
/// Tapping the badge opens the sidebar drawer (the mobile equivalent of the
/// desktop's always-visible sidebar).
struct TopBar: View {
    let palette: Palette
    let themeLabel: String
    let onLogo: () -> Void
    let onPalette: () -> Void
    let onAdd: () -> Void
    let onImport: () -> Void
    let onSync: () -> Void
    let onSettings: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: 6) {
            Button(action: onLogo) {
                LogoBadge(palette: palette, size: 34)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Open sidebar")

            VStack(alignment: .leading, spacing: 1) {
                Text("Scholara")
                    .font(.system(size: 16, weight: .bold))
                    .foregroundColor(palette.text)
                    .lineLimit(1)
                Text("v0.1.0-alpha.8")
                    .font(.system(size: 9))
                    .foregroundColor(palette.textMuted)
                    .lineLimit(1)
                Text("local-first · \(themeLabel)")
                    .font(.system(size: 9))
                    .foregroundColor(palette.textMuted)
                    .lineLimit(1)
            }
            .frame(width: 96, alignment: .leading)

            Spacer(minLength: 0)

            BarButton(palette: palette, title: "⌘K", action: onPalette)
            BarButton(palette: palette, title: "+ Add", action: onAdd)
            BarButton(palette: palette, title: "Import", action: onImport)
            BarButton(palette: palette, title: "Sync", action: onSync)
            BarButton(palette: palette, title: "⚙", action: onSettings)
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 10)
        .background(palette.barBg)
    }
}
