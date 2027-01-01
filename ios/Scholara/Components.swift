import SwiftUI

// Shared pieces of the mobile v3 shell — identical layout, labels and
// tokens on Android: hamburger + logo + one-line title + icon actions
// + overflow on top, Library/Search/＋/Queue/Settings bottom
// navigation, edge-swipe drawer. Touch targets at least 48pt.

/// The Scholara mark on its badge. The artwork is tinted with the
/// theme's logo stroke (cream on Midnight/Ink, ink on Parchment) so
/// it is visible in every theme, custom ones included.
struct LogoBadge: View {
    let palette: Palette
    var size: CGFloat = 38

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 9)
                .fill(palette.logoBadgeBg)
            Image("ScholaraLogo")
                .renderingMode(.template)
                .resizable()
                .scaledToFit()
                .foregroundColor(palette.logoStroke)
                .padding(5)
        }
        .frame(width: size, height: size)
        .overlay(
            RoundedRectangle(cornerRadius: 9)
                .stroke(palette.border, lineWidth: 1)
        )
    }
}

/// The update mark: a download arrow into a tray, drawn with the
/// same 2-unit stroke as the desktop Lucide-style icon set (no
/// emoji, no font glyph), in an accent-tinted badge. Used by the
/// Settings update row; Android draws the identical mark.
struct DownloadBadge: View {
    let palette: Palette
    var size: CGFloat = 40

    var body: some View {
        ZStack {
            RoundedRectangle(cornerRadius: 10)
                .fill(palette.tagBg)
            Canvas { context, canvasSize in
                let side = min(canvasSize.width, canvasSize.height)
                let inset = side * 0.24
                let u = (side - 2 * inset) / 24
                func point(_ x: CGFloat, _ y: CGFloat) -> CGPoint {
                    CGPoint(x: inset + x * u, y: inset + y * u)
                }
                var path = Path()
                // Tray: M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4
                path.move(to: point(21, 15))
                path.addLine(to: point(21, 19))
                path.addQuadCurve(to: point(19, 21),
                                  control: point(21, 21))
                path.addLine(to: point(5, 21))
                path.addQuadCurve(to: point(3, 19),
                                  control: point(3, 21))
                path.addLine(to: point(3, 15))
                // Arrow head + shaft.
                path.move(to: point(7, 10))
                path.addLine(to: point(12, 15))
                path.addLine(to: point(17, 10))
                path.move(to: point(12, 15))
                path.addLine(to: point(12, 3))
                context.stroke(
                    path,
                    with: .color(palette.accent),
                    style: StrokeStyle(lineWidth: 2 * u,
                                       lineCap: .round,
                                       lineJoin: .round))
            }
        }
        .frame(width: size, height: size)
        .accessibilityLabel("Automatic updates")
    }
}

/// A 48pt icon button (☰, ＋, ⌕, ⋮, ✕…): every glyph the same
/// 24pt in the same 48pt square, so a row sits on one baseline.
/// Identical on Android.
struct IconButton: View {
    let palette: Palette
    let glyph: String
    let label: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(glyph)
                .font(.system(size: 24))
                .foregroundColor(palette.text)
                .lineLimit(1)
                .frame(width: 48, height: 48)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label)
    }
}

/// A neutral toolbar button ("Edit", "Restore", ...), 48pt tall.
struct BarButton: View {
    let palette: Palette
    let title: String
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 14, weight: .semibold))
                .foregroundColor(palette.text)
                .lineLimit(1)
                .padding(.horizontal, 14)
                .frame(minHeight: 48)
                .background(palette.buttonBg)
                .cornerRadius(8)
        }
        .buttonStyle(.plain)
    }
}

/// A filled accent button, 48pt tall.
struct AccentButton: View {
    let palette: Palette
    let title: String
    var enabled: Bool = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 15, weight: .semibold))
                .foregroundColor(enabled ? palette.onAccent : palette.textFaint)
                .lineLimit(1)
                .padding(.horizontal, 18)
                .frame(minHeight: 48)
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

/// A #tag pill, 48pt touch target.
struct TagPill: View {
    let palette: Palette
    let title: String

    var body: some View {
        Text(title)
            .font(.system(size: 13, weight: .medium))
            .foregroundColor(palette.tagText)
            .lineLimit(1)
            .padding(.horizontal, 14)
            .frame(minHeight: 48)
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
        .frame(minHeight: 48)
        .background(palette.codeBg)
        .cornerRadius(8)
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .stroke(palette.border, lineWidth: 1)
        )
    }
}

/// A sort chip: every chip exactly 40pt tall, same 14pt horizontal
/// padding and 13pt label, selected one outlined in accent.
/// Identical on Android.
struct SortChip: View {
    let palette: Palette
    let title: String
    let selected: Bool
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 13, weight: selected ? .bold : .semibold))
                .foregroundColor(palette.text)
                .lineLimit(1)
                .fixedSize()
                .padding(.horizontal, 14)
                .frame(height: 40)
                .background(selected ? palette.cardActiveBg : palette.buttonBg)
                .cornerRadius(8)
                .overlay(
                    RoundedRectangle(cornerRadius: 8)
                        .stroke(selected ? palette.accent : Color.clear,
                                lineWidth: 1)
                )
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }
}

