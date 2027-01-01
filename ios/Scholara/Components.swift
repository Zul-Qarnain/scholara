import SwiftUI
import UIKit

extension Font {
    /// Dynamic-Type-scaled app font: the point size is the size at the
    /// default (.large) content size and grows/shrinks with the user's
    /// system text size, unlike a fixed `.system(size:)`.
    static func app(_ size: CGFloat, weight: Font.Weight = .regular,
                    design: Font.Design = .default) -> Font {
        // SwiftUI has no Font.system(size:relativeTo:); scale the
        // point size with UIFontMetrics so Dynamic Type applies.
        // Views re-render when the content size category changes,
        // so the scaled value stays current.
        let scaled = UIFontMetrics(forTextStyle: .body)
            .scaledValue(for: size)
        let base = Font.system(size: scaled).weight(weight)
        return design == .monospaced ? base.monospaced() : base
    }
}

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
    var systemName: String? = nil
    var enabled: Bool = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Group {
                if let systemName = systemName {
                    Image(systemName: systemName)
                        .font(.app(21, weight: .medium))
                } else {
                    Text(glyph)
                        .font(.app(24))
                }
            }
            .foregroundColor(enabled ? palette.text : palette.textFaint)
            .lineLimit(1)
            .frame(minWidth: 48, minHeight: 48)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
        .accessibilityLabel(label)
    }
}

/// A neutral toolbar button ("Edit", "Restore", ...), 48pt tall.
struct BarButton: View {
    let palette: Palette
    let title: String
    var destructive: Bool = false
    var fullWidth: Bool = false
    var enabled: Bool = true
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.app(14, weight: .semibold))
                .foregroundColor(!enabled ? palette.textFaint
                                 : destructive ? Color(hex: 0xf87171)
                                 : palette.text)
                .lineLimit(2)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 14)
                .padding(.vertical, 6)
                .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: 48)
                .background(palette.buttonBg)
                .cornerRadius(8)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!enabled)
    }
}

/// A filled accent button, 48pt tall.
struct AccentButton: View {
    let palette: Palette
    let title: String
    var enabled: Bool = true
    var fullWidth: Bool = false
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            Text(title)
                .font(.app(15, weight: .semibold))
                .foregroundColor(enabled ? palette.onAccent : palette.textFaint)
                .lineLimit(2)
                .multilineTextAlignment(.center)
                .padding(.horizontal, 18)
                .padding(.vertical, 6)
                .frame(maxWidth: fullWidth ? .infinity : nil, minHeight: 48)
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
            .font(.app(11, weight: .semibold))
            .foregroundColor(palette.textFaint)
            .kerning(0.6)
    }
}

/// A #tag pill (compact visual height; tappable uses wrap it in a
/// 48pt frame).
struct TagPill: View {
    let palette: Palette
    let title: String

    var body: some View {
        Text(title)
            .font(.app(13, weight: .medium))
            .foregroundColor(palette.tagText)
            .lineLimit(1)
            .padding(.horizontal, 12)
            .padding(.vertical, 5)
            .frame(minHeight: 32)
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
    var label: String? = nil
    var keyboard: UIKeyboardType = .default
    var autoFocus: Bool = false
    var showClear: Bool = false
    var enabled: Bool = true
    var onSubmit: (() -> Void)? = nil

    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 4) {
            ZStack(alignment: .leading) {
                if text.isEmpty {
                    Text(placeholder)
                        .font(mono ? .app(14, design: .monospaced) : .app(15))
                        .foregroundColor(palette.textFaint)
                        .lineLimit(1)
                        .accessibilityHidden(true)
                }
                TextField("", text: $text)
                    .font(mono ? .app(14, design: .monospaced) : .app(15))
                    .foregroundColor(enabled ? palette.text : palette.textFaint)
                    .autocorrectionDisabled(!autoCapitalize)
                    .keyboardType(keyboard)
                    .focused($focused)
                    .disabled(!enabled)
                    .submitLabel(.done)
                    .onSubmit {
                        focused = false
                        onSubmit?()
                    }
                    .textInputAutocapitalization(autoCapitalize ? .sentences : .never)
                    .accessibilityLabel(label ?? placeholder)
            }
            if showClear, !text.isEmpty {
                Button {
                    text = ""
                    focused = true
                } label: {
                    Text("✕")
                        .font(.app(15, weight: .semibold))
                        .foregroundColor(palette.textMuted)
                        .frame(minWidth: 48, minHeight: 48)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Clear text")
            }
        }
        .padding(.leading, 12)
        .padding(.trailing, showClear && !text.isEmpty ? 0 : 12)
        .frame(minHeight: 48)
        .onAppear {
            if autoFocus {
                DispatchQueue.main.async { focused = true }
            }
        }
        .background(palette.codeBg)
        .cornerRadius(8)
        .overlay(
            RoundedRectangle(cornerRadius: 8)
                .stroke(palette.border, lineWidth: 1)
        )
    }
}

