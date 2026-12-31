import SwiftUI

// Screens 4–6: Add by identifier, the ⌘K command palette, and Settings.
// Add/palette are centred cards over a dimmed library, as in the design —
// not iOS sheets.

// MARK: - Add by identifier (screen 4)

struct AddView: View {
    @ObservedObject var store: LibraryStore
    /// Prefilled identifier (screenshot routing only; normally empty).
    let prefill: String
    let onClose: () -> Void
    let onAdded: (String) -> Void

    @State private var identifier = ""
    @State private var manual = false
    @State private var notice: String? = nil
    // Manual form.
    @State private var title = ""
    @State private var authors = ""
    @State private var year = ""
    @State private var venue = ""
    @State private var doi = ""
    @State private var type = "journal-article"
    @State private var formError: String? = nil

    private var palette: Palette { store.palette }
    private var kind: IdentifierKind? { IdentifierValidator.kind(of: identifier) }
    private var identifierValid: Bool { kind != nil }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if manual {
                manualForm
            } else {
                identifierForm
            }
        }
        .padding(18)
        .frame(maxWidth: 520)
        .background(palette.panelBg)
        .cornerRadius(14)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .stroke(palette.border, lineWidth: 1)
        )
        .padding(.horizontal, 18)
        .onAppear {
            if identifier.isEmpty { identifier = prefill }
        }
    }

    @ViewBuilder
    private var identifierForm: some View {
        Text("Add by identifier")
            .font(.system(size: 19, weight: .bold))
            .foregroundColor(palette.text)
        Text("Paste a DOI, arXiv ID, ISBN or PMID. Scholara fetches metadata and a legal open-access PDF when one exists.")
            .font(.system(size: 14))
            .foregroundColor(palette.textMuted)
            .fixedSize(horizontal: false, vertical: true)

        StyledTextField(palette: palette, placeholder: "10.0000/example.alpha",
                        text: $identifier, mono: true, autoCapitalize: false)

        if !identifier.trimmingCharacters(in: .whitespaces).isEmpty {
            if let kind = kind {
                Text("Recognised as a \(kind.rawValue).")
                    .font(.system(size: 13))
                    .foregroundColor(palette.accent)
            } else {
                Text("That doesn't look like a DOI, arXiv ID, ISBN or PMID yet.")
                    .font(.system(size: 13))
                    .foregroundColor(Color(hex: 0xf87171))
            }
        }

        HStack(spacing: 10) {
            Spacer()
            BarButton(palette: palette, title: "Cancel", action: onClose)
            AccentButton(palette: palette, title: "Add",
                         enabled: identifierValid) {
                // Honest limit: resolving an identifier to metadata is the
                // Rust ingest crate's job and is not wired on iOS yet, so
                // Add hands over to the manual form with the identifier
                // filled in instead of inventing metadata.
                let value = IdentifierValidator.normalised(identifier)
                if kind == .doi { doi = value }
                notice = "\(kind?.rawValue ?? "Identifier") recognised. Metadata fetching isn't wired on iOS yet, so confirm the details to add it locally."
                manual = true
            }
        }

        Divider().background(palette.border)

        Button {
            notice = nil
            manual = true
        } label: {
            Text("Add manually instead")
                .font(.system(size: 14, weight: .medium))
                .foregroundColor(palette.accent)
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder
    private var manualForm: some View {
        Text("Add manually")
            .font(.system(size: 19, weight: .bold))
            .foregroundColor(palette.text)
        if let notice = notice {
            Text(notice)
                .font(.system(size: 13))
                .foregroundColor(palette.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }

        ScrollView {
            VStack(alignment: .leading, spacing: 10) {
                SectionLabel(palette: palette, title: "TITLE")
                StyledTextField(palette: palette, placeholder: "Paper title",
                                text: $title)
                SectionLabel(palette: palette, title: "AUTHORS (SEMICOLON SEPARATED)")
                StyledTextField(palette: palette,
                                placeholder: "Example, Ada; Sample, Alan",
                                text: $authors)
                HStack(spacing: 10) {
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel(palette: palette, title: "YEAR")
                        StyledTextField(palette: palette, placeholder: "2026",
                                        text: $year, autoCapitalize: false)
                    }
                    .frame(width: 100)
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel(palette: palette, title: "VENUE")
                        StyledTextField(palette: palette,
                                        placeholder: "Journal / publisher",
                                        text: $venue)
                    }
                }
                SectionLabel(palette: palette, title: "DOI (OPTIONAL)")
                StyledTextField(palette: palette, placeholder: "10.0000/example",
                                text: $doi, mono: true, autoCapitalize: false)
                SectionLabel(palette: palette, title: "TYPE")
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(["journal-article", "conference-paper", "book", "misc"],
                                id: \.self) { option in
                            Button {
                                type = option
                            } label: {
                                Text(option)
                                    .font(.system(size: 13, weight: .semibold))
                                    .foregroundColor(palette.text)
                                    .fixedSize()
                                    .padding(.horizontal, 11)
                                    .padding(.vertical, 7)
                                    .background(type == option ? palette.cardActiveBg
                                                                : palette.buttonBg)
                                    .cornerRadius(8)
                            }
                            .buttonStyle(.plain)
                        }
                    }
                }
                if let formError = formError {
                    Text(formError)
                        .font(.system(size: 13))
                        .foregroundColor(Color(hex: 0xf87171))
                }
            }
        }
        .frame(maxHeight: 380)

        HStack(spacing: 10) {
            Spacer()
            BarButton(palette: palette, title: "Cancel", action: onClose)
            AccentButton(palette: palette, title: "Add paper") {
                saveManual()
            }
        }
    }

    private func saveManual() {
        let cleanTitle = title.trimmingCharacters(in: .whitespaces)
        guard !cleanTitle.isEmpty else {
            formError = "A title is required."
            return
        }
        let cleanYear = year.trimmingCharacters(in: .whitespaces)
        var yearValue = Calendar.current.component(.year, from: Date())
        if !cleanYear.isEmpty {
            guard let parsed = Int(cleanYear), parsed > 0 else {
                formError = "Year must be a number, like 2026."
                return
            }
            yearValue = parsed
        }
        let paper = store.addPaper(
            title: cleanTitle,
            authors: authors.split(separator: ";")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty },
            year: yearValue,
            venue: venue.trimmingCharacters(in: .whitespaces),
            type: type,
            doi: doi.trimmingCharacters(in: .whitespaces)
        )
        onAdded(paper.id)
    }
}

