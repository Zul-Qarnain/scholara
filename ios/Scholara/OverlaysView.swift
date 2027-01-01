import SwiftUI
import UIKit
import UniformTypeIdentifiers

// Add by identifier, BibTeX/RIS import, the command palette, Settings
// (appearance + custom themes, backup, library), and the custom-theme
// editor. Add/palette/import are centred cards over a dimmed library,
// identical to Android.

// MARK: - Add by identifier (screen 4)

struct AddView: View {
    @ObservedObject var store: LibraryStore
    /// Prefilled identifier (screenshot routing only; normally empty).
    let prefill: String
    var startManually: Bool = false
    let onClose: () -> Void
    let onAdded: (String) -> Void

    @State private var identifier = ""
    @State private var manual = false
    @State private var notice: String? = nil
    @State private var fetching = false
    @State private var fetchError: String? = nil
    /// Save-identifier-only is offered after a failed fetch, never
    /// after a duplicate block.
    @State private var offerSaveOnly = false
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
            if startManually { manual = true }
        }
    }

    @ViewBuilder
    private var identifierForm: some View {
        Text("Add by identifier")
            .font(.system(size: 19, weight: .bold))
            .foregroundColor(palette.text)
        Text("Paste a DOI, arXiv ID, ISBN or PMID (a doi.org link works too). Scholara fetches the title, authors and year from Crossref, arXiv, Open Library or PubMed and saves the paper to this device.")
            .font(.system(size: 14))
            .foregroundColor(palette.textMuted)
            .fixedSize(horizontal: false, vertical: true)

        StyledTextField(palette: palette, placeholder: "10.0000/example.alpha",
                        text: $identifier, mono: true, autoCapitalize: false)

        if fetching {
            HStack(spacing: 10) {
                ProgressView()
                Text("Fetching metadata…")
                    .font(.system(size: 13))
                    .foregroundColor(palette.textMuted)
            }
        } else if let fetchError = fetchError {
            Text(fetchError)
                .font(.system(size: 13))
                .foregroundColor(Color(hex: 0xf87171))
                .fixedSize(horizontal: false, vertical: true)
            if offerSaveOnly {
            BarButton(palette: palette,
                      title: "Save identifier only (no metadata)") {
                guard let kind = kind else { return }
                let paper = store.addByIdentifier(
                    kind: kind,
                    value: IdentifierValidator.normalised(identifier))
                onAdded(paper.id)
            }
            }
        } else if !identifier.trimmingCharacters(in: .whitespaces).isEmpty {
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
            AccentButton(palette: palette,
                         title: fetching ? "Fetching…" : "Add",
                         enabled: identifierValid && !fetching) {
                fetchAndAdd()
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
                        ForEach(["journal-article", "conference-paper", "book", "preprint", "thesis", "report", "web-page"],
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

    private func fetchAndAdd() {
        guard let kind = kind else { return }
        let value = IdentifierValidator.normalised(identifier)
        if let duplicate = store.findDuplicate(kind: kind, value: value) {
            offerSaveOnly = false
            fetchError = "Already in your library: \u{201C}\(duplicate.title)\u{201D}. No second copy was added."
            return
        }
        fetching = true
        fetchError = nil
        MetadataFetcher.fetch(kind: kind, value: value) { result in
            fetching = false
            switch result {
            case .success(let fetched):
                let paper = store.addFetched(fetched)
                onAdded(paper.id)
            case .failure(let error):
                offerSaveOnly = true
                fetchError = error.localizedDescription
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
        var yearValue = 0
        if !cleanYear.isEmpty {
            guard let parsed = Int(cleanYear), parsed > 0 else {
                formError = "Year must be a number, like 2026."
                return
            }
            yearValue = parsed
        }
        let cleanDoi = IdentifierValidator.normalised(doi)
        if !cleanDoi.isEmpty,
           store.findDuplicate(kind: .doi, value: cleanDoi) != nil {
            formError = "A paper with this DOI is already in your library. No second copy was added."
            return
        }
        let paper = store.addPaper(
            title: cleanTitle,
            authors: authors.split(separator: ";")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty },
            year: yearValue,
            venue: venue.trimmingCharacters(in: .whitespaces),
            type: type,
            doi: cleanDoi,
            url: cleanDoi.isEmpty ? "" : "https://doi.org/\(cleanDoi)"
        )
        onAdded(paper.id)
    }
}

// MARK: - Command palette (screen 5)

enum PaletteCommand {
    case addByIdentifier
    case addManually
    case importLibrary
    case backup
    case syncNow
    case settings
    case newCustomTheme
    case theme(String)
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
                            placeholder: "Search papers or type a command…",
                            text: $query, autoCapitalize: false)

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    VStack(alignment: .leading, spacing: 8) {
                        SectionLabel(palette: palette, title: "PAPERS")
                        if query.trimmingCharacters(in: .whitespaces).isEmpty {
                            Text("Type to search titles and abstracts.")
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
                        commandRow("Add manually…") { onCommand(.addManually) }
                        commandRow("Import BibTeX / RIS…") { onCommand(.importLibrary) }
                        commandRow("Backup…") { onCommand(.backup) }
                        commandRow("Sync now") { onCommand(.syncNow) }
                        commandRow("Settings") { onCommand(.settings) }
                        commandRow("New custom theme…") { onCommand(.newCustomTheme) }
                        ForEach(ThemeId.allCases, id: \.self) { theme in
                            commandRow("Theme: \(theme.label)") {
                                onCommand(.theme(theme.rawValue))
                            }
                        }
                        ForEach(store.customThemes) { theme in
                            commandRow("Theme: \(theme.name)") {
                                onCommand(.theme("custom:" + theme.name))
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
                .frame(minHeight: 48)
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

// MARK: - Import BibTeX / RIS

struct ImportView: View {
    @ObservedObject var store: LibraryStore
    let onClose: () -> Void
    let onImported: (Int) -> Void

    @State private var paste = ""
    @State private var showFileImporter = false
    @State private var message: String? = nil

    private var palette: Palette { store.palette }

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Import library")
                .font(.system(size: 19, weight: .bold))
                .foregroundColor(palette.text)
            Text("Import BibTeX or RIS — pick a .bib/.ris file, or paste the text below. Papers are added to this device's library.")
                .font(.system(size: 14))
                .foregroundColor(palette.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 8).fill(palette.codeBg)
                TextEditor(text: $paste)
                    .font(.system(size: 13, design: .monospaced))
                    .foregroundColor(palette.text)
                    .scrollContentBackground(.hidden)
                    .padding(6)
            }
            .frame(height: 150)
            .overlay(
                RoundedRectangle(cornerRadius: 8)
                    .stroke(palette.border, lineWidth: 1)
            )

            if let message = message {
                Text(message)
                    .font(.system(size: 13))
                    .foregroundColor(palette.accent)
            }

            HStack(spacing: 10) {
                Spacer(minLength: 0)
                BarButton(palette: palette, title: "Cancel", action: onClose)
                BarButton(palette: palette, title: "Choose file") {
                    showFileImporter = true
                }
                AccentButton(palette: palette, title: "Import pasted") {
                    let added = store.importText(paste)
                    if added == 0 {
                        message = "No BibTeX/RIS entries with a title found — nothing was imported."
                    } else {
                        onImported(added)
                    }
                }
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
        .fileImporter(isPresented: $showFileImporter,
                      allowedContentTypes: [.plainText, .data]) { result in
            switch result {
            case .success(let url):
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                if let data = try? Data(contentsOf: url),
                   let text = String(data: data, encoding: .utf8) {
                    let added = store.importText(text)
                    if added == 0 {
                        message = "No BibTeX/RIS entries with a title found — nothing was imported."
                    } else {
                        onImported(added)
                    }
                } else {
                    message = "Could not read that file as text."
                }
            case .failure:
                message = "No file was chosen."
            }
        }
    }
}

// MARK: - Backup documents (file exporter/importer)

/// A backup zip for the system file picker / share sheet.
struct BackupDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.zip, .data] }
    var data: Data

    init(data: Data) {
        self.data = data
    }

    init(configuration: ReadConfiguration) throws {
        data = configuration.file.regularFileContents ?? Data()
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: data)
    }
}

/// A custom-theme JSON file for the system file picker / share sheet.
struct ThemeDocument: FileDocument {
    static var readableContentTypes: [UTType] { [.json, .plainText] }
    var text: String

    init(text: String) {
        self.text = text
    }

    init(configuration: ReadConfiguration) throws {
        let data = configuration.file.regularFileContents ?? Data()
        text = String(data: data, encoding: .utf8) ?? ""
    }

    func fileWrapper(configuration: WriteConfiguration) throws -> FileWrapper {
        FileWrapper(regularFileWithContents: Data(text.utf8))
    }
}

// MARK: - Settings

/// Settings, mobile v3: Appearance (builtins + custom themes),
/// Backup, Library (labelled demo, empty trash), About, Updates.
/// Same sections and labels as Android.
struct SettingsView: View {
    @ObservedObject var store: LibraryStore
    let onBack: () -> Void
    /// CI screenshot routing: open the theme editor / backup at once.
    var startWithThemeEditor: Bool = false
    var focusBackup: Bool = false
    var focusUpdates: Bool = false

    @State private var editingTheme: CustomTheme? = nil
    @State private var showThemeEditor = false
    @State private var showBackupExporter = false
    @State private var showBackupImporter = false
    @State private var pendingRestore: Data? = nil
    @State private var restoreSummary = ""
    @State private var confirmRestore = false
    @State private var confirmEmptyTrash = false
    @State private var message: String? = nil
    @State private var autoCheckUpdates = UpdateChecker.autoCheckEnabled
    @State private var checkingUpdates = false
    @State private var availableUpdate: ReleaseInfo? = nil

    private var palette: Palette { store.palette }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    HStack(spacing: 6) {
                        IconButton(palette: palette, glyph: "‹",
                                   label: "Back to library", action: onBack)
                        Text("Settings")
                            .font(.system(size: 20, weight: .bold))
                            .foregroundColor(palette.text)
                        Spacer(minLength: 0)
                    }

                    SectionLabel(palette: palette, title: "APPEARANCE")
                    ForEach(ThemeId.allCases, id: \.self) { theme in
                        themeCard(id: theme.rawValue, label: theme.label,
                                  subtitle: theme.themeDescription,
                                  cardPalette: theme.palette, custom: nil)
                    }
                    ForEach(store.customThemes) { theme in
                        themeCard(id: "custom:" + theme.name, label: theme.name,
                                  subtitle: "Custom theme",
                                  cardPalette: theme.palette, custom: theme)
                    }
                    Button {
                        editingTheme = nil
                        showThemeEditor = true
                    } label: {
                        Text("＋  New custom theme")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                    Text("The theme is remembered on this device — it is a preference of this device, not library data. Custom themes can be exported and imported as JSON from the editor.")
                        .font(.system(size: 13))
                        .foregroundColor(palette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)

                    SectionLabel(palette: palette, title: "BACKUP")
                        .padding(.top, 10)
                        .id("backup")
                    Text("One backup file holds your library, settings and custom themes. Keep it somewhere safe; restoring replaces what is on this device (a safety copy is saved first).")
                        .font(.system(size: 13))
                        .foregroundColor(palette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 10) {
                        Button {
                            showBackupExporter = true
                        } label: {
                            Text("Export backup")
                                .font(.system(size: 15, weight: .semibold))
                                .foregroundColor(palette.onAccent)
                                .frame(maxWidth: .infinity, minHeight: 48)
                                .background(palette.accent)
                                .cornerRadius(8)
                        }
                        .buttonStyle(.plain)
                        Button {
                            showBackupImporter = true
                        } label: {
                            Text("Restore backup")
                                .font(.system(size: 15, weight: .semibold))
                                .foregroundColor(palette.text)
                                .frame(maxWidth: .infinity, minHeight: 48)
                                .background(palette.buttonBg)
                                .cornerRadius(8)
                        }
                        .buttonStyle(.plain)
                    }

                    SectionLabel(palette: palette, title: "LIBRARY")
                        .padding(.top, 10)
                    Button {
                        let added = store.loadExampleLibrary()
                        message = added == 0
                            ? "Example library is already loaded."
                            : "Loaded \(added) example papers (demo data)."
                    } label: {
                        Text("Load example library (demo)")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                    Text("Demo only: adds clearly-labelled example papers so you can look around. Your real library starts empty.")
                        .font(.system(size: 13))
                        .foregroundColor(palette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    Button {
                        confirmEmptyTrash = true
                    } label: {
                        Text("Empty Trash")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)

                    if let message = message {
                        Text(message)
                            .font(.system(size: 13))
                            .foregroundColor(palette.accent)
                    }

                    SectionLabel(palette: palette, title: "ABOUT")
                        .padding(.top, 10)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Scholara v\(ScholaraVersion.current)")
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
                        .padding(.top, 10)
                        .id("updates")
                    // Download icon badge + label/description + a
                    // real switch, identical to desktop and Android.
                    HStack(spacing: 12) {
                        DownloadBadge(palette: palette, size: 40)
                        VStack(alignment: .leading, spacing: 2) {
                            Text("Automatic updates")
                                .font(.system(size: 15, weight: .semibold))
                                .foregroundColor(palette.text)
                            Text("Check GitHub Releases once a day. Nothing installs without your click.")
                                .font(.system(size: 13))
                                .foregroundColor(palette.textMuted)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer()
                        Toggle("", isOn: $autoCheckUpdates)
                            .labelsHidden()
                            .tint(palette.accent)
                            .onChange(of: autoCheckUpdates) { enabled in
                                UpdateChecker.autoCheckEnabled = enabled
                            }
                    }
                    .padding(12)
                    .frame(minHeight: 64)
                    .background(palette.cardBg)
                    .cornerRadius(10)
                    .overlay(
                        RoundedRectangle(cornerRadius: 10)
                            .stroke(palette.border, lineWidth: 1)
                    )
                    Text("Scholara v\(ScholaraVersion.current) · Last checked: \(UpdateChecker.lastCheck.map { $0.formatted(.iso8601.year().month().day()) } ?? "never")")
                        .font(.system(size: 13))
                        .foregroundColor(palette.textMuted)
                    BarButton(palette: palette,
                              title: checkingUpdates
                                ? "Checking…" : "Check for updates") {
                        checkingUpdates = true
                        UpdateChecker.check { result in
                            checkingUpdates = false
                            switch result {
                            case .success(let release):
                                if let release = release {
                                    availableUpdate = release
                                } else {
                                    message = "Scholara v\(ScholaraVersion.current) is up to date."
                                }
                            case .failure(let error):
                                message = error.localizedDescription
                            }
                        }
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 14)
            }
            .onAppear {
                if focusBackup {
                    proxy.scrollTo("backup", anchor: .top)
                }
                if focusUpdates {
                    proxy.scrollTo("updates", anchor: .top)
                }
                if startWithThemeEditor {
                    showThemeEditor = true
                }
            }
        }
        .sheet(isPresented: $showThemeEditor) {
            ThemeEditorView(store: store, existing: editingTheme) {
                showThemeEditor = false
            }
        }
        .fileExporter(isPresented: $showBackupExporter,
                      document: BackupDocument(data: store.backupData()),
                      contentType: .zip,
                      defaultFilename: "scholara-backup.zip") { result in
            switch result {
            case .success:
                message = "Backup exported."
            case .failure:
                message = "Backup export was cancelled."
            }
        }
        .fileImporter(isPresented: $showBackupImporter,
                      allowedContentTypes: [.zip, .data]) { result in
            switch result {
            case .success(let url):
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                if let data = try? Data(contentsOf: url),
                   let summary = store.backupSummary(data) {
                    pendingRestore = data
                    restoreSummary = summary
                    confirmRestore = true
                } else {
                    message = "That file is not a Scholara backup (manifest missing or unsupported)."
                }
            case .failure:
                message = "No file was chosen."
            }
        }
        .alert("Restore this backup?", isPresented: $confirmRestore) {
            Button("Cancel", role: .cancel) { pendingRestore = nil }
            Button("Restore", role: .destructive) {
                if let data = pendingRestore,
                   let safety = store.applyRestore(data) {
                    message = "Backup restored. Safety copy: \(safety)"
                } else {
                    message = "Restore failed — the backup could not be read."
                }
                pendingRestore = nil
            }
        } message: {
            Text(restoreSummary)
        }
        .alert("Empty Trash?", isPresented: $confirmEmptyTrash) {
            Button("Cancel", role: .cancel) {}
            Button("Empty Trash", role: .destructive) {
                let removed = store.emptyTrash()
                message = removed == 0
                    ? "Trash is already empty."
                    : "Permanently deleted \(removed) \(removed == 1 ? "paper" : "papers")."
            }
        } message: {
            Text("Every paper in Trash will be permanently deleted from this device. This cannot be undone.")
        }
        .alert("Update available", isPresented: Binding(
            get: { availableUpdate != nil },
            set: { if !$0 { availableUpdate = nil } })) {
            Button("Later", role: .cancel) { availableUpdate = nil }
            Button("View release") {
                if let release = availableUpdate,
                   let url = URL(string: release.htmlUrl.isEmpty
                        ? ScholaraVersion.releasesPage : release.htmlUrl) {
                    UIApplication.shared.open(url)
                }
                availableUpdate = nil
            }
        } message: {
            if let release = availableUpdate {
                Text("\(release.name.isEmpty ? "Scholara v" + release.version : release.name) is available (you have v\(ScholaraVersion.current)). Do you want to update?")
            }
        }
    }

    private func themeCard(id: String, label: String, subtitle: String,
                           cardPalette: Palette, custom: CustomTheme?) -> some View {
        let selected = store.selectedTheme == id
        return HStack(spacing: 12) {
            Button {
                store.selectedTheme = id
            } label: {
                HStack(spacing: 14) {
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
                        Text(label)
                            .font(.system(size: 16, weight: .bold))
                            .foregroundColor(palette.text)
                            .lineLimit(1)
                        Text(subtitle)
                            .font(.system(size: 13))
                            .foregroundColor(palette.textMuted)
                            .multilineTextAlignment(.leading)
                    }
                    Spacer(minLength: 0)
                    if selected {
                        Text("✓")
                            .font(.system(size: 17, weight: .bold))
                            .foregroundColor(palette.accent)
                    }
                }
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)

            if let custom = custom {
                IconButton(palette: palette, glyph: "✎",
                           label: "Edit theme \(custom.name)") {
                    editingTheme = custom
                    showThemeEditor = true
                }
            }
        }
        .padding(12)
        .frame(minHeight: 64)
        .background(palette.cardBg)
        .cornerRadius(12)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .stroke(selected ? palette.accent : palette.border,
                        lineWidth: selected ? 1.5 : 1)
        )
    }
}

// MARK: - Custom theme editor

/// Name, dark/light, and a hex field + swatch for every colour role,
/// with live preview, hex validation and a contrast warning. Themes
/// save/apply/edit/delete here and import/export as the exact JSON
/// shape both platforms share.
struct ThemeEditorView: View {
    @ObservedObject var store: LibraryStore
    let existing: CustomTheme?
    let onClose: () -> Void

    @State private var name = ""
    @State private var isDark = true
    @State private var colors: [String: String] = [:]
    @State private var message: String? = nil
    @State private var confirmDelete = false
    @State private var showExporter = false
    @State private var showImporter = false

    private var palette: Palette { store.palette }

    private var draft: CustomTheme {
        CustomTheme(name: name.trimmingCharacters(in: .whitespaces),
                    isDark: isDark, colors: colors)
    }

    private var previewPalette: Palette {
        var filled = colors
        for role in ThemeRoles.all where HexColor.normalise(filled[role] ?? "") == nil {
            filled[role] = "#000000"
        }
        return Palette(colors: filled, isDark: isDark)
    }

    private var contrastWarning: String? {
        guard let text = colors["text"], let appBg = colors["app_bg"],
              let onAccent = colors["on_accent"], let accent = colors["accent"],
              HexColor.normalise(text) != nil,
              HexColor.normalise(appBg) != nil else {
            return "Every colour must be a hex value like #0A1018."
        }
        let textRatio = HexColor.contrastRatio(text, appBg)
        let accentRatio = HexColor.contrastRatio(onAccent, accent)
        if textRatio < 4.5 || accentRatio < 3.0 {
            return String(
                format: "Contrast warning: text on background is %.1f:1 "
                    + "(aim for 4.5:1 or more), button text on accent is "
                    + "%.1f:1. You can still save it.",
                textRatio, accentRatio)
        }
        return nil
    }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 6) {
                    IconButton(palette: palette, glyph: "‹", label: "Back",
                               action: onClose)
                    Text(existing == nil ? "New custom theme" : "Edit custom theme")
                        .font(.system(size: 19, weight: .bold))
                        .foregroundColor(palette.text)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                }

                SectionLabel(palette: palette, title: "NAME")
                StyledTextField(palette: palette, placeholder: "My theme",
                                text: $name)

                Button {
                    isDark.toggle()
                } label: {
                    Text("Dark theme: \(isDark ? "On" : "Off")")
                        .font(.system(size: 15, weight: .semibold))
                        .foregroundColor(palette.text)
                        .frame(maxWidth: .infinity, minHeight: 48)
                        .background(palette.buttonBg)
                        .cornerRadius(8)
                }
                .buttonStyle(.plain)

                SectionLabel(palette: palette, title: "PREVIEW")
                preview

                if let warning = contrastWarning {
                    Text(warning)
                        .font(.system(size: 13))
                        .foregroundColor(palette.accent)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let message = message {
                    Text(message)
                        .font(.system(size: 13))
                        .foregroundColor(palette.accent)
                }

                SectionLabel(palette: palette, title: "COLOURS")
                ForEach(ThemeRoles.all, id: \.self) { role in
                    roleRow(role)
                }

                HStack(spacing: 10) {
                    Button {
                        save(apply: false)
                    } label: {
                        Text("Save")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                    Button {
                        save(apply: true)
                    } label: {
                        Text("Save & apply")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundColor(palette.onAccent)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.accent)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                }

                HStack(spacing: 10) {
                    Button {
                        if draft.isValid {
                            showExporter = true
                        } else {
                            message = "Name the theme and fix any invalid hex colours first."
                        }
                    } label: {
                        Text("Export JSON")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                    Button {
                        showImporter = true
                    } label: {
                        Text("Import JSON")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                }

                if existing != nil {
                    Button {
                        confirmDelete = true
                    } label: {
                        Text("Delete theme")
                            .font(.system(size: 15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(16)
        }
        .background(palette.appBg)
        .onAppear {
            if colors.isEmpty {
                let start = existing ?? store.themeId.themeData
                name = existing?.name ?? ""
                isDark = start.isDark
                colors = start.colors
            }
        }
        .alert("Delete this theme?", isPresented: $confirmDelete) {
            Button("Cancel", role: .cancel) {}
            Button("Delete", role: .destructive) {
                if let existing = existing {
                    store.deleteCustomTheme(named: existing.name)
                }
                onClose()
            }
        } message: {
            Text("It will be removed from this device. Export it first if you want to keep it.")
        }
        .fileExporter(isPresented: $showExporter,
                      document: ThemeDocument(text: draft.exportJSON()),
                      contentType: .json,
                      defaultFilename: "\(draft.name).json") { result in
            switch result {
            case .success:
                message = "Theme exported as JSON."
            case .failure:
                message = "Theme export was cancelled."
            }
        }
        .fileImporter(isPresented: $showImporter,
                      allowedContentTypes: [.json, .plainText, .data]) { result in
            switch result {
            case .success(let url):
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                if let data = try? Data(contentsOf: url),
                   let imported = CustomTheme.fromJSON(data) {
                    name = imported.name
                    isDark = imported.isDark
                    colors = imported.colors
                    message = "Theme imported — review it, then Save."
                } else {
                    message = "That file is not a Scholara theme JSON (name, is_dark and all 18 colours are required)."
                }
            case .failure:
                message = "No file was chosen."
            }
        }
    }

    private var preview: some View {
        let previewPalette = previewPalette
        return VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                LogoBadge(palette: previewPalette, size: 36)
                Text("Scholara")
                    .font(.system(size: 17, weight: .bold))
                    .foregroundColor(previewPalette.text)
                    .lineLimit(1)
            }
            VStack(alignment: .leading, spacing: 5) {
                Text("Example paper title")
                    .font(.system(size: 15, weight: .bold))
                    .foregroundColor(previewPalette.text)
                    .lineLimit(2)
                Text("Author, A. · 2026 · journal-article")
                    .font(.system(size: 13))
                    .foregroundColor(previewPalette.textMuted)
                    .lineLimit(1)
                HStack(spacing: 10) {
                    TagPill(palette: previewPalette, title: "#methods")
                    Text("Add")
                        .font(.system(size: 14, weight: .semibold))
                        .foregroundColor(previewPalette.onAccent)
                        .padding(.horizontal, 18)
                        .frame(minHeight: 48)
                        .background(previewPalette.accent)
                        .cornerRadius(8)
                }
            }
            .padding(14)
            .background(previewPalette.cardBg)
            .cornerRadius(10)
            .overlay(
                RoundedRectangle(cornerRadius: 10)
                    .stroke(previewPalette.border, lineWidth: 1)
            )
        }
        .padding(14)
        .background(previewPalette.appBg)
        .cornerRadius(12)
        .overlay(
            RoundedRectangle(cornerRadius: 12)
                .stroke(previewPalette.border, lineWidth: 1)
        )
    }

    private func roleRow(_ role: String) -> some View {
        HStack(spacing: 12) {
            Menu {
                ForEach(Self.swatches, id: \.self) { hex in
                    Button(hex) { colors[role] = hex }
                }
            } label: {
                RoundedRectangle(cornerRadius: 9)
                    .fill(Color(hexString: colors[role] ?? "#000000"))
                    .frame(width: 48, height: 48)
                    .overlay(
                        RoundedRectangle(cornerRadius: 9)
                            .stroke(palette.border, lineWidth: 1)
                    )
            }
            .accessibilityLabel("\(ThemeRoles.labels[role] ?? role) swatch")

            VStack(alignment: .leading, spacing: 1) {
                Text(ThemeRoles.labels[role] ?? role)
                    .font(.system(size: 15))
                    .foregroundColor(palette.text)
                    .lineLimit(1)
                Text(role)
                    .font(.system(size: 12))
                    .foregroundColor(palette.textFaint)
                    .lineLimit(1)
            }
            Spacer(minLength: 0)
            StyledTextField(
                palette: palette,
                placeholder: "#RRGGBB",
                text: Binding(
                    get: { colors[role] ?? "" },
                    set: { colors[role] = $0 }
                ),
                mono: true,
                autoCapitalize: false
            )
            .frame(width: 124)
        }
    }

    private func save(apply: Bool) {
        guard draft.isValid else {
            message = draft.name.isEmpty
                ? "Give the theme a name first."
                : "Every colour must be a hex value like #0A1018."
            return
        }
        if let existing = existing, existing.name != draft.name {
            store.deleteCustomTheme(named: existing.name)
        }
        store.saveCustomTheme(draft, apply: apply)
        onClose()
    }

    private static let swatches: [String] = [
        "#0A1018", "#14110E", "#1B1713", "#0E1622", "#1E2C42", "#24344A",
        "#F7EEE2", "#F2E4D4", "#FBF5EC", "#E8D3B4", "#FFFFFF", "#000000",
        "#E6EDF7", "#8397B0", "#5D708A", "#2B2118", "#6B5A49", "#947F68",
        "#38BDF8", "#7DD3FC", "#D9A441", "#E8C789", "#9A6333", "#7A4F28",
        "#34D399", "#F87171", "#A78BFA", "#F472B6", "#FBBF24", "#60A5FA"
    ]
}