/// A sort chip: at least 48pt tall, same 14pt horizontal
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
                .font(.app(13, weight: selected ? .bold : .semibold))
                .foregroundColor(palette.text)
                .lineLimit(1)
                .padding(.horizontal, 14)
                .padding(.vertical, 6)
                .frame(minHeight: 48)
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
        .accessibilityAddTraits(selected ? [.isSelected] : [])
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
    /// Permanent-drawer widths: the hamburger is honestly disabled.
    var drawerEnabled: Bool = true
    /// Selection mode disables the top-bar actions.
    var actionsEnabled: Bool = true

    @State private var showOverflow = false

    var body: some View {
        HStack(alignment: .center, spacing: 0) {
            IconButton(palette: palette, glyph: "☰",
                       label: drawerEnabled
                           ? "Open navigation drawer"
                           : "Navigation drawer is always visible",
                       enabled: drawerEnabled, action: onDrawer)
            Button(action: onDrawer) {
                LogoBadge(palette: palette, size: 36)
                    .frame(minWidth: 48, minHeight: 48)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .disabled(!drawerEnabled)
            .accessibilityLabel(drawerEnabled
                                ? "Scholara, open navigation drawer"
                                : "Scholara")

            Text("Scholara")
                .font(.app(19, weight: .bold))
                .foregroundColor(palette.text)
                .lineLimit(1)
                .truncationMode(.tail)
                .frame(minWidth: 72, alignment: .leading)
                .padding(.leading, 8)

            Spacer(minLength: 0)

            IconButton(palette: palette, glyph: "＋",
                       label: "Add paper", enabled: actionsEnabled,
                       action: onAdd)
            if width >= 360 {
                IconButton(palette: palette, glyph: "⌕",
                           label: "Search", systemName: "magnifyingglass",
                           enabled: actionsEnabled, action: onSearch)
            }
            IconButton(palette: palette, glyph: "⋮", label: "More actions",
                       enabled: actionsEnabled) {
                showOverflow = true
            }
        }
        .padding(.horizontal, 4)
        .frame(minHeight: 56)
        .background(palette.barBg)
        .confirmationDialog("Scholara", isPresented: $showOverflow,
                            titleVisibility: .visible) {
            Button("Search") { onSearch() }
            Button("Command palette") { onPalette() }
            Button("Import BibTeX / RIS") { onImport() }
            Button("Sync (not available yet)") { onSync() }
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
            item(systemName: "books.vertical", label: "Library",
                 key: "library", action: onLibrary)
            item(systemName: "magnifyingglass", label: "Search",
                 key: "search", action: onSearch)

            Button(action: onAdd) {
                Text("＋")
                    .font(.app(28, weight: .bold))
                    .foregroundColor(palette.onAccent)
                    .lineLimit(1)
                    .frame(width: 52, height: 52)
                    .background(palette.accent)
                    .clipShape(Circle())
                    .frame(maxWidth: .infinity, minHeight: 56)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Add paper")

            item(systemName: "list.bullet", label: "Queue",
                 key: "queue", action: onQueue)
            item(systemName: "gearshape", label: "Settings",
                 key: "settings", action: onSettings)
        }
        .padding(.horizontal, 4)
        .padding(.vertical, 2)
        .frame(minHeight: 60)
        .background(palette.barBg)
    }

    /// 24pt glyph in a fixed 28pt box over a 12pt label in a fixed
    /// 16pt box, centred in a 56pt cell — baselines line up across
    /// tabs. The selected tab (Library is home) gets a filled pill.
    private func item(systemName: String, label: String, key: String,
                      action: @escaping () -> Void) -> some View {
        let isActive = active == key
        return Button(action: action) {
            VStack(spacing: 1) {
                Image(systemName: systemName)
                    .font(.app(21, weight: isActive ? .bold : .regular))
                    .lineLimit(1)
                    .frame(minHeight: 26)
                Text(label)
                    .font(.app(12, weight: isActive ? .bold : .regular))
                    .lineLimit(2)
                    .multilineTextAlignment(.center)
                    .frame(minHeight: 15)
            }
            .foregroundColor(isActive ? palette.accent : palette.textMuted)
            .frame(maxWidth: .infinity, minHeight: 56)
            .background(isActive ? palette.cardActiveBg : Color.clear)
            .cornerRadius(12)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityLabel(label == "Library" ? "Library (home)" : label)
        .accessibilityAddTraits(isActive ? [.isSelected] : [])
    }
}

/// Undo snackbar above the bottom navigation.
struct UndoSnackbar: View {
    let palette: Palette
    let message: String
    var onDismiss: (() -> Void)? = nil
    let onUndo: () -> Void

    var body: some View {
        HStack(spacing: 10) {
            Text(message)
                .font(.app(14))
                .foregroundColor(palette.text)
                .lineLimit(2)
            Spacer(minLength: 0)
            Button(action: onUndo) {
                Text("Undo")
                    .font(.app(15, weight: .bold))
                    .foregroundColor(palette.accent)
                    .frame(minWidth: 56, minHeight: 48)
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            if let onDismiss = onDismiss {
                Button(action: onDismiss) {
                    Text("✕")
                        .font(.app(15, weight: .semibold))
                        .foregroundColor(palette.textMuted)
                        .frame(minWidth: 48, minHeight: 48)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel("Dismiss")
            }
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