// MARK: - Command palette (screen 5)

enum PaletteCommand {
    case addByIdentifier
    case importLibrary
    case syncNow
    case settings
    case theme(ThemeId)
}

struct PaletteView: View {
    @ObservedObject var store: LibraryStore
    /// Prefilled query (screenshot routing only; normally empty).
    let prefill: String
    let onClose: () -> Void
    let onOpenPaper: (String) -> Void
    let onCommand: (PaletteCommand) -> Void

    @State private var query = ""

    private var palette: Palette { store.palette }

    /// Passages matching the query, taken from abstracts (the iOS stand-in
    /// for the desktop's in-PDF search until the Rust core is linked).
    private struct Passage: Identifiable {
        let paper: Paper
        let snippet: String
        var id: String { paper.id }
    }

    private var passages: [Passage] {
        let needle = query.trimmingCharacters(in: .whitespaces).lowercased()
        guard !needle.isEmpty else { return [] }
        var results: [Passage] = []
        for paper in store.papers where !paper.isTrashed {
            let abstract = paper.abstractText
            if let range = abstract.lowercased().range(of: needle) {
                results.append(Passage(paper: paper,
                                       snippet: snippet(in: abstract, around: range)))
            } else if paper.title.lowercased().contains(needle) {
                results.append(Passage(paper: paper,
                                       snippet: abstract.isEmpty ? paper.metaLine : abstract))
            }
        }
        return results
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            StyledTextField(palette: palette,
                            placeholder: "Search in PDFs, or type a command…",
                            text: $query, autoCapitalize: false)

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    VStack(alignment: .leading, spacing: 8) {
                        SectionLabel(palette: palette, title: "IN PDFs")
                        if query.trimmingCharacters(in: .whitespaces).isEmpty {
                            Text("Type to search inside paper abstracts.")
                                .font(.system(size: 14))
                                .foregroundColor(palette.textMuted)
                        } else if passages.isEmpty {
                            Text("No passages match “\(query)”.")
                                .font(.system(size: 14))
                                .foregroundColor(palette.textMuted)
                        } else {
                            ForEach(passages) { entry in
                                Button {
                                    onOpenPaper(entry.paper.id)
                                } label: {
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text(entry.paper.title)
                                            .font(.system(size: 14, weight: .bold))
                                            .foregroundColor(palette.text)
                                            .multilineTextAlignment(.leading)
                                        Text(entry.snippet)
                                            .font(.system(size: 13))
                                            .foregroundColor(palette.textMuted)
                                            .multilineTextAlignment(.leading)
                                            .lineLimit(2)
                                    }
                                    .frame(maxWidth: .infinity, alignment: .leading)
                                    .padding(12)
                                    .background(palette.cardBg)
                                    .cornerRadius(10)
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 10)
                                            .stroke(palette.border, lineWidth: 1)
                                    )
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }

                    VStack(alignment: .leading, spacing: 2) {
                        SectionLabel(palette: palette, title: "COMMANDS")
                            .padding(.bottom, 6)
                        commandRow("Add by identifier…", highlighted: true) {
                            onCommand(.addByIdentifier)
                        }
                        commandRow("Import…") { onCommand(.importLibrary) }
                        commandRow("Sync now") { onCommand(.syncNow) }
                        commandRow("Settings") { onCommand(.settings) }
                        ForEach(ThemeId.allCases, id: \.self) { theme in
                            commandRow("Theme: \(theme.label)") {
                                onCommand(.theme(theme))
                            }
                        }
                    }
                }
            }
            .frame(maxHeight: 480)
        }
        .padding(16)
        .frame(maxWidth: 540)
        .background(palette.panelBg)
        .cornerRadius(14)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .stroke(palette.border, lineWidth: 1)
        )
        .padding(.horizontal, 14)
        .onAppear {
            if query.isEmpty { query = prefill }
        }
    }

    private func commandRow(_ title: String, highlighted: Bool = false,
                            action: @escaping () -> Void) -> some View {
        Button(action: action) {
            Text(title)
                .font(.system(size: 15, weight: highlighted ? .semibold : .regular))
                .foregroundColor(highlighted ? palette.text : palette.textMuted)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
                .background(highlighted ? palette.cardActiveBg : Color.clear)
                .cornerRadius(8)
        }
        .buttonStyle(.plain)
    }

    private func snippet(in text: String, around range: Range<String.Index>) -> String {
        let start = text.index(range.lowerBound, offsetBy: -42,
                               limitedBy: text.startIndex) ?? text.startIndex
        let end = text.index(range.upperBound, offsetBy: 42,
                             limitedBy: text.endIndex) ?? text.endIndex
        var snippet = String(text[start..<end])
            .trimmingCharacters(in: .whitespaces)
        if start > text.startIndex { snippet = "…" + snippet }
        if end < text.endIndex { snippet += "…" }
        return snippet
    }
}