/// The v3 top bar: ☰ (48pt) + logo + "Scholara" (one line,
/// ellipsised, min width 72, never wraps) + ＋ / ⌕ / ⋮ icon actions.
/// Below 360pt the search icon collapses into the overflow. Overflow
/// holds Import / Sync / Backup / Settings and the command palette.
struct TopBar: View {
    let palette: Palette
    let width: CGFloat
    let onDrawer: () -> Void
    let onPalette: () -> Void
    let onAdd: () -> Void
    let onImport: () -> Void
    let onSync: () -> Void
    let onBackup: () -> Void
    let onSettings: () -> Void
    let onSearch: () -> Void

    @State private var showOverflow = false

    var body: some View {
        HStack(alignment: .center, spacing: 0) {
            IconButton(palette: palette, glyph: "☰",
                       label: "Open navigation drawer", action: onDrawer)
            Button(action: onDrawer) {
                LogoBadge(palette: palette, size: 36)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Scholara")

            Text("Scholara")
                .font(.system(size: 19, weight: .bold))
                .foregroundColor(palette.text)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(minWidth: 72, alignment: .leading)
                .padding(.leading, 8)

            Spacer(minLength: 0)

            IconButton(palette: palette, glyph: "＋",
                       label: "Add paper", action: onAdd)
            if width >= 360 {
                IconButton(palette: palette, glyph: "⌕",
                           label: "Search", action: onSearch)
            }
            IconButton(palette: palette, glyph: "⋮", label: "More actions") {
                showOverflow = true
            }
        }
        .padding(.horizontal, 4)
        .frame(height: 56)
        .background(palette.barBg)
        .confirmationDialog("Scholara", isPresented: $showOverflow,
                            titleVisibility: .visible) {
            Button("Command palette") { onPalette() }
            Button("Import BibTeX / RIS") { onImport() }
            Button("Sync") { onSync() }
            Button("Backup") { onBackup() }
            Button("Settings") { onSettings() }
            Button("Cancel", role: .cancel) {}
        }
    }
}

/// Bottom navigation: Library / Search / centre ＋ Add (accent
/// circle) / Queue / Settings. Height 64 plus the home-indicator
/// safe area, which the shell adds below it.
struct BottomNav: View {
    let palette: Palette
    /// library / search / queue / settings / ""
    let active: String
    let onLibrary: () -> Void
    let onSearch: () -> Void
    let onAdd: () -> Void
    let onQueue: () -> Void
    let onSettings: () -> Void

    var body: some View {
        HStack(alignment: .center, spacing: 0) {
            item(glyph: "▤", label: "Library", key: "library", action: onLibrary)
            item(glyph: "⌕", label: "Search", key: "search", action: onSearch)

            Button(action: onAdd) {
                Text("＋")
                    .font(.system(size: 28, weight: .bold))
                    .foregroundColor(palette.onAccent)
                    .lineLimit(1)
                    .frame(width: 52, height: 52)
                    .background(palette.accent)
                    .clipShape(Circle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Add paper")
            .frame(maxWidth: .infinity, minHeight: 56)

            item(glyph: "☰", label: "Queue", key: "queue", action: onQueue)
            item(glyph: "⚙", label: "Settings", key: "settings", action: onSettings)
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 4)
        .frame(height: 64)
        .background(palette.barBg)
    }

    /// 24pt glyph in a fixed 28pt box over a 12pt label in a fixed
    /// 16pt box, centred in a 56pt cell — baselines line up across
    /// tabs. The selected tab (Library is home) gets a filled pill.
    private func item(glyph: String, label: String, key: String,
                      action: @escaping () -> Void) -> some View {
        let isActive = active == key
        return Button(action: action) {
            VStack(spacing: 0) {
                Text(glyph)
                    .font(.system(size: 24, weight: isActive ? .bold : .regular))
                    .lineLimit(1)
                    .frame(height: 28)
                Text(label)
                    .font(.system(size: 12, weight: isActive ? .bold : .regular))
                    .lineLimit(1)
                    .frame(height: 16)
            }
            .foregroundColor(isActive ? palette.accent : palette.textMuted)
            .frame(maxWidth: .infinity, minHeight: 56)
            .background(isActive ? palette.cardActiveBg : Color.clear)
            .cornerRadius(12)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label == "Library" ? "Library (home)" : label)
    }
}

/// Undo snackbar above the bottom navigation.
struct UndoSnackbar: View {
    let palette: Palette
    let message: String
    let onUndo: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Text(message)
                .font(.system(size: 14))
                .foregroundColor(palette.text)
                .lineLimit(2)
            Spacer(minLength: 0)
            Button(action: onUndo) {
                Text("Undo")
                    .font(.system(size: 15, weight: .bold))
                    .foregroundColor(palette.accent)
                    .frame(minWidth: 56, minHeight: 48)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
        }
        .padding(.leading, 16)
        .padding(.trailing, 8)
        .padding(.vertical, 4)
        .background(palette.cardActiveBg)
        .cornerRadius(10)
        .overlay(
            RoundedRectangle(cornerRadius: 10)
                .stroke(palette.border, lineWidth: 1)
        )
        .padding(.horizontal, 14)
    }
}
