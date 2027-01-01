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
    var maxHeight: CGFloat = 640
    let onClose: () -> Void
    let onAdded: (String) -> Void

    @State private var identifier = ""
    @State private var manual = false
    @State private var notice: String? = nil
    @State private var fetching = false
    @State private var fetchError: String? = nil
    /// Save-identifier-only is bound to the identifier whose fetch
    /// actually failed — never to whatever is typed later.
    @State private var failedKind: IdentifierKind? = nil
    @State private var failedValue: String? = nil
    /// Generation guard: cancelling (or superseding) a fetch makes
    /// its completion a no-op.
    @State private var fetchGeneration = 0
    // Manual form.
    @State private var title = ""
    @State private var authors = ""
    @State private var year = ""
    @State private var venue = ""
    @State private var doi = ""
    @State private var tags = ""
    @State private var type = "journal-article"
    @State private var formError: String? = nil

    private var palette: Palette { store.palette }
    private var kind: IdentifierKind? { IdentifierValidator.kind(of: identifier) }
    private var identifierValid: Bool { kind != nil }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                if manual {
                    manualForm
                } else {
                    identifierForm
                }
            }
            .padding(18)
        }
        .frame(maxWidth: 520, maxHeight: maxHeight)
        .background(palette.panelBg)
        .cornerRadius(14)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .stroke(palette.border, lineWidth: 1)
        )
        .padding(.horizontal, 18)
        .scrollDismissesKeyboard(.interactively)
        .onAppear {
            if identifier.isEmpty { identifier = prefill }
            if startManually { manual = true }
        }
        .onDisappear { cancelFetch() }
        .onChange(of: identifier) { _ in
            // Editing clears a stale error / save-only offer.
            if !fetching {
                fetchError = nil
                failedKind = nil
                failedValue = nil
            }
        }
    }

    private func cancelFetch() {
        fetchGeneration += 1
        fetching = false
    }

    private func close() {
        cancelFetch()
        onClose()
    }

    @ViewBuilder
    private var identifierForm: some View {
        Text("Add by identifier")
            .font(.app(19, weight: .bold))
            .foregroundColor(palette.text)
        Text("Paste a DOI, arXiv ID, ISBN or PMID (a doi.org link works too). Scholara fetches the title, authors and year from Crossref, arXiv, Open Library or PubMed and saves the paper to this device.")
            .font(.app(14))
            .foregroundColor(palette.textMuted)
            .fixedSize(horizontal: false, vertical: true)

        StyledTextField(palette: palette, placeholder: "DOI, arXiv ID, ISBN or PMID",
                        text: $identifier, mono: true, autoCapitalize: false,
                        label: "Identifier", keyboard: .URL,
                        autoFocus: true, showClear: true,
                        enabled: !fetching) {
            if identifierValid && !fetching { fetchAndAdd() }
        }

        if fetching {
            HStack(spacing: 10) {
                ProgressView()
                Text("Fetching metadata…")
                    .font(.app(13))
                    .foregroundColor(palette.textMuted)
            }
        } else if let errorText = fetchError {
            Text(errorText)
                .font(.app(13))
                .foregroundColor(Color(hex: 0xf87171))
                .fixedSize(horizontal: false, vertical: true)
            if let failedKind = failedKind, let failedValue = failedValue {
            BarButton(palette: palette,
                      title: "Save identifier only (no metadata)",
                      fullWidth: true) {
                if let duplicate = store.findDuplicate(kind: failedKind,
                                                       value: failedValue) {
                    fetchError = "Already in your library: \u{201C}\(duplicate.title)\u{201D}. No second copy was added."
                    self.failedKind = nil
                    self.failedValue = nil
                    return
                }
                let paper = store.addByIdentifier(kind: failedKind,
                                                  value: failedValue)
                onAdded(paper.id)
            }
            }
        } else if !identifier.trimmingCharacters(in: .whitespaces).isEmpty {
            if let kind = kind {
                Text("Recognised as a \(kind.rawValue).")
                    .font(.app(13))
                    .foregroundColor(palette.accent)
            } else {
                Text("That doesn't look like a DOI, arXiv ID, ISBN or PMID yet.")
                    .font(.app(13))
                    .foregroundColor(Color(hex: 0xf87171))
            }
        }

        HStack(spacing: 10) {
            BarButton(palette: palette, title: "Cancel", fullWidth: true,
                      action: close)
            AccentButton(palette: palette,
                         title: fetching ? "Fetching…" : "Add",
                         enabled: identifierValid && !fetching,
                         fullWidth: true) {
                fetchAndAdd()
            }
        }

        Divider().background(palette.border)

        Button {
            cancelFetch()
            notice = nil
            manual = true
        } label: {
            Text("Add manually instead")
                .font(.app(14, weight: .medium))
                .foregroundColor(palette.accent)
                .frame(maxWidth: .infinity, minHeight: 48)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
    }

    @ViewBuilder
    private var manualForm: some View {
        Text("Add manually")
            .font(.app(19, weight: .bold))
            .foregroundColor(palette.text)
        if let notice = notice {
            Text(notice)
                .font(.app(13))
                .foregroundColor(palette.textMuted)
                .fixedSize(horizontal: false, vertical: true)
        }

            VStack(alignment: .leading, spacing: 10) {
                SectionLabel(palette: palette, title: "TITLE")
                StyledTextField(palette: palette, placeholder: "Paper title (required)",
                                text: $title, label: "Title", autoFocus: true)
                SectionLabel(palette: palette, title: "AUTHORS (SEMICOLON SEPARATED)")
                StyledTextField(palette: palette,
                                placeholder: "Example, Ada; Sample, Alan",
                                text: $authors, label: "Authors")
                HStack(alignment: .top, spacing: 10) {
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel(palette: palette, title: "YEAR")
                        StyledTextField(palette: palette, placeholder: "Blank if unknown",
                                        text: $year, autoCapitalize: false,
                                        label: "Year", keyboard: .numberPad)
                    }
                    .frame(minWidth: 110, maxWidth: 150)
                    VStack(alignment: .leading, spacing: 6) {
                        SectionLabel(palette: palette, title: "VENUE")
                        StyledTextField(palette: palette,
                                        placeholder: "Journal / publisher",
                                        text: $venue, label: "Venue")
                    }
                }
                SectionLabel(palette: palette, title: "DOI (OPTIONAL)")
                StyledTextField(palette: palette, placeholder: "10.0000/example",
                                text: $doi, mono: true, autoCapitalize: false,
                                label: "DOI", keyboard: .URL)
                SectionLabel(palette: palette, title: "TAGS (COMMA SEPARATED)")
                StyledTextField(palette: palette,
                                placeholder: "methods, reading",
                                text: $tags, autoCapitalize: false,
                                label: "Tags")
                SectionLabel(palette: palette, title: "TYPE")
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 8) {
                        ForEach(["journal-article", "conference-paper", "book", "preprint", "thesis", "report", "web-page"],
                                id: \.self) { option in
                            Button {
                                type = option
                            } label: {
                                Text(option)
                                    .font(.app(13, weight: .semibold))
                                    .foregroundColor(palette.text)
                                    .padding(.horizontal, 12)
                                    .padding(.vertical, 6)
                                    .frame(minHeight: 48)
                                    .background(type == option ? palette.cardActiveBg
                                                                : palette.buttonBg)
                                    .cornerRadius(8)
                                    .contentShape(Rectangle())
                            }
                            .buttonStyle(.plain)
                            .accessibilityAddTraits(
                                type == option ? [.isSelected] : [])
                        }
                    }
                }
            }
        if let formError = formError {
            Text(formError)
                .font(.app(13, weight: .semibold))
                .foregroundColor(Color(hex: 0xf87171))
                .fixedSize(horizontal: false, vertical: true)
        }

        HStack(spacing: 10) {
            BarButton(palette: palette, title: "Cancel", fullWidth: true,
                      action: close)
            AccentButton(palette: palette, title: "Add paper",
                         fullWidth: true) {
                saveManual()
            }
        }
    }

    private func fetchAndAdd() {
        guard let kind = kind else { return }
        let value = IdentifierValidator.normalised(identifier)
        if let duplicate = store.findDuplicate(kind: kind, value: value) {
            failedKind = nil
            failedValue = nil
            fetchError = "Already in your library: \u{201C}\(duplicate.title)\u{201D}. No second copy was added."
            return
        }
        fetching = true
        fetchError = nil
        failedKind = nil
        failedValue = nil
        fetchGeneration += 1
        let generation = fetchGeneration
        MetadataFetcher.fetch(kind: kind, value: value) { result in
            // Cancelled or superseded while in flight: no effect.
            guard generation == fetchGeneration else { return }
            fetching = false
            switch result {
            case .success(let fetched):
                if let duplicate = store.findDuplicate(kind: kind,
                                                       value: value) {
                    fetchError = "Already in your library: \u{201C}\(duplicate.title)\u{201D}. No second copy was added."
                    return
                }
                let paper = store.addFetched(fetched)
                onAdded(paper.id)
            case .failure(let error):
                failedKind = kind
                failedValue = value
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
            guard let parsed = Int(cleanYear), (1000...2100).contains(parsed)
            else {
                formError = "Year must be blank (unknown) or a year like 2026."
                return
            }
            yearValue = parsed
        }
        let cleanDoi = IdentifierValidator.normalised(doi)
        if !cleanDoi.isEmpty {
            guard IdentifierValidator.kind(of: cleanDoi) == .doi else {
                formError = "That DOI doesn't look valid (expected 10.xxxx/…). Clear it or fix it."
                return
            }
            if let duplicate = store.findDuplicate(kind: .doi,
                                                   value: cleanDoi) {
                formError = "Already in your library: \u{201C}\(duplicate.title)\u{201D}. No second copy was added."
                return
            }
        }
        formError = nil
        var seenTags: Set<String> = []
        let cleanTags = tags.split(separator: ",")
            .map { DetailsView.normalisedTag(String($0)) }
            .filter { !$0.isEmpty && seenTags.insert($0).inserted }
        let paper = store.addPaper(
            title: cleanTitle,
            authors: authors.split(separator: ";")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty },
            year: yearValue,
            venue: venue.trimmingCharacters(in: .whitespaces),
            type: type,
            doi: cleanDoi,
            tags: cleanTags,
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
    var maxHeight: CGFloat = 640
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
        let needle = query.trimmingCharacters(in: .whitespaces)
        guard !needle.isEmpty else { return [] }
        var results: [Passage] = []
        for paper in store.papers where !paper.isTrashed {
            // Case-insensitive ranges on the original strings, so
            // snippet indices always belong to the string they cut.
            if let range = paper.abstractText.range(
                of: needle, options: .caseInsensitive) {
                results.append(Passage(
                    paper: paper,
                    snippet: snippet(in: paper.abstractText, around: range)))
            } else if paper.title.range(of: needle,
                                         options: .caseInsensitive) != nil
                        || paper.authorsLine.range(
                            of: needle, options: .caseInsensitive) != nil
                        || paper.doi.range(of: needle,
                                           options: .caseInsensitive) != nil
                        || paper.tags.contains(where: {
                            $0.range(of: needle,
                                     options: .caseInsensitive) != nil
                        }) {
                results.append(Passage(
                    paper: paper,
                    snippet: paper.abstractText.isEmpty
                        ? paper.metaLine : paper.abstractText))
            }
        }
        return results
    }

    private struct Command: Identifiable {
        let title: String
        let icon: String
        let action: PaletteCommand
        var id: String { title }
    }

    private var allCommands: [Command] {
        var commands: [Command] = [
            Command(title: "Add by identifier…", icon: "plus.circle",
                    action: .addByIdentifier),
            Command(title: "Add manually…", icon: "square.and.pencil",
                    action: .addManually),
            Command(title: "Import BibTeX / RIS…", icon: "tray.and.arrow.down",
                    action: .importLibrary),
            Command(title: "Backup…", icon: "externaldrive",
                    action: .backup),
            Command(title: "Sync (not available yet)", icon: "arrow.triangle.2.circlepath",
                    action: .syncNow),
            Command(title: "Settings", icon: "gearshape", action: .settings),
            Command(title: "New custom theme…", icon: "paintpalette",
                    action: .newCustomTheme),
        ]
        for theme in ThemeId.allCases {
            commands.append(Command(title: "Theme: \(theme.label)",
                                    icon: "circle.lefthalf.filled",
                                    action: .theme(theme.rawValue)))
        }
        for theme in store.customThemes {
            commands.append(Command(title: "Theme: \(theme.name)",
                                    icon: "circle.lefthalf.filled",
                                    action: .theme("custom:" + theme.name)))
        }
        return commands
    }

    private var filteredCommands: [Command] {
        let needle = query.trimmingCharacters(in: .whitespaces)
        guard !needle.isEmpty else { return allCommands }
        return allCommands.filter {
            $0.title.range(of: needle, options: .caseInsensitive) != nil
        }
    }

    var body: some View {
        let foundPassages = passages
        let commands = filteredCommands
        let searching = !query.trimmingCharacters(in: .whitespaces).isEmpty
        return VStack(alignment: .leading, spacing: 12) {
            StyledTextField(palette: palette,
                            placeholder: "Search papers, authors, DOI or a command…",
                            text: $query, autoCapitalize: false,
                            label: "Command palette search",
                            autoFocus: true, showClear: true)

            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if searching && foundPassages.isEmpty && commands.isEmpty {
                        Text("No papers or commands match \u{201C}\(query)\u{201D}.")
                            .font(.app(14))
                            .foregroundColor(palette.textMuted)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(12)
                            .background(palette.cardBg)
                            .cornerRadius(10)
                    }

                    VStack(alignment: .leading, spacing: 8) {
                        SectionLabel(palette: palette, title: "PAPERS")
                        if !searching {
                            Text("Type to search titles, authors, DOIs, tags and abstracts.")
                                .font(.app(14))
                                .foregroundColor(palette.textMuted)
                        } else if foundPassages.isEmpty {
                            Text("No papers match \u{201C}\(query)\u{201D}.")
                                .font(.app(14))
                                .foregroundColor(palette.textMuted)
                        } else {
                            ForEach(foundPassages) { entry in
                                Button {
                                    onOpenPaper(entry.paper.id)
                                } label: {
                                    VStack(alignment: .leading, spacing: 4) {
                                        Text(entry.paper.title)
                                            .font(.app(14, weight: .bold))
                                            .foregroundColor(palette.text)
                                            .multilineTextAlignment(.leading)
                                        Text(entry.snippet)
                                            .font(.app(13))
                                            .foregroundColor(palette.textMuted)
                                            .multilineTextAlignment(.leading)
                                            .lineLimit(2)
                                    }
                                    .frame(maxWidth: .infinity, minHeight: 48,
                                           alignment: .leading)
                                    .padding(12)
                                    .background(palette.cardBg)
                                    .cornerRadius(10)
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 10)
                                            .stroke(palette.border, lineWidth: 1)
                                    )
                                    .contentShape(Rectangle())
                                }
                                .buttonStyle(.plain)
                            }
                        }
                    }

                    if !commands.isEmpty {
                        VStack(alignment: .leading, spacing: 2) {
                            SectionLabel(palette: palette, title: "COMMANDS")
                                .padding(.bottom, 6)
                            ForEach(Array(commands.enumerated()),
                                    id: \.element.id) { index, command in
                                commandRow(command.title, icon: command.icon,
                                           highlighted: index == 0) {
                                    onCommand(command.action)
                                }
                            }
                        }
                    }
                }
                .padding(.bottom, 8)
            }
            .frame(maxHeight: max(160, maxHeight - 110))
            .scrollDismissesKeyboard(.interactively)
        }
        .padding(16)
        .frame(maxWidth: 540, maxHeight: maxHeight)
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

    private func commandRow(_ title: String, icon: String,
                            highlighted: Bool = false,
                            action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: icon)
                    .font(.app(18))
                    .foregroundColor(highlighted ? palette.accent
                                                 : palette.textMuted)
                    .frame(minWidth: 28, minHeight: 28)
                Text(title)
                    .font(.app(15, weight: highlighted ? .semibold : .regular))
                    .foregroundColor(highlighted ? palette.text
                                                 : palette.textMuted)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .frame(maxWidth: .infinity, minHeight: 52)
            .padding(.horizontal, 12)
            .padding(.vertical, 4)
            .background(highlighted ? palette.cardActiveBg : Color.clear)
            .cornerRadius(8)
            .contentShape(Rectangle())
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
    var maxHeight: CGFloat = 640
    let onClose: () -> Void
    /// (added, skippedDuplicates)
    let onImported: (Int, Int) -> Void

    @State private var paste = ""
    @State private var showFileImporter = false
    @State private var message: String? = nil
    @ScaledMetric(relativeTo: .body) private var editorHeight: CGFloat = 150

    private var palette: Palette { store.palette }

    var body: some View {
        ScrollView {
        VStack(alignment: .leading, spacing: 14) {
            Text("Import library")
                .font(.app(19, weight: .bold))
                .foregroundColor(palette.text)
            Text("Import BibTeX or RIS — pick a .bib/.ris file, or paste the text below. Papers are added to this device's library; duplicates are skipped.")
                .font(.app(14))
                .foregroundColor(palette.textMuted)
                .fixedSize(horizontal: false, vertical: true)

            ZStack(alignment: .topLeading) {
                RoundedRectangle(cornerRadius: 8).fill(palette.codeBg)
                if paste.isEmpty {
                    Text("Paste BibTeX or RIS here…")
                        .font(.app(13, design: .monospaced))
                        .foregroundColor(palette.textFaint)
                        .padding(12)
                        .accessibilityHidden(true)
                }
                TextEditor(text: $paste)
                    .font(.app(13, design: .monospaced))
                    .foregroundColor(palette.text)
                    .scrollContentBackground(.hidden)
                    .padding(6)
                    .accessibilityLabel("BibTeX or RIS text to import")
            }
            .frame(minHeight: editorHeight)
            .overlay(
                RoundedRectangle(cornerRadius: 8)
                    .stroke(palette.border, lineWidth: 1)
            )

            if let message = message {
                Text(message)
                    .font(.app(13, weight: .semibold))
                    .foregroundColor(Color(hex: 0xf87171))
                    .fixedSize(horizontal: false, vertical: true)
            }

            VStack(spacing: 10) {
                AccentButton(palette: palette, title: "Import pasted",
                             fullWidth: true) {
                    runImport(paste)
                }
                BarButton(palette: palette, title: "Choose file",
                          fullWidth: true) {
                    showFileImporter = true
                }
                BarButton(palette: palette, title: "Cancel",
                          fullWidth: true, action: onClose)
            }
        }
        .padding(18)
        }
        .frame(maxWidth: 520, maxHeight: maxHeight)
        .background(palette.panelBg)
        .cornerRadius(14)
        .overlay(
            RoundedRectangle(cornerRadius: 14)
                .stroke(palette.border, lineWidth: 1)
        )
        .padding(.horizontal, 18)
        .scrollDismissesKeyboard(.interactively)
        .onChange(of: paste) { _ in message = nil }
        .fileImporter(isPresented: $showFileImporter,
                      allowedContentTypes: [.plainText, .data]) { result in
            switch result {
            case .success(let url):
                let scoped = url.startAccessingSecurityScopedResource()
                defer { if scoped { url.stopAccessingSecurityScopedResource() } }
                if let data = try? Data(contentsOf: url),
                   let text = String(data: data, encoding: .utf8) {
                    runImport(text)
                } else {
                    message = "Could not read that file as text."
                }
            case .failure(let error):
                // Cancelling the picker is not an error.
                if (error as NSError).code != NSUserCancelledError {
                    message = "Could not open that file."
                }
            }
        }
    }

    private func runImport(_ text: String) {
        let report = store.importTextReporting(text)
        if report.added == 0 && report.skippedDuplicates == 0 {
            message = "No BibTeX/RIS entries with a title found — nothing was imported."
        } else {
            onImported(report.added, report.skippedDuplicates)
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
/// One-shot requests into Settings; consumed (reset to nil) after
/// acting, so invoking one while already in Settings works and
/// re-entering Settings never replays it.
enum SettingsRequest: Equatable {
    case backup
    case updates
    case newTheme
}

struct SettingsView: View {
    @ObservedObject var store: LibraryStore
    let onBack: () -> Void
    @Binding var request: SettingsRequest?

    private enum ActiveAlert: Identifiable {
        case restore
        case emptyTrash
        case safetyRestore
        case update
        var id: String {
            switch self {
            case .restore: return "restore"
            case .emptyTrash: return "emptyTrash"
            case .safetyRestore: return "safetyRestore"
            case .update: return "update"
            }
        }
    }

    @State private var editingTheme: CustomTheme? = nil
    @State private var themeEditorNonce = 0
    @State private var showThemeEditor = false
    @State private var showBackupExporter = false
    @State private var backupDocument: BackupDocument? = nil
    @State private var showBackupImporter = false
    @State private var pendingRestore: Data? = nil
    @State private var restoreSummary = ""
    @State private var activeAlert: ActiveAlert? = nil
    @State private var appearanceMessage: String? = nil
    @State private var backupMessage: String? = nil
    @State private var libraryMessage: String? = nil
    @State private var updateMessage: String? = nil
    @State private var autoCheckUpdates = UpdateChecker.autoCheckEnabled
    @State private var checkingUpdates = false
    @State private var availableUpdate: ReleaseInfo? = nil
    @State private var lastChecked: Date? = UpdateChecker.lastCheck

    private var palette: Palette { store.palette }

    var body: some View {
        ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    HStack(spacing: 6) {
                        IconButton(palette: palette, glyph: "‹",
                                   label: "Back to library", action: onBack)
                        Text("Settings")
                            .font(.app(20, weight: .bold))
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
                        themeEditorNonce += 1
                        showThemeEditor = true
                    } label: {
                        Text("＋  New custom theme")
                            .font(.app(15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                    Text("The theme is remembered on this device — it is a preference of this device, not library data. Custom themes can be exported and imported as JSON from the editor.")
                        .font(.app(13))
                        .foregroundColor(palette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    if let appearanceMessage = appearanceMessage {
                        Text(appearanceMessage)
                            .font(.app(13, weight: .semibold))
                            .foregroundColor(palette.accent)
                    }

                    SectionLabel(palette: palette, title: "BACKUP")
                        .padding(.top, 10)
                        .id("backup")
                    Text("One backup file holds your library, settings and custom themes. Keep it somewhere safe; restoring replaces what is on this device (a safety copy is saved first).")
                        .font(.app(13))
                        .foregroundColor(palette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    HStack(spacing: 10) {
                        Button {
                            // Generate the backup only when asked,
                            // never during body rendering.
                            backupDocument = BackupDocument(
                                data: store.backupData())
                            showBackupExporter = true
                        } label: {
                            Text("Export backup")
                                .font(.app(15, weight: .semibold))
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
                                .font(.app(15, weight: .semibold))
                                .foregroundColor(palette.text)
                                .frame(maxWidth: .infinity, minHeight: 48)
                                .background(palette.buttonBg)
                                .cornerRadius(8)
                        }
                        .buttonStyle(.plain)
                    }
                    if let safetyURL = store.latestSafetyCopyURL() {
                        BarButton(
                            palette: palette,
                            title: "Restore latest safety copy (\(safetyURL.lastPathComponent))",
                            fullWidth: true) {
                            activeAlert = .safetyRestore
                        }
                    }
                    if let backupMessage = backupMessage {
                        Text(backupMessage)
                            .font(.app(13, weight: .semibold))
                            .foregroundColor(palette.accent)
                            .fixedSize(horizontal: false, vertical: true)
                    }

                    SectionLabel(palette: palette, title: "LIBRARY")
                        .padding(.top, 10)
                    Button {
                        let added = store.loadExampleLibrary()
                        libraryMessage = added == 0
                            ? "Example library is already loaded."
                            : "Loaded \(added) example papers (demo data)."
                    } label: {
                        Text("Load example library (demo)")
                            .font(.app(15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                    Text("Demo only: adds clearly-labelled example papers so you can look around. Your real library starts empty.")
                        .font(.app(13))
                        .foregroundColor(palette.textMuted)
                        .fixedSize(horizontal: false, vertical: true)
                    Button {
                        activeAlert = .emptyTrash
                    } label: {
                        Text("Empty Trash")
                            .font(.app(15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)

                    if let libraryMessage = libraryMessage {
                        Text(libraryMessage)
                            .font(.app(13, weight: .semibold))
                            .foregroundColor(palette.accent)
                    }

                    SectionLabel(palette: palette, title: "ABOUT")
                        .padding(.top, 10)
                    VStack(alignment: .leading, spacing: 4) {
                        Text("Scholara v\(ScholaraVersion.current)")
                            .font(.app(15, weight: .semibold))
                            .foregroundColor(palette.text)
                        Text("Local-first · no account needed")
                            .font(.app(13))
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
                                .font(.app(15, weight: .semibold))
                                .foregroundColor(palette.text)
                            Text("Check GitHub Releases once a day. Nothing installs without your click.")
                                .font(.app(13))
                                .foregroundColor(palette.textMuted)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                        Spacer()
                        Toggle("Automatic updates", isOn: $autoCheckUpdates)
                            .labelsHidden()
                            .tint(palette.accent)
                            .accessibilityLabel("Automatic updates")
                            .onChange(of: autoCheckUpdates) { enabled in
                                UpdateChecker.autoCheckEnabled = enabled
                                if enabled { checkForUpdates() }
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
                    Text("Scholara v\(ScholaraVersion.current) · Last checked: \(lastChecked.map { $0.formatted(.iso8601.year().month().day()) } ?? "never")")
                        .font(.app(13))
                        .foregroundColor(palette.textMuted)
                    BarButton(palette: palette,
                              title: checkingUpdates
                                ? "Checking…" : "Check for updates",
                              fullWidth: true,
                              enabled: !checkingUpdates) {
                        checkForUpdates()
                    }
                    if let updateMessage = updateMessage {
                        Text(updateMessage)
                            .font(.app(13, weight: .semibold))
                            .foregroundColor(palette.accent)
                            .fixedSize(horizontal: false, vertical: true)
                    }
                }
                .padding(.horizontal, 16)
                .padding(.top, 14)
                .padding(.bottom, 32)
            }
            .scrollDismissesKeyboard(.interactively)
            .task(id: request) {
                guard let pending = request else { return }
                // Let layout settle before scrolling to the anchor.
                try? await Task.sleep(nanoseconds: 350_000_000)
                guard !Task.isCancelled else { return }
                switch pending {
                case .backup:
                    withAnimation { proxy.scrollTo("backup", anchor: .top) }
                case .updates:
                    withAnimation { proxy.scrollTo("updates", anchor: .top) }
                case .newTheme:
                    editingTheme = nil
                    themeEditorNonce += 1
                    showThemeEditor = true
                }
                if request == pending { request = nil }
            }
            .onAppear { lastChecked = UpdateChecker.lastCheck }
        }
        .sheet(isPresented: $showThemeEditor) {
            ThemeEditorView(store: store, existing: editingTheme,
                            onMessage: { appearanceMessage = $0 }) {
                showThemeEditor = false
            }
            .id("\(editingTheme?.name ?? "new")-\(themeEditorNonce)")
        }
        .fileExporter(isPresented: $showBackupExporter,
                      document: backupDocument ?? BackupDocument(data: Data()),
                      contentType: .zip,
                      defaultFilename: "scholara-backup.zip") { result in
            switch result {
            case .success:
                backupMessage = "Backup exported."
            case .failure(let error):
                if (error as NSError).code != NSUserCancelledError {
                    backupMessage = "Backup export failed."
                }
            }
            backupDocument = nil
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
                    activeAlert = .restore
                } else {
                    backupMessage = "That file is not a Scholara backup (manifest missing or unsupported)."
                }
            case .failure(let error):
                if (error as NSError).code != NSUserCancelledError {
                    backupMessage = "Could not open that file."
                }
            }
        }
        .alert(item: $activeAlert) { alert in
            switch alert {
            case .restore:
                return Alert(
                    title: Text("Restore this backup?"),
                    message: Text(restoreSummary),
                    primaryButton: .destructive(Text("Restore")) {
                        if let data = pendingRestore,
                           let safety = store.applyRestore(data) {
                            backupMessage = "Backup restored. Safety copy: \(safety)"
                        } else {
                            backupMessage = "Restore failed — the backup could not be read."
                        }
                        pendingRestore = nil
                    },
                    secondaryButton: .cancel { pendingRestore = nil })
            case .emptyTrash:
                let count = store.scopedPapers(.trash).count
                return Alert(
                    title: Text("Empty Trash?"),
                    message: Text("All \(count) \(count == 1 ? "paper" : "papers") in Trash will be permanently deleted from this device. This cannot be undone."),
                    primaryButton: .destructive(Text("Empty Trash")) {
                        let removed = store.emptyTrash()
                        libraryMessage = removed == 0
                            ? "Trash is already empty."
                            : "Permanently deleted \(removed) \(removed == 1 ? "paper" : "papers")."
                    },
                    secondaryButton: .cancel())
            case .safetyRestore:
                return Alert(
                    title: Text("Restore safety copy \(store.latestSafetyCopyURL()?.lastPathComponent ?? "")?"),
                    message: Text("This replaces the library on this device with the safety copy saved before the last restore."),
                    primaryButton: .destructive(Text("Restore safety copy")) {
                        do {
                            try store.restoreLatestSafetyCopy()
                            backupMessage = "Safety copy restored."
                        } catch {
                            backupMessage = "Safety copy could not be restored: \(error.localizedDescription)"
                        }
                    },
                    secondaryButton: .cancel())
            case .update:
                return Alert(
                    title: Text("Update available"),
                    message: Text(availableUpdate.map {
                        "\($0.name.isEmpty ? "Scholara v" + $0.version : $0.name) is available (you have v\(ScholaraVersion.current)). Do you want to update?"
                    } ?? ""),
                    primaryButton: .default(Text("View release")) {
                        if let release = availableUpdate,
                           let url = URL(string: release.htmlUrl.isEmpty
                                ? ScholaraVersion.releasesPage
                                : release.htmlUrl) {
                            UIApplication.shared.open(url)
                        }
                        availableUpdate = nil
                    },
                    secondaryButton: .cancel { availableUpdate = nil })
            }
        }
    }

    private func checkForUpdates() {
        guard !checkingUpdates else { return }
        checkingUpdates = true
        updateMessage = nil
        UpdateChecker.check { result in
            checkingUpdates = false
            lastChecked = UpdateChecker.lastCheck
            switch result {
            case .success(let release):
                if let release = release {
                    availableUpdate = release
                    activeAlert = .update
                } else {
                    updateMessage = "Scholara v\(ScholaraVersion.current) is up to date."
                }
            case .failure(let error):
                updateMessage = error.localizedDescription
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
                            .font(.app(16, weight: .bold))
                            .foregroundColor(palette.text)
                            .lineLimit(1)
                        Text(subtitle)
                            .font(.app(13))
                            .foregroundColor(palette.textMuted)
                            .multilineTextAlignment(.leading)
                    }
                    Spacer(minLength: 0)
                    if selected {
                        Text("✓")
                            .font(.app(17, weight: .bold))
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
                    themeEditorNonce += 1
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
        .accessibilityElement(children: .contain)
        .accessibilityAddTraits(selected ? [.isSelected] : [])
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
    var onMessage: (String) -> Void = { _ in }
    let onClose: () -> Void

    @State private var name: String
    @State private var isDark: Bool
    @State private var colors: [String: String]
    /// The theme this draft will replace on save. Cleared when a
    /// theme JSON is imported, so import-save never deletes the
    /// theme that happened to be open.
    @State private var originalName: String?
    @State private var message: String? = nil
    @State private var confirmDelete = false
    @State private var pendingOverwriteApply: Bool? = nil
    @State private var showExporter = false
    @State private var exportDocument: ThemeDocument? = nil
    @State private var showImporter = false
    @State private var swatchRole: String? = nil

    init(store: LibraryStore, existing: CustomTheme?,
         onMessage: @escaping (String) -> Void = { _ in },
         onClose: @escaping () -> Void) {
        self._store = ObservedObject(wrappedValue: store)
        self.existing = existing
        self.onMessage = onMessage
        self.onClose = onClose
        // Draft is seeded per presentation: editing starts from the
        // theme, a new theme clones the currently active palette.
        let start: CustomTheme
        if let existing = existing {
            start = existing
        } else if store.selectedTheme.hasPrefix("custom:"),
                  let active = store.customThemes.first(where: {
                      "custom:" + $0.name == store.selectedTheme
                  }) {
            start = active
        } else {
            start = store.themeId.themeData
        }
        _name = State(initialValue: existing?.name ?? "")
        _isDark = State(initialValue: start.isDark)
        _colors = State(initialValue: start.colors)
        _originalName = State(initialValue: existing?.name)
    }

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
                    Text(originalName == nil ? "New custom theme" : "Edit custom theme")
                        .font(.app(19, weight: .bold))
                        .foregroundColor(palette.text)
                        .lineLimit(1)
                    Spacer(minLength: 0)
                }

                SectionLabel(palette: palette, title: "NAME")
                StyledTextField(palette: palette, placeholder: "My theme",
                                text: $name, label: "Theme name")

                Button {
                    isDark.toggle()
                } label: {
                    Text("Dark theme: \(isDark ? "On" : "Off")")
                        .accessibilityLabel("Dark theme")
                        .font(.app(15, weight: .semibold))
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
                        .font(.app(13))
                        .foregroundColor(palette.accent)
                        .fixedSize(horizontal: false, vertical: true)
                }
                SectionLabel(palette: palette, title: "COLOURS")
                ForEach(ThemeRoles.all, id: \.self) { role in
                    roleRow(role)
                }

                HStack(spacing: 10) {
                    Button {
                        if draft.isValid {
                            exportDocument = ThemeDocument(
                                text: draft.exportJSON())
                            showExporter = true
                        } else {
                            message = "Name the theme and fix any invalid hex colours first."
                        }
                    } label: {
                        Text("Export JSON")
                            .font(.app(15, weight: .semibold))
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
                            .font(.app(15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                }

                if originalName != nil {
                    Button {
                        confirmDelete = true
                    } label: {
                        Text("Delete theme \u{201C}\(originalName ?? "")\u{201D}")
                            .font(.app(15, weight: .semibold))
                            .foregroundColor(palette.text)
                            .frame(maxWidth: .infinity, minHeight: 48)
                            .background(palette.buttonBg)
                            .cornerRadius(8)
                    }
                    .buttonStyle(.plain)
                }
            }
            .padding(16)
            .padding(.bottom, 24)
        }
        .background(palette.appBg)
        .scrollDismissesKeyboard(.interactively)
        .safeAreaInset(edge: .bottom) {
            // Sticky Save bar: errors render here, next to Save.
            VStack(alignment: .leading, spacing: 8) {
                if let message = message {
                    Text(message)
                        .font(.app(13, weight: .semibold))
                        .foregroundColor(Color(hex: 0xf87171))
                        .fixedSize(horizontal: false, vertical: true)
                }
                HStack(spacing: 10) {
                    BarButton(palette: palette, title: "Save",
                              fullWidth: true) {
                        save(apply: false)
                    }
                    AccentButton(palette: palette, title: "Save & apply",
                                 fullWidth: true) {
                        save(apply: true)
                    }
                }
            }
            .padding(.horizontal, 16)
            .padding(.vertical, 10)
            .background(palette.barBg)
            .overlay(alignment: .top) {
                Divider().background(palette.border)
            }
        }
        .alert("Delete theme \u{201C}\(originalName ?? "")\u{201D}?",
               isPresented: $confirmDelete) {
            Button("Cancel", role: .cancel) {}
            Button("Delete", role: .destructive) {
                if let originalName = originalName {
                    store.deleteCustomTheme(named: originalName)
                    onMessage("Deleted theme \u{201C}\(originalName)\u{201D}.")
                }
                onClose()
            }
        } message: {
            Text("It will be removed from this device. Export it first if you want to keep it.")
        }
        .alert("Replace theme \u{201C}\(draft.name)\u{201D}?",
               isPresented: Binding(
                   get: { pendingOverwriteApply != nil },
                   set: { if !$0 { pendingOverwriteApply = nil } })) {
            Button("Cancel", role: .cancel) { pendingOverwriteApply = nil }
            Button("Replace", role: .destructive) {
                let apply = pendingOverwriteApply ?? false
                pendingOverwriteApply = nil
                performSave(apply: apply)
            }
        } message: {
            Text("A custom theme named \u{201C}\(draft.name)\u{201D} already exists. Replacing it cannot be undone.")
        }
        .sheet(isPresented: Binding(
            get: { swatchRole != nil },
            set: { if !$0 { swatchRole = nil } })) {
            swatchSheet
        }
        .fileExporter(isPresented: $showExporter,
                      document: exportDocument ?? ThemeDocument(text: ""),
                      contentType: .json,
                      defaultFilename: "\(draft.name).json") { result in
            switch result {
            case .success:
                message = "Theme exported as JSON."
            case .failure(let error):
                if (error as NSError).code != NSUserCancelledError {
                    message = "Theme export failed."
                }
            }
            exportDocument = nil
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
                    // Importing detaches the draft from the theme
                    // that was open: Save/Delete no longer target it.
                    originalName = nil
                    message = "Theme imported — review it, then Save."
                } else {
                    message = "That file is not a Scholara theme JSON (name, is_dark and all 18 colours are required)."
                }
            case .failure(let error):
                if (error as NSError).code != NSUserCancelledError {
                    message = "Could not open that file."
                }
            }
        }
    }

    private var preview: some View {
        let previewPalette = previewPalette
        return VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 10) {
                LogoBadge(palette: previewPalette, size: 36)
                Text("Scholara")
                    .font(.app(17, weight: .bold))
                    .foregroundColor(previewPalette.text)
                    .lineLimit(1)
            }
            VStack(alignment: .leading, spacing: 5) {
                Text("Example paper title")
                    .font(.app(15, weight: .bold))
                    .foregroundColor(previewPalette.text)
                    .lineLimit(2)
                Text("Author, A. · 2026 · journal-article")
                    .font(.app(13))
                    .foregroundColor(previewPalette.textMuted)
                    .lineLimit(1)
                HStack(spacing: 10) {
                    TagPill(palette: previewPalette, title: "#methods")
                    Text("Add")
                        .font(.app(14, weight: .semibold))
                        .foregroundColor(previewPalette.onAccent)
                        .padding(.horizontal, 18)
                        .frame(minHeight: 48)
                        .background(previewPalette.accent)
                        .cornerRadius(8)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(14)
            .background(previewPalette.cardBg)
            .cornerRadius(10)
            .overlay(
                RoundedRectangle(cornerRadius: 10)
                    .stroke(previewPalette.border, lineWidth: 1)
            )
        }
        .frame(maxWidth: .infinity, alignment: .leading)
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
            Button {
                swatchRole = role
            } label: {
                RoundedRectangle(cornerRadius: 9)
                    .fill(Color(hexString: colors[role] ?? "#000000"))
                    .frame(minWidth: 48, minHeight: 48)
                    .overlay(
                        RoundedRectangle(cornerRadius: 9)
                            .stroke(palette.textFaint, lineWidth: 1.5)
                    )
                    .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(
                "\(ThemeRoles.labels[role] ?? role) swatch, \(colors[role] ?? "")")

            VStack(alignment: .leading, spacing: 1) {
                Text(ThemeRoles.labels[role] ?? role)
                    .font(.app(15))
                    .foregroundColor(palette.text)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
                Text(role)
                    .font(.app(12))
                    .foregroundColor(palette.textFaint)
                    .lineLimit(2)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            StyledTextField(
                palette: palette,
                placeholder: "#RRGGBB",
                text: Binding(
                    get: { colors[role] ?? "" },
                    set: { colors[role] = $0 }
                ),
                mono: true,
                autoCapitalize: false,
                label: "\(ThemeRoles.labels[role] ?? role) hex colour"
            )
            .frame(minWidth: 112, maxWidth: 150)
        }
    }

    private var swatchSheet: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 6) {
                    Text(swatchRole.map {
                        ThemeRoles.labels[$0] ?? $0
                    } ?? "Colour")
                        .font(.app(19, weight: .bold))
                        .foregroundColor(palette.text)
                        .lineLimit(2)
                    Spacer(minLength: 0)
                    IconButton(palette: palette, glyph: "✕",
                               label: "Close") { swatchRole = nil }
                }
                LazyVGrid(
                    columns: [GridItem(.adaptive(minimum: 64), spacing: 12)],
                    spacing: 12) {
                    ForEach(Self.swatches, id: \.self) { hex in
                        Button {
                            if let role = swatchRole {
                                colors[role] = hex
                            }
                            swatchRole = nil
                        } label: {
                            VStack(spacing: 6) {
                                RoundedRectangle(cornerRadius: 10)
                                    .fill(Color(hexString: hex))
                                    .frame(minWidth: 52, minHeight: 52)
                                    .overlay(
                                        RoundedRectangle(cornerRadius: 10)
                                            .stroke(palette.textFaint,
                                                    lineWidth: 1.5)
                                    )
                                Text(hex)
                                    .font(.app(11, design: .monospaced))
                                    .foregroundColor(palette.textMuted)
                                    .lineLimit(1)
                            }
                            .frame(minWidth: 64, minHeight: 84)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .accessibilityLabel("Use colour \(hex)")
                    }
                }
            }
            .padding(16)
            .padding(.bottom, 24)
        }
        .background(palette.appBg)
    }

    private func save(apply: Bool) {
        guard draft.isValid else {
            message = draft.name.isEmpty
                ? "Give the theme a name first."
                : "Every colour must be a hex value like #0A1018."
            return
        }
        if ThemeId.allCases.contains(where: {
            $0.label.lowercased() == draft.name.lowercased()
        }) {
            message = "\u{201C}\(draft.name)\u{201D} is a built-in theme name — pick a different name."
            return
        }
        // Overwriting a different existing theme needs confirmation.
        if draft.name != originalName,
           store.customThemes.contains(where: { $0.name == draft.name }) {
            pendingOverwriteApply = apply
            return
        }
        performSave(apply: apply)
    }

    private func performSave(apply: Bool) {
        let wasSelected = originalName.map {
            store.selectedTheme == "custom:" + $0
        } ?? false
        store.saveCustomTheme(draft, apply: apply || wasSelected)
        if let originalName = originalName, originalName != draft.name {
            store.deleteCustomTheme(named: originalName)
            // Deleting the selected theme resets selection; a rename
            // of the selected theme stays selected under its new name.
            if wasSelected {
                store.selectedTheme = "custom:" + draft.name
            }
        }
        onMessage(apply || wasSelected
                  ? "Saved and applied theme \u{201C}\(draft.name)\u{201D}."
                  : "Saved theme \u{201C}\(draft.name)\u{201D}.")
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