// MARK: - Settings (screen 6)

struct SettingsView: View {
    @ObservedObject var store: LibraryStore
    let onBack: () -> Void
    let onCheckUpdates: () -> Void

    private var palette: Palette { store.palette }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 10) {
                    Button(action: onBack) {
                        Text("‹")
                            .font(.system(size: 22, weight: .semibold))
                            .foregroundColor(palette.textMuted)
                            .padding(.horizontal, 4)
                    }
                    .buttonStyle(.plain)
                    .accessibilityLabel("Back to library")
                    Text("Settings")
                        .font(.system(size: 20, weight: .bold))
                        .foregroundColor(palette.text)
                    Spacer()
                }

                SectionLabel(palette: palette, title: "APPEARANCE")
                ForEach(ThemeId.allCases, id: \.self) { theme in
                    themeCard(theme)
                }
                Text("The theme is remembered on this device — it is a preference of this device, not library data.")
                    .font(.system(size: 13))
                    .foregroundColor(palette.textMuted)
                    .fixedSize(horizontal: false, vertical: true)

                SectionLabel(palette: palette, title: "ABOUT")
                    .padding(.top, 6)
                VStack(alignment: .leading, spacing: 4) {
                    Text("Scholara v0.1.0-alpha.8")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(palette.text)
                    Text("Local-first · no account needed")
                        .font(.system(size: 13))
                        .foregroundColor(palette.textMuted)
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(14)
                .background(palette.cardBg)
                .cornerRadius(10)
                .overlay(
                    RoundedRectangle(cornerRadius: 10)
                        .stroke(palette.border, lineWidth: 1)
                )

                SectionLabel(palette: palette, title: "UPDATES")
                    .padding(.top, 6)
                BarButton(palette: palette, title: "Check for updates",
                          action: onCheckUpdates)
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 14)
        }
    }

    private func themeCard(_ theme: ThemeId) -> some View {
        let cardPalette = theme.palette
        let selected = store.themeId == theme
        return Button {
            store.themeId = theme
        } label: {
            HStack(spacing: 14) {
                // Mini preview in that theme's own colours.
                VStack(alignment: .leading, spacing: 6) {
                    RoundedRectangle(cornerRadius: 3)
                        .fill(cardPalette.accent)
                        .frame(width: 52, height: 8)
                    RoundedRectangle(cornerRadius: 3)
                        .fill(cardPalette.textMuted)
                        .frame(width: 36, height: 8)
                }
                .padding(10)
                .background(cardPalette.appBg)
                .cornerRadius(8)
                .overlay(
                    RoundedRectangle(cornerRadius: 8)
                        .stroke(cardPalette.border, lineWidth: 1)
                )

                VStack(alignment: .leading, spacing: 3) {
                    Text(theme.label)
                        .font(.system(size: 16, weight: .bold))
                        .foregroundColor(palette.text)
                    Text(theme.themeDescription)
                        .font(.system(size: 13))
                        .foregroundColor(palette.textMuted)
                        .multilineTextAlignment(.leading)
                }
                Spacer()
                if selected {
                    Text("✓")
                        .font(.system(size: 17, weight: .bold))
                        .foregroundColor(palette.accent)
                }
            }
            .padding(12)
            .background(palette.cardBg)
            .cornerRadius(12)
            .overlay(
                RoundedRectangle(cornerRadius: 12)
                    .stroke(selected ? palette.accent : palette.border,
                            lineWidth: selected ? 1.5 : 1)
            )
        }
        .buttonStyle(.plain)
    }
}
