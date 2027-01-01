import Foundation
import Compression

// MARK: - Model
//
// Mobile v3: the library is this app's own persisted Codable file
// (library.json in Documents), written only by this app — the iOS
// edition of the single-writer rule. It is not the desktop
// `scholara-db` schema and never pretends to be synced; when phone
// sync lands it will replay from here. First launch is an EMPTY
// library: example papers load only from the explicitly labelled
// demo action in Settings. Delete/trash/restore and backup operate
// on this file and really mutate it.

enum ReadingStatus: String, Codable, CaseIterable {
    case unread
    case reading
    case read

    var label: String {
        switch self {
        case .unread: return "Unread"
        case .reading: return "Reading"
        case .read: return "Read"
        }
    }
}

struct Paper: Identifiable, Codable, Equatable {
    var id: String
    var title: String
    /// Authors in "Family, Given" form, as the desktop inspector shows them.
    var authors: [String]
    var year: Int
    var venue: String
    /// Desktop item type slug: journal-article, conference-paper, book, misc.
    var type: String
    var doi: String
    /// Canonical identifier URL (arXiv/OpenLibrary/PubMed/doi.org),
    /// written at add time so duplicate detection can recognise
    /// ISBN/PMID/arXiv records. Decoded with a default so libraries
    /// saved before this field existed still load.
    var url: String = ""
    var abstractText: String
    var tags: [String]
    var collections: [String]
    var isFavorite: Bool
    var readingStatus: ReadingStatus
    /// 1 (highest) to 3.
    var priority: Int
    var note: String
    var isTrashed: Bool
    /// Monotonic insertion order; "Newest" sorts by this, like date-added.
    var addedOrder: Int
    /// Bibliographic detail when known (import/fetch); "" = unknown.
    var isbn: String = ""
    var arxivId: String = ""
    var volume: String = ""
    var pages: String = ""
    var publisher: String = ""

    var authorsLine: String {
        authors.joined(separator: "; ")
    }

    var metaLine: String {
        var parts: [String] = []
        if !authorsLine.isEmpty { parts.append(authorsLine) }
        if year > 0 { parts.append(String(year)) }
        parts.append(type)
        return parts.joined(separator: " · ")
    }

    /// BibLaTeX entry type for the desktop item type.
    var bibType: String {
        switch type {
        case "journal-article": return "article"
        case "conference-paper": return "inproceedings"
        case "book": return "book"
        case "book-chapter": return "inbook"
        case "thesis": return "thesis"
        case "report": return "report"
        case "preprint", "web-page": return "online"
        default: return "misc"
        }
    }

    /// Citation key like the desktop's: first author family + year + first
    /// distinctive title word ("example2024alpha").
    var citationKey: String {
        // ASCII-folded family + year + first distinctive title word.
        // A non-Latin first author folds to nothing, so fall back to
        // "anon" instead of emitting an empty/broken key.
        func folded(_ value: String) -> String {
            value.folding(options: [.diacriticInsensitive, .caseInsensitive],
                          locale: Locale(identifier: "en_US"))
                .filter { $0.isASCII && ($0.isLetter || $0.isNumber) }
        }
        let family = (authors.first ?? "anon")
            .split(separator: ",").first.map(String.init) ?? "anon"
        let cleanFamily = folded(family)
        let words = title.folding(
                options: [.diacriticInsensitive, .caseInsensitive],
                locale: Locale(identifier: "en_US"))
            .components(separatedBy: CharacterSet.alphanumerics.inverted)
            .map { folded($0) }
            .filter { !$0.isEmpty }
        let stop: Set<String> = ["example", "paper", "book", "the", "a", "an", "of", "on", "for"]
        let distinctive = words.first(where: { !stop.contains($0) }) ?? "item"
        let yearPart = year > 0 ? String(year) : ""
        return "\(cleanFamily.isEmpty ? "anon" : cleanFamily)\(yearPart)\(distinctive)"
    }

    var biblatex: String {
        // Escape BibTeX specials so braces/&/% in a title cannot
        // break the entry; the URL field is left raw for \url.
        func esc(_ value: String) -> String {
            value.replacingOccurrences(of: "\\", with: "\\textbackslash{}")
                .replacingOccurrences(of: "{", with: "\\{")
                .replacingOccurrences(of: "}", with: "\\}")
                .replacingOccurrences(of: "&", with: "\\&")
                .replacingOccurrences(of: "%", with: "\\%")
                .replacingOccurrences(of: "#", with: "\\#")
                .replacingOccurrences(of: "_", with: "\\_")
        }
        var lines: [String] = []
        lines.append("@\(bibType){\(citationKey),")
        if !authors.isEmpty {
            lines.append("  author = {\(esc(authors.joined(separator: " and ")))},")
        }
        lines.append("  title = {\(esc(title))},")
        if !venue.isEmpty {
            let field = bibType == "article" ? "journaltitle"
                : (bibType == "book" || bibType == "report" ? "publisher"
                   : bibType == "thesis" ? "institution" : "booktitle")
            lines.append("  \(field) = {\(esc(venue))},")
        }
        if year > 0 {
            lines.append("  year = {\(year)},")
        }
        if !volume.isEmpty {
            lines.append("  volume = {\(esc(volume))},")
        }
        if !pages.isEmpty {
            let range = pages.replacingOccurrences(
                of: "(\\d)\\s*-\\s*(\\d)", with: "$1--$2",
                options: .regularExpression)
            lines.append("  pages = {\(esc(range))},")
        }
        if !publisher.isEmpty, publisher != venue {
            lines.append("  publisher = {\(esc(publisher))},")
        }
        if !doi.isEmpty {
            lines.append("  doi = {\(esc(doi))},")
        }
        if !isbn.isEmpty {
            lines.append("  isbn = {\(esc(isbn))},")
        }
        let arxiv = arxivId.isEmpty
            ? (IdentifierValidator.arxivId(fromDoi: doi) ?? "") : arxivId
        if !arxiv.isEmpty {
            lines.append("  eprint = {\(esc(arxiv))},")
            lines.append("  archivePrefix = {arXiv},")
        }
        if !url.isEmpty {
            lines.append("  url = {\(url)},")
        }
        lines.append("}")
        return lines.joined(separator: "\n")
    }

    /// Short author form for a formatted citation: "Example, A., & Sample, A."
    var shortAuthors: String {
        let shorts = authors.map { author -> String in
            let parts = author.split(separator: ",").map {
                $0.trimmingCharacters(in: .whitespaces)
            }
            guard parts.count >= 2, let initial = parts[1].first else { return author }
            return "\(parts[0]), \(initial)."
        }
        if shorts.count <= 1 { return shorts.first ?? "" }
        return shorts.dropLast().joined(separator: ", ") + ", & " + (shorts.last ?? "")
    }

    var citationText: String {
        // Year 0 means unknown: omit it, never print "(0)".
        var text = ""
        if !shortAuthors.isEmpty { text += "\(shortAuthors) " }
        if year > 0 { text += "(\(year)). " }
        text += "\(title)."
        if !venue.isEmpty { text += " \(venue)." }
        if !doi.isEmpty { text += " https://doi.org/\(doi)" }
        else if !url.isEmpty { text += " \(url)" }
        return text
    }

    var bibliographyText: String {
        // Bibliography entries lead with the first author in full, the way a
        // reference list is alphabetised.
        var text = citationText
        if let first = authors.first, !shortAuthors.isEmpty {
            text = first + String(text.dropFirst(shortAuthors.count))
        }
        return text
    }

    /// Case- and diacritic-folded text search runs against.
    var searchHaystack: String {
        var fields = [title, authorsLine, venue, doi, url, isbn, arxivId,
                      abstractText, type, note] + tags + collections
        if year > 0 { fields.append(String(year)) }
        return fields.joined(separator: " ")
            .folding(options: [.diacriticInsensitive, .caseInsensitive],
                     locale: Locale(identifier: "en_US"))
    }

    /// Tokenised AND match: every whitespace-separated token (space,
    /// tab or newline) must appear somewhere in the folded fields.
    func matches(query: String) -> Bool {
        Paper.matches(haystack: searchHaystack, query: query)
    }

    static func matches(haystack: String, query: String) -> Bool {
        let folded = query.folding(
            options: [.diacriticInsensitive, .caseInsensitive],
            locale: Locale(identifier: "en_US"))
        let tokens = folded.split(whereSeparator: { $0.isWhitespace })
        if tokens.isEmpty { return true }
        return tokens.allSatisfy { haystack.contains($0) }
    }
}

extension Paper {
    enum CodingKeys: String, CodingKey {
        case id, title, authors, year, venue, type, doi, url
        case abstractText, tags, collections, isFavorite
        case readingStatus, priority, note, isTrashed, addedOrder
        case isbn, arxivId, volume, pages, publisher
    }

    /// Tolerant decoding: every key is optional with a default, an
    /// unknown readingStatus falls back to unread, and a field of
    /// the wrong type degrades to its default instead of making the
    /// whole library undecodable. Adding a field in a future build
    /// can therefore never wipe an existing library.
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        func string(_ key: CodingKeys) -> String {
            ((try? container.decodeIfPresent(String.self, forKey: key)) ?? nil) ?? ""
        }
        func strings(_ key: CodingKeys) -> [String] {
            ((try? container.decodeIfPresent([String].self, forKey: key)) ?? nil) ?? []
        }
        func int(_ key: CodingKeys) -> Int {
            if let value = (try? container.decodeIfPresent(Int.self, forKey: key)) ?? nil {
                return value
            }
            if let text = (try? container.decodeIfPresent(String.self, forKey: key)) ?? nil {
                return Int(text) ?? 0
            }
            return 0
        }
        func bool(_ key: CodingKeys) -> Bool {
            ((try? container.decodeIfPresent(Bool.self, forKey: key)) ?? nil) ?? false
        }
        let decodedId = string(.id)
        id = decodedId.isEmpty ? UUID().uuidString : decodedId
        title = string(.title)
        authors = strings(.authors)
        year = int(.year)
        venue = string(.venue)
        let decodedType = string(.type)
        type = decodedType.isEmpty ? "misc" : decodedType
        doi = string(.doi)
        url = string(.url)
        abstractText = string(.abstractText)
        tags = strings(.tags)
        collections = strings(.collections)
        isFavorite = bool(.isFavorite)
        readingStatus = ReadingStatus(rawValue: string(.readingStatus)) ?? .unread
        priority = min(3, max(0, int(.priority)))
        note = string(.note)
        isTrashed = bool(.isTrashed)
        addedOrder = int(.addedOrder)
        isbn = string(.isbn)
        arxivId = string(.arxivId)
        volume = string(.volume)
        pages = string(.pages)
        publisher = string(.publisher)
    }
}

struct SavedSearch: Identifiable, Codable, Equatable {
    var name: String
    var query: String
    /// The seeded "Recent PDFs" search: the most recently added papers.
    var isRecent: Bool
    var id: String { name }
}

extension SavedSearch {
    private enum CodingKeys: String, CodingKey { case name, query, isRecent }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        name = ((try? container.decodeIfPresent(String.self, forKey: .name)) ?? nil) ?? ""
        query = ((try? container.decodeIfPresent(String.self, forKey: .query)) ?? nil) ?? ""
        isRecent = ((try? container.decodeIfPresent(Bool.self, forKey: .isRecent)) ?? nil) ?? false
    }
}

/// What the library list is currently scoped to (sidebar selection).
enum Scope: Equatable {
    case all
    case favorites
    case unfiled
    case trash
    case readingQueue
    case duplicates
    case collection(String)
    case savedSearch(String)
    case feed
    case tag(String)

    var label: String {
        switch self {
        case .all: return "Library"
        case .favorites: return "Favorites"
        case .unfiled: return "Unfiled"
        case .trash: return "Trash"
        case .readingQueue: return "Reading Queue"
        case .duplicates: return "Duplicates"
        case .collection(let name): return name
        case .savedSearch(let name): return name
        case .feed: return "Feeds"
        case .tag(let name): return "#\(name)"
        }
    }
}

enum SortMode: String, CaseIterable {
    case newest
    case oldest
    case yearDesc
    case alpha

    var label: String {
        switch self {
        case .newest: return "Newest"
        case .oldest: return "Oldest"
        case .yearDesc: return "Year ↓"
        case .alpha: return "A–Z"
        }
    }
}

// MARK: - Store

/// Everything persisted on this device, in one Codable file.
/// `library.json` is also the cross-platform backup payload.
struct LibraryData: Codable {
    var papers: [Paper] = []
    var collections: [String] = []
    var savedSearches: [SavedSearch] = []
    var customThemes: [CustomTheme] = []
    /// "midnight" / "parchment" / "ink" / "custom:<name>".
    var selectedTheme: String = "midnight"
}

extension LibraryData {
    private enum CodingKeys: String, CodingKey {
        case papers, collections, savedSearches, customThemes, selectedTheme
    }

    /// Tolerant decoding: a missing key takes its default instead of
    /// failing the whole library (see Paper's decoder).
    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        papers = ((try? container.decodeIfPresent([Paper].self, forKey: .papers)) ?? nil) ?? []
        collections = ((try? container.decodeIfPresent([String].self, forKey: .collections)) ?? nil) ?? []
        savedSearches = ((try? container.decodeIfPresent([SavedSearch].self, forKey: .savedSearches)) ?? nil) ?? []
        customThemes = ((try? container.decodeIfPresent([CustomTheme].self, forKey: .customThemes)) ?? nil) ?? []
        let theme = ((try? container.decodeIfPresent(String.self, forKey: .selectedTheme)) ?? nil) ?? ""
        selectedTheme = theme.isEmpty ? "midnight" : theme
    }
}

final class LibraryStore: ObservableObject {
    @Published var papers: [Paper] = [] { didSet { invalidateCaches() } }
    @Published var collections: [String] = [] { didSet { invalidateCaches() } }
    @Published var savedSearches: [SavedSearch] = [] { didSet { invalidateCaches() } }
    @Published var customThemes: [CustomTheme] = [] { didSet { invalidateCaches() } }
    @Published var selectedTheme: String = "midnight" {
        didSet {
            invalidateCaches()
            if !suppressPersist { persist() }
        }
    }
    /// Set when library.json could not be read: the unreadable file
    /// was preserved aside (never overwritten) and the app started
    /// empty. The UI can show this; nil on a clean load.
    @Published var loadError: String?
    /// Set when the most recent persist failed; cleared on success.
    @Published var persistError: String?
    /// Screenshot routing pins a theme for one launch without
    /// overwriting the user's remembered choice; restore also uses
    /// this so a half-restored state is never persisted (one write
    /// at the end).
    private var suppressPersist = false
    /// True when an undecodable library.json could not be moved
    /// aside: persist() then refuses to touch it at all.
    private var libraryFileBlocked = false

    // Render caches, invalidated by any mutation above so Settings
    // does not rebuild a backup zip / re-fold every abstract on
    // every body evaluation.
    private var cachedBackup: Data?
    private var cachedHaystacks: [String: String] = [:]
    private var cachedDuplicateIds: Set<String>?
    private var cachedTags: [String]?
    private var cachedCollectionNames: [String]?
    private var cachedScopeCounts: [String: Int] = [:]

    private func invalidateCaches() {
        cachedBackup = nil
        cachedHaystacks = [:]
        cachedDuplicateIds = nil
        cachedTags = nil
        cachedCollectionNames = nil
        cachedScopeCounts = [:]
    }

    /// Builtin theme when one is selected (custom themes report Midnight
    /// here; use `palette` / `themeLabel` for display).
    var themeId: ThemeId {
        get { ThemeId(rawValue: selectedTheme) ?? .midnight }
        set { selectedTheme = newValue.rawValue }
    }

    var themeLabel: String {
        if selectedTheme.hasPrefix("custom:") {
            return String(selectedTheme.dropFirst("custom:".count))
        }
        return themeId.label
    }

    var palette: Palette {
        if selectedTheme.hasPrefix("custom:") {
            let name = String(selectedTheme.dropFirst("custom:".count))
            if let custom = customThemes.first(where: { $0.name == name }) {
                return custom.palette
            }
        }
        return themeId.palette
    }

    /// The active palette as a custom-theme record: a new theme
    /// starts as a clone of what is on screen (builtin or custom),
    /// under a fresh unused name.
    func newCustomThemeDraft() -> CustomTheme {
        let base: CustomTheme
        if selectedTheme.hasPrefix("custom:"),
           let active = customThemes.first(where: {
               $0.name == String(selectedTheme.dropFirst("custom:".count))
           }) {
            base = active
        } else {
            base = themeId.themeData
        }
        var name = "Custom theme"
        var suffix = 2
        while customThemes.contains(where: {
            $0.name.lowercased() == name.lowercased()
        }) {
            name = "Custom theme \(suffix)"
            suffix += 1
        }
        return base.cloned(named: name)
    }

    static var libraryFileURL: URL {
        let documents = FileManager.default.urls(
            for: .documentDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        return documents.appendingPathComponent("library.json")
    }

    init() {
        suppressPersist = true
        let fileURL = LibraryStore.libraryFileURL
        if FileManager.default.fileExists(atPath: fileURL.path) {
            if let data = try? Data(contentsOf: fileURL),
               let decoded = try? JSONDecoder().decode(LibraryData.self, from: data),
               LibraryStore.looksLikeLibrary(data) {
                apply(LibraryStore.normalised(decoded))
            } else {
                // Never overwrite an undecodable library: preserve
                // it aside with a timestamped name, surface the
                // error, and only then start (migration below runs
                // only if alpha.8 leftovers were never cleared).
                preserveUnreadableLibrary(at: fileURL)
                migrateFromAlpha8()
            }
        } else {
            migrateFromAlpha8()
        }
        suppressPersist = false
        // Screenshot routing (CI) may pin a theme / load the labelled
        // demo library for one launch; normal launches seed nothing.
        // Demo/doi routing is compiled out of release builds.
        if let forced = DebugRouting.theme {
            suppressPersist = true
            selectedTheme = forced.rawValue
            suppressPersist = false
        }
        if DebugRouting.demo {
            loadExampleLibrary()
        }
    }

    /// A decodable-but-wrong JSON file (e.g. a settings blob) must
    /// not be treated as an empty library and overwritten either:
    /// require a top-level object, and papers (if present) an array.
    private static func looksLikeLibrary(_ data: Data) -> Bool {
        guard let object = try? JSONSerialization.jsonObject(with: data),
              let root = object as? [String: Any] else {
            return false
        }
        if let papers = root["papers"], !(papers is [Any]) { return false }
        return root["papers"] != nil || root["collections"] != nil
            || root["savedSearches"] != nil || root["customThemes"] != nil
            || root["selectedTheme"] != nil
    }

    private func preserveUnreadableLibrary(at fileURL: URL) {
        let stamp = Int(Date().timeIntervalSince1970)
        let asideName = "library.json.corrupt-\(stamp)-"
            + String(UUID().uuidString.prefix(8)).lowercased()
        let asideURL = fileURL.deletingLastPathComponent()
            .appendingPathComponent(asideName)
        do {
            try FileManager.default.moveItem(at: fileURL, to: asideURL)
            loadError = "Your library file could not be read, so nothing "
                + "was overwritten: it was preserved as \(asideName) and "
                + "the app started with an empty library."
        } catch {
            // Could not move it: refuse to persist over it at all.
            libraryFileBlocked = true
            loadError = "Your library file could not be read and could "
                + "not be moved aside, so it was left untouched and "
                + "changes will not be saved until it is dealt with."
        }
    }

    private func apply(_ data: LibraryData) {
        papers = data.papers
        collections = data.collections
        savedSearches = data.savedSearches
        customThemes = data.customThemes
        selectedTheme = data.selectedTheme
    }

    var libraryData: LibraryData {
        LibraryData(papers: papers, collections: collections,
                    savedSearches: savedSearches, customThemes: customThemes,
                    selectedTheme: selectedTheme)
    }

    /// Repair restored/loaded data: duplicate paper ids are
    /// regenerated (ForEach identity), extreme addedOrder values
    /// are renormalised so max+10 can never trap, and collection /
    /// saved-search names are de-duplicated case-insensitively.
    static func normalised(_ data: LibraryData) -> LibraryData {
        var result = data
        var seenIds: Set<String> = []
        for index in result.papers.indices {
            if result.papers[index].id.isEmpty
                || seenIds.contains(result.papers[index].id) {
                result.papers[index].id = UUID().uuidString
            }
            seenIds.insert(result.papers[index].id)
            result.papers[index].priority =
                min(3, max(0, result.papers[index].priority))
        }
        let orders = result.papers.map { $0.addedOrder }
        if let highest = orders.max(), highest > 1_000_000_000
            || (orders.min() ?? 0) < -1_000_000_000 {
            let sorted = result.papers.indices.sorted {
                result.papers[$0].addedOrder < result.papers[$1].addedOrder
            }
            for (rank, index) in sorted.enumerated() {
                result.papers[index].addedOrder = (rank + 1) * 10
            }
        }
        var seenCollections: Set<String> = []
        result.collections = result.collections.filter { name in
            let key = name.trimmingCharacters(in: .whitespaces).lowercased()
            return !key.isEmpty && seenCollections.insert(key).inserted
        }
        var seenSearches: Set<String> = []
        result.savedSearches = result.savedSearches.filter { search in
            let key = search.name.trimmingCharacters(in: .whitespaces).lowercased()
            return !key.isEmpty && seenSearches.insert(key).inserted
        }
        return result
    }

    // MARK: Persist (debounced, off the main thread)

    private let persistQueue = DispatchQueue(label: "scholara.persist")
    private var pendingPersist: DispatchWorkItem?

    /// Schedule a write: mutations coalesce for 300 ms and the
    /// encode+write happens on a background queue. Important
    /// mutations (restore, permanent delete) pass immediate: true.
    func persist(immediate: Bool = false) {
        if libraryFileBlocked {
            persistError = "The unreadable library file was left "
                + "untouched, so changes cannot be saved yet."
            return
        }
        let snapshot = libraryData
        pendingPersist?.cancel()
        if immediate {
            pendingPersist = nil
            persistQueue.sync { writeSnapshot(snapshot) }
            return
        }
        let work = DispatchWorkItem { [weak self] in
            self?.writeSnapshot(snapshot)
        }
        pendingPersist = work
        persistQueue.asyncAfter(deadline: .now() + 0.3, execute: work)
    }

    /// Flush any pending write now (app backgrounding, restore).
    func flushPersist() {
        persist(immediate: true)
    }

    private func writeSnapshot(_ snapshot: LibraryData) {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        do {
            let data = try encoder.encode(snapshot)
            try data.write(to: LibraryStore.libraryFileURL, options: [.atomic])
            DispatchQueue.main.async { [weak self] in
                self?.persistError = nil
            }
        } catch {
            DispatchQueue.main.async { [weak self] in
                self?.persistError = "Could not save the library: "
                    + error.localizedDescription
            }
        }
    }

    /// Alpha.8 kept papers in UserDefaults and seeded examples.
    /// Migrate only papers the user actually added/kept (non-example
    /// ids); collections, saved searches and custom themes migrate
    /// even when no papers survive. The alpha.8 keys are cleared
    /// afterwards so stale papers can never resurrect.
    private func migrateFromAlpha8() {
        let defaults = UserDefaults.standard
        let themeKeys = ["scholara.theme"]
        let paperKeys = ["scholara.papers.v1"]
        let collectionKeys = ["scholara.collections.v1"]
        let searchKeys = ["scholara.savedSearches.v1"]
        let customThemeKeys = ["scholara.customThemes.v1",
                               "scholara.custom_themes",
                               "scholara.customThemes"]
        var migratedTheme: String?
        for key in themeKeys {
            if let theme = defaults.string(forKey: key), !theme.isEmpty {
                migratedTheme = theme
            }
        }
        for key in customThemeKeys {
            if let data = defaults.data(forKey: key),
               let old = try? JSONDecoder().decode([CustomTheme].self, from: data) {
                customThemes = old.filter { $0.isValid }
            } else if let raw = defaults.string(forKey: key),
                      let data = raw.data(using: .utf8),
                      let list = try? JSONSerialization.jsonObject(with: data),
                      let jsonStrings = list as? [String] {
                customThemes = jsonStrings.compactMap {
                    CustomTheme.fromJSON(Data($0.utf8))
                }
            }
        }
        if let migratedTheme = migratedTheme,
           ThemeId(rawValue: migratedTheme) != nil
            || migratedTheme.hasPrefix("custom:") {
            selectedTheme = migratedTheme
        }
        for key in paperKeys {
            if let data = defaults.data(forKey: key),
               let old = try? JSONDecoder().decode([Paper].self, from: data) {
                papers = old.filter { !$0.id.hasPrefix("example-") }
            }
        }
        for key in collectionKeys {
            if let data = defaults.data(forKey: key),
               let old = try? JSONDecoder().decode([String].self, from: data) {
                collections = old
            }
        }
        for key in searchKeys {
            if let data = defaults.data(forKey: key),
               let old = try? JSONDecoder().decode([SavedSearch].self, from: data) {
                savedSearches = old
            }
        }
        let normalised = LibraryStore.normalised(libraryData)
        papers = normalised.papers
        collections = normalised.collections
        savedSearches = normalised.savedSearches
        for key in themeKeys + paperKeys + collectionKeys + searchKeys
            + customThemeKeys {
            defaults.removeObject(forKey: key)
        }
        // suppressPersist is on during init; write the migrated
        // library directly so the cleared defaults are never the
        // only copy. A blocked (unreadable) file is never touched.
        if !libraryFileBlocked {
            let snapshot = libraryData
            persistQueue.sync { writeSnapshot(snapshot) }
        }
    }

    // MARK: Papers

    func paper(id: String?) -> Paper? {
        guard let id = id else { return nil }
        return papers.first(where: { $0.id == id })
    }

    func update(_ paper: Paper) {
        guard let index = papers.firstIndex(where: { $0.id == paper.id }) else { return }
        var updated = paper
        let old = papers[index]
        // A DOI edit must not leave a stale identifier URL behind:
        // if the URL was derived from the old DOI, re-derive it
        // from the new one (or clear it when the DOI is cleared).
        if updated.doi != old.doi {
            let oldDerived = old.doi.isEmpty ? ""
                : IdentifierValidator.storedDoiAndUrl(kind: .doi, value: old.doi).1
            if updated.url == old.url,
               old.url == oldDerived || old.url.isEmpty {
                updated.url = updated.doi.isEmpty ? ""
                    : IdentifierValidator.storedDoiAndUrl(
                        kind: .doi, value: updated.doi).1
            }
            if !updated.doi.isEmpty,
               IdentifierValidator.kind(of: updated.doi) == .doi {
                updated.doi = IdentifierValidator.normalised(updated.doi)
            }
        }
        updated.priority = min(3, max(0, updated.priority))
        papers[index] = updated
        persist()
    }

    /// Next insertion order, clamped so a restored Int.max can
    /// never trap on +10.
    private var nextAddedOrder: Int {
        let highest = papers.map { $0.addedOrder }.max() ?? 0
        return highest > 1_000_000_000 ? highest : highest + 10
    }

    @discardableResult
    func addPaper(title: String, authors: [String], year: Int, venue: String,
                  type: String, doi: String, abstractText: String = "",
                  tags: [String] = [], url: String = "",
                  isbn: String = "", arxivId: String = "",
                  volume: String = "", pages: String = "",
                  publisher: String = "") -> Paper {
        // A valid DOI that is already in the library (live or
        // trashed) returns the existing record instead of creating
        // a second copy — the post-fetch / save-only re-check.
        let cleanDoi = doi.trimmingCharacters(in: .whitespaces)
        if !cleanDoi.isEmpty,
           IdentifierValidator.kind(of: cleanDoi) == .doi,
           let existing = findDuplicate(kind: .doi, value: cleanDoi) {
            return existing
        }
        let paper = Paper(
            id: UUID().uuidString,
            title: title,
            authors: authors,
            year: year,
            venue: venue,
            type: type,
            doi: cleanDoi.isEmpty ? ""
                : IdentifierValidator.normalised(cleanDoi),
            url: url,
            abstractText: abstractText,
            tags: tags,
            collections: [],
            isFavorite: false,
            readingStatus: .unread,
            priority: 0,
            note: "",
            isTrashed: false,
            addedOrder: nextAddedOrder,
            isbn: isbn,
            arxivId: arxivId,
            volume: volume,
            pages: pages,
            publisher: publisher
        )
        papers.append(paper)
        persist()
        return paper
    }

    /// Local create for a recognised identifier with no metadata —
    /// only the explicit offline fallback now. The canonical doi/url
    /// pair is stored so duplicate detection still recognises it.
    /// An identifier already present (even in Trash) returns the
    /// existing record; no second copy is created.
    @discardableResult
    func addByIdentifier(kind: IdentifierKind, value: String) -> Paper {
        if let existing = findDuplicate(kind: kind, value: value) {
            return existing
        }
        let stored = IdentifierValidator.storedDoiAndUrl(kind: kind, value: value)
        return addPaper(
            title: "\(kind.rawValue): \(IdentifierValidator.normalised(value))",
            authors: [], year: 0,
            venue: "",
            type: kind == .isbn ? "book"
                : kind == .arxiv ? "preprint" : "journal-article",
            doi: stored.0, url: stored.1,
            isbn: kind == .isbn
                ? IdentifierValidator.normalised(value) : "",
            arxivId: kind == .arxiv
                ? IdentifierValidator.canonicalArxivId(value) : "")
    }

    /// Insert a fetched record with its real metadata. Re-checks
    /// duplicates against every identifier the record carries
    /// (DOI + arXiv + ISBN + PMID from fields and URL), so a fetch
    /// that raced another add cannot create a second copy; the
    /// existing record is returned instead.
    @discardableResult
    func addFetched(_ fetched: FetchedPaper) -> Paper {
        if let existing = duplicate(ofKeys: IdentifierValidator.keys(
            doi: fetched.doi, url: fetched.url,
            isbn: fetched.isbn, arxivId: fetched.arxivId)) {
            return existing
        }
        return addPaper(title: fetched.title, authors: fetched.authors,
                        year: fetched.year, venue: fetched.venue,
                        type: fetched.type, doi: fetched.doi,
                        abstractText: fetched.abstractText, url: fetched.url,
                        isbn: fetched.isbn, arxivId: fetched.arxivId,
                        volume: fetched.volume, pages: fetched.pages,
                        publisher: fetched.publisher)
    }

    /// The paper already carrying this identifier, if any —
    /// including trashed papers, which block re-adding until they
    /// are restored or deleted forever. Comparison is by the full
    /// normalised key set: doi.org URL vs bare DOI, DOI case,
    /// arXiv DOI vs bare arXiv id, ISBN-10 vs ISBN-13, and a PMID
    /// whose fetched record also carries a DOI all collide.
    func findDuplicate(kind: IdentifierKind, value: String) -> Paper? {
        duplicate(ofKeys: [IdentifierValidator.key(kind: kind, value: value)])
    }

    func duplicate(ofKeys keys: Set<String>) -> Paper? {
        guard !keys.isEmpty else { return nil }
        return papers.first {
            !IdentifierValidator.keys(for: $0).isDisjoint(with: keys)
        }
    }

    /// Every other paper sharing an identifier key with this one.
    func duplicates(of paper: Paper) -> [Paper] {
        let keys = IdentifierValidator.keys(for: paper)
        guard !keys.isEmpty else { return [] }
        return papers.filter {
            $0.id != paper.id
                && !IdentifierValidator.keys(for: $0).isDisjoint(with: keys)
        }
    }

    /// Ids of live papers in a duplicate group (union-find over
    /// shared identifier keys, so A=DOI, B=DOI+PMID, C=PMID group
    /// together). Cached until the next mutation.
    var duplicatePaperIds: Set<String> {
        if let cached = cachedDuplicateIds { return cached }
        let live = papers.filter { !$0.isTrashed }
        var parent: [String: String] = [:]
        func root(_ id: String) -> String {
            var current = id
            while let next = parent[current], next != current {
                current = next
            }
            return current
        }
        var firstByKey: [String: String] = [:]
        for paper in live {
            parent[paper.id] = paper.id
            for key in IdentifierValidator.keys(for: paper) {
                if let other = firstByKey[key] {
                    let a = root(paper.id)
                    let b = root(other)
                    if a != b { parent[a] = b }
                } else {
                    firstByKey[key] = paper.id
                }
            }
        }
        var groups: [String: [String]] = [:]
        for paper in live {
            groups[root(paper.id), default: []].append(paper.id)
        }
        var result: Set<String> = []
        for group in groups.values where group.count > 1 {
            result.formUnion(group)
        }
        cachedDuplicateIds = result
        return result
    }

    // MARK: Delete / trash

    func moveToTrash(ids: [String]) {
        for index in papers.indices where ids.contains(papers[index].id) {
            papers[index].isTrashed = true
        }
        persist()
    }

    func restore(ids: [String]) {
        for index in papers.indices where ids.contains(papers[index].id) {
            papers[index].isTrashed = false
        }
        persist()
    }

    /// Permanently delete rows. There is no undo past this call.
    func deletePermanently(ids: [String]) {
        papers.removeAll { ids.contains($0.id) }
        persist(immediate: true)
    }

    @discardableResult
    func emptyTrash() -> Int {
        let removed = papers.filter { $0.isTrashed }.count
        papers.removeAll { $0.isTrashed }
        persist(immediate: true)
        return removed
    }

    // MARK: Collections / saved searches / themes

    /// Add a collection; false when the name is empty or already
    /// exists (case-insensitive) — never a silent no-op the caller
    /// cannot distinguish from success.
    @discardableResult
    func addCollection(named name: String) -> Bool {
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty,
              !collections.contains(where: {
                  $0.lowercased() == trimmed.lowercased()
              }) else { return false }
        collections.append(trimmed)
        persist()
        return true
    }

    /// Assign a paper's collections (creating names that do not
    /// exist yet). Names are trimmed, empties dropped, duplicates
    /// removed case-insensitively keeping the first spelling.
    func setPaperCollections(id: String, collections newCollections: [String]) {
        guard let index = papers.firstIndex(where: { $0.id == id }) else { return }
        var seen: Set<String> = []
        var cleaned: [String] = []
        for name in newCollections {
            let trimmed = name.trimmingCharacters(in: .whitespaces)
            if !trimmed.isEmpty,
               seen.insert(trimmed.lowercased()).inserted {
                cleaned.append(trimmed)
            }
        }
        for name in cleaned
        where !collections.contains(where: {
            $0.lowercased() == name.lowercased()
        }) {
            collections.append(name)
        }
        papers[index].collections = cleaned
        persist()
    }

    /// Rename a collection everywhere (list + papers). False when
    /// the new name is empty or collides with another collection.
    @discardableResult
    func renameCollection(from oldName: String, to newName: String) -> Bool {
        let trimmed = newName.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty else { return false }
        if trimmed.lowercased() != oldName.lowercased(),
           collections.contains(where: {
               $0.lowercased() == trimmed.lowercased()
           }) {
            return false
        }
        collections = collections.map {
            $0.lowercased() == oldName.lowercased() ? trimmed : $0
        }
        if !collections.contains(where: {
            $0.lowercased() == trimmed.lowercased()
        }) {
            collections.append(trimmed)
        }
        for index in papers.indices {
            papers[index].collections = papers[index].collections.map {
                $0.lowercased() == oldName.lowercased() ? trimmed : $0
            }
        }
        persist()
        return true
    }

    /// Delete a collection name; papers keep existing, unfiled
    /// from it.
    func deleteCollection(name: String) {
        collections.removeAll { $0.lowercased() == name.lowercased() }
        for index in papers.indices {
            papers[index].collections.removeAll {
                $0.lowercased() == name.lowercased()
            }
        }
        persist()
    }

    @discardableResult
    func addSavedSearch(named name: String, query: String) -> Bool {
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        let cleanQuery = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty, !cleanQuery.isEmpty,
              !savedSearches.contains(where: {
                  $0.name.lowercased() == trimmed.lowercased()
              }) else { return false }
        savedSearches.append(SavedSearch(name: trimmed, query: cleanQuery,
                                         isRecent: false))
        persist()
        return true
    }

    /// Rename/re-query a saved search (id is its current name).
    /// False on an empty or colliding name; a non-Recent search
    /// may not be given an empty query (empty means Recent only
    /// for the seeded Recent search).
    @discardableResult
    func renameSavedSearch(id: String, name: String, query: String) -> Bool {
        guard let index = savedSearches.firstIndex(where: { $0.id == id })
        else { return false }
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        let cleanQuery = query.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return false }
        if trimmed.lowercased() != id.lowercased(),
           savedSearches.contains(where: {
               $0.name.lowercased() == trimmed.lowercased()
           }) {
            return false
        }
        if !savedSearches[index].isRecent, cleanQuery.isEmpty {
            return false
        }
        savedSearches[index].name = trimmed
        savedSearches[index].query = savedSearches[index].isRecent
            ? "" : cleanQuery
        persist()
        return true
    }

    func deleteSavedSearch(id: String) {
        savedSearches.removeAll { $0.id == id }
        persist()
    }

    // A rename in the editor is delete(old) + save(new, apply:
    // false) in one tap; remembering the just-deleted selected
    // theme lets the save keep the selection on the new name
    // instead of resetting to Midnight.
    private var deletedSelectedTheme: (name: String, at: Date)?

    /// Save a custom theme, replacing a same-name theme (the UI
    /// confirms overwrites). Builtin names are reserved and
    /// rejected. Returns false when rejected.
    @discardableResult
    func saveCustomTheme(_ theme: CustomTheme, apply: Bool) -> Bool {
        let trimmed = theme.name.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, !CustomTheme.isReservedName(trimmed),
              theme.isValid else { return false }
        var saved = theme
        saved.name = trimmed
        customThemes.removeAll {
            $0.name.lowercased() == trimmed.lowercased()
        }
        customThemes.append(saved)
        if apply {
            selectedTheme = "custom:" + trimmed
            deletedSelectedTheme = nil
        } else if let deleted = deletedSelectedTheme,
                  Date().timeIntervalSince(deleted.at) < 1.0,
                  selectedTheme == ThemeId.midnight.rawValue {
            // Rename of the selected theme: follow it to the new name.
            selectedTheme = "custom:" + trimmed
            deletedSelectedTheme = nil
        } else if selectedTheme.lowercased()
                    == ("custom:" + trimmed).lowercased() {
            selectedTheme = "custom:" + trimmed
        }
        persist()
        return true
    }

    /// Explicit rename: validates the target, keeps the selection
    /// on the renamed theme, and never deletes a different theme.
    @discardableResult
    func renameCustomTheme(from oldName: String, to newName: String) -> Bool {
        let trimmed = newName.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, !CustomTheme.isReservedName(trimmed),
              let index = customThemes.firstIndex(where: {
                  $0.name.lowercased() == oldName.lowercased()
              }) else { return false }
        if trimmed.lowercased() != oldName.lowercased(),
           customThemes.contains(where: {
               $0.name.lowercased() == trimmed.lowercased()
           }) {
            return false
        }
        customThemes[index].name = trimmed
        if selectedTheme.lowercased()
            == ("custom:" + oldName).lowercased() {
            selectedTheme = "custom:" + trimmed
        }
        persist()
        return true
    }

    func customThemeExists(named name: String) -> Bool {
        customThemes.contains {
            $0.name.lowercased()
                == name.trimmingCharacters(in: .whitespaces).lowercased()
        }
    }

    func deleteCustomTheme(named name: String) {
        let wasSelected = selectedTheme.lowercased()
            == ("custom:" + name).lowercased()
        customThemes.removeAll {
            $0.name.lowercased() == name.lowercased()
        }
        if wasSelected {
            deletedSelectedTheme = (name, Date())
            selectedTheme = ThemeId.midnight.rawValue
        }
        persist()
    }

    /// The labelled demo library; returns how many papers were
    /// added. Idempotent: papers already present (even trashed)
    /// are not duplicated or resurrected.
    @discardableResult
    func loadExampleLibrary() -> Int {
        var added = 0
        for paper in Seed.papers where !papers.contains(where: { $0.id == paper.id }) {
            papers.append(paper)
            added += 1
        }
        for name in Seed.collections where !collections.contains(name) {
            collections.append(name)
        }
        for search in Seed.savedSearches
        where !savedSearches.contains(where: { $0.name == search.name }) {
            savedSearches.append(search)
        }
        persist()
        return added
    }

    // MARK: Import (BibTeX / RIS)

    /// Parse + insert BibTeX/RIS text; returns papers added.
    @discardableResult
    func importText(_ text: String) -> Int {
        importTextReporting(text).added
    }

    /// Import with multi-key deduplication (against the library
    /// including Trash, and within the import itself) and a report
    /// of skipped duplicates. The whole batch persists once.
    @discardableResult
    func importTextReporting(_ text: String)
        -> (added: Int, skippedDuplicates: Int) {
        let parsed = ImportParser.parse(text)
        var knownKeys: Set<String> = []
        for paper in papers {
            knownKeys.formUnion(IdentifierValidator.keys(for: paper))
        }
        var knownTitles: Set<String> = []
        for paper in papers {
            knownTitles.insert(LibraryStore.titleKey(
                title: paper.title, authors: paper.authors,
                year: paper.year))
        }
        var added = 0
        var skipped = 0
        for entry in parsed {
            let authors = (entry["authors"] ?? "")
                .split(separator: ";")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
            let year = Int(entry["year"] ?? "") ?? 0
            let keys = IdentifierValidator.keys(
                doi: entry["doi"] ?? "", url: entry["url"] ?? "",
                isbn: entry["isbn"] ?? "", arxivId: entry["eprint"] ?? "")
            let titleKey = LibraryStore.titleKey(
                title: entry["title"] ?? "", authors: authors, year: year)
            // Identifier keys decide when present; a record with no
            // identifier falls back to title+author+year so
            // re-importing the same file does not double it.
            let isDuplicate = !keys.isEmpty
                ? !keys.isDisjoint(with: knownKeys)
                : knownTitles.contains(titleKey)
            if isDuplicate {
                skipped += 1
                continue
            }
            knownKeys.formUnion(keys)
            knownTitles.insert(titleKey)
            papers.append(Paper(
                id: UUID().uuidString,
                title: entry["title"] ?? "",
                authors: authors,
                year: year,
                venue: entry["venue"] ?? "",
                type: entry["type"] ?? "journal-article",
                doi: IdentifierValidator.normalised(entry["doi"] ?? ""),
                url: entry["url"] ?? "",
                abstractText: entry["abstract"] ?? "",
                tags: (entry["tags"] ?? "")
                    .split(separator: ",")
                    .map { $0.trimmingCharacters(in: .whitespaces) }
                    .filter { !$0.isEmpty },
                collections: [],
                isFavorite: false,
                readingStatus: .unread,
                priority: 0,
                note: "",
                isTrashed: false,
                addedOrder: nextAddedOrder,
                isbn: entry["isbn"] ?? "",
                arxivId: entry["eprint"] ?? "",
                volume: entry["volume"] ?? "",
                pages: entry["pages"] ?? "",
                publisher: entry["publisher"] ?? ""
            ))
            added += 1
        }
        if added > 0 { persist() }
        return (added, skipped)
    }

    private static func titleKey(title: String, authors: [String],
                                 year: Int) -> String {
        let folded = title.folding(
            options: [.diacriticInsensitive, .caseInsensitive],
            locale: Locale(identifier: "en_US"))
            .components(separatedBy: CharacterSet.alphanumerics.inverted)
            .filter { !$0.isEmpty }.joined(separator: " ")
        let family = (authors.first ?? "")
            .split(separator: ",").first.map(String.init) ?? ""
        return "\(folded)|\(family.lowercased())|\(year)"
    }

    // MARK: Backup

    /// The single-file backup zip (manifest + library.json +
    /// settings.json). Entries are STORED so Android's zip reader
    /// and this small reader both handle the container; an Android
    /// backup restores here from its library.json entry.
    /// Cached: rebuilt only after a mutation, never per render.
    func backupData() -> Data {
        if let cached = cachedBackup { return cached }
        let manifest = "{\"format\":\"scholara-backup\",\"version\":1,"
            + "\"platform\":\"ios\",\"app_version\":\"\(ScholaraVersion.current)\","
            + "\"created_at_ms\":\(Int(Date().timeIntervalSince1970 * 1000))}"
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        let library = (try? encoder.encode(libraryData)) ?? Data()
        let settings = LibraryStore.settingsJSON(
            selectedTheme: selectedTheme, customThemes: customThemes,
            papers: papers)
        let data = StoredZip.write(entries: [
            ("manifest.json", Data(manifest.utf8)),
            ("library.json", library),
            ("settings.json", settings)
        ])
        cachedBackup = data
        return data
    }

    /// settings.json in BOTH shapes: the flat iOS shape and the
    /// Android nested shape (scholara / scholara-local), so notes,
    /// custom themes, theme choice and the auto-update preference
    /// survive a restore on either platform. Android reads notes
    /// from scholara-local.notes (a JSON string map id -> note)
    /// and custom themes from scholara.custom_themes (a JSON
    /// string list of theme JSON strings).
    private static func settingsJSON(selectedTheme: String,
                                     customThemes: [CustomTheme],
                                     papers: [Paper]) -> Data {
        var notes: [String: String] = [:]
        for paper in papers where !paper.note.isEmpty {
            notes[paper.id] = paper.note
        }
        func jsonString(_ object: Any) -> String {
            guard let data = try? JSONSerialization.data(
                    withJSONObject: object, options: [.sortedKeys]),
                  let text = String(data: data, encoding: .utf8) else {
                return "{}"
            }
            return text
        }
        let object: [String: Any] = [
            "selected_theme": selectedTheme,
            "auto_check_updates": UpdateChecker.autoCheckEnabled,
            "scholara": [
                "theme": selectedTheme,
                "custom_themes": jsonString(
                    customThemes.map { $0.exportJSON() }),
                "auto_check_updates": UpdateChecker.autoCheckEnabled
            ],
            "scholara-local": [
                "notes": jsonString(notes)
            ]
        ]
        return (try? JSONSerialization.data(
            withJSONObject: object, options: [.sortedKeys])) ?? Data()
    }

    /// A validated backup, ready to apply.
    private struct ValidatedBackup {
        var library: LibraryData
        var platform: String
        var settings: [String: Any]?
    }

    /// Full validation before anything is replaced: manifest
    /// format + version parsed (not substring-matched), payload
    /// shape identified and decodable, malformed payloads refused
    /// outright instead of reinterpreted into a mangled library.
    private static func validateBackup(_ data: Data) -> ValidatedBackup? {
        guard let entries = StoredZip.read(data),
              let manifestData = entries["manifest.json"],
              let manifestObject = try? JSONSerialization.jsonObject(
                    with: manifestData),
              let manifest = manifestObject as? [String: Any],
              (manifest["format"] as? String) == "scholara-backup",
              let version = manifest["version"] as? Int, version == 1,
              let libraryData = entries["library.json"],
              let libraryObject = try? JSONSerialization.jsonObject(
                    with: libraryData),
              let root = libraryObject as? [String: Any],
              let rawPapers = root["papers"] as? [Any] else {
            return nil
        }
        // Identify the payload shape by its keys. Android papers
        // carry creators/container_title/...; iOS papers carry
        // authors/venue/... A payload matching neither (or with a
        // non-object paper) is refused, never guessed at.
        let androidKeys: Set<String> = ["creators", "container_title",
            "abstract_text", "item_type", "is_favorite",
            "reading_status", "deleted"]
        let iosKeys: Set<String> = ["authors", "venue", "abstractText",
            "isFavorite", "readingStatus", "isTrashed", "addedOrder"]
        var sawAndroid = false
        var sawIos = false
        for raw in rawPapers {
            guard let paper = raw as? [String: Any] else { return nil }
            if !androidKeys.isDisjoint(with: Set(paper.keys)) {
                sawAndroid = true
            }
            if !iosKeys.isDisjoint(with: Set(paper.keys)) {
                sawIos = true
            }
        }
        if root["saved_searches"] != nil { sawAndroid = true }
        if root["savedSearches"] != nil || root["customThemes"] != nil
            || root["selectedTheme"] != nil {
            sawIos = true
        }
        let library: LibraryData?
        if sawAndroid, !sawIos {
            library = decodeAndroidLibrary(libraryData)
        } else if sawIos || rawPapers.isEmpty {
            library = try? JSONDecoder().decode(LibraryData.self,
                                                from: libraryData)
        } else {
            library = nil
        }
        guard let decoded = library,
              decoded.papers.count == rawPapers.count else {
            return nil
        }
        var settings: [String: Any]?
        if let settingsData = entries["settings.json"],
           let object = try? JSONSerialization.jsonObject(with: settingsData) {
            settings = object as? [String: Any]
        }
        let platform = (manifest["platform"] as? String)
            ?? (entries["library.sqlite"] != nil ? "android" : "ios")
        return ValidatedBackup(
            library: normalised(decoded),
            platform: platform.lowercased() == "android" ? "Android" : "iOS",
            settings: settings)
    }

    /// Validate a picked backup without applying it; returns a
    /// summary with the TRUE paper count (Android backups included),
    /// or nil when it is not a valid Scholara backup.
    func backupSummary(_ data: Data) -> String? {
        guard let backup = LibraryStore.validateBackup(data) else {
            return nil
        }
        return "Backup from \(backup.platform) · "
            + "\(backup.library.papers.count) papers. Restoring replaces "
            + "the library and settings on this device. A safety copy of "
            + "the current state is saved first."
    }

    /// Apply a confirmed restore. A safety copy is written first
    /// and its failure ABORTS the restore; its file name is
    /// returned for the confirmation message. Settings replace
    /// (not merge): themes/notes/auto-update come from the backup.
    /// One persist at the very end — no half-restored state on disk.
    func applyRestore(_ data: Data) -> String? {
        guard let backup = LibraryStore.validateBackup(data) else {
            return nil
        }
        let stamp = Int(Date().timeIntervalSince1970)
        let safetyName = "backup-safety-\(stamp)-"
            + String(UUID().uuidString.prefix(8)).lowercased() + ".zip"
        let safetyURL = LibraryStore.libraryFileURL
            .deletingLastPathComponent().appendingPathComponent(safetyName)
        do {
            try backupData().write(to: safetyURL, options: [.atomic])
        } catch {
            persistError = "Restore stopped: the safety copy could "
                + "not be written (\(error.localizedDescription))."
            return nil
        }

        var restored = backup.library
        suppressPersist = true
        if let settings = backup.settings {
            LibraryStore.applySettings(settings, to: &restored)
        }
        apply(restored)
        suppressPersist = false
        persist(immediate: true)
        pruneSafetyCopies(keep: 3)
        return safetyName
    }

    /// Merge a backup's settings.json (either shape) into the
    /// restored library with replace semantics.
    private static func applySettings(_ settings: [String: Any],
                                      to restored: inout LibraryData) {
        let scholara = settings["scholara"] as? [String: Any] ?? [:]
        let local = settings["scholara-local"] as? [String: Any] ?? [:]

        // Custom themes: replace when the backup carries the key
        // (an explicitly empty list clears existing themes).
        if let raw = scholara["custom_themes"] ?? settings["custom_themes"] {
            var themes: [CustomTheme] = []
            if let text = raw as? String,
               let data = text.data(using: .utf8),
               let list = try? JSONSerialization.jsonObject(with: data),
               let jsonStrings = list as? [String] {
                themes = jsonStrings.compactMap {
                    CustomTheme.fromJSON(Data($0.utf8))
                }
            } else if let list = raw as? [String] {
                themes = list.compactMap {
                    CustomTheme.fromJSON(Data($0.utf8))
                }
            }
            restored.customThemes = themes
        }

        // Theme choice: nested Android key, then flat iOS key.
        if let theme = (scholara["theme"] as? String)
            ?? (settings["selected_theme"] as? String),
           !theme.isEmpty {
            restored.selectedTheme = theme
        }
        // A selected custom theme that the backup does not carry
        // falls back to Midnight rather than dangling.
        if restored.selectedTheme.hasPrefix("custom:") {
            let name = String(restored.selectedTheme.dropFirst("custom:".count))
            if !restored.customThemes.contains(where: { $0.name == name }) {
                restored.selectedTheme = ThemeId.midnight.rawValue
            }
        }

        // Notes from Android's scholara-local.notes (JSON string
        // map, or a plain object): applied by paper id.
        var notes: [String: String] = [:]
        if let text = local["notes"] as? String,
           let data = text.data(using: .utf8),
           let object = try? JSONSerialization.jsonObject(with: data),
           let map = object as? [String: Any] {
            for (id, value) in map {
                if let note = value as? String { notes[id] = note }
            }
        } else if let map = local["notes"] as? [String: Any] {
            for (id, value) in map {
                if let note = value as? String { notes[id] = note }
            }
        }
        if !notes.isEmpty {
            for index in restored.papers.indices {
                if let note = notes[restored.papers[index].id] {
                    restored.papers[index].note = note
                }
            }
        }

        // Auto-update preference transfers cross-platform.
        if let flag = (scholara["auto_check_updates"] as? Bool)
            ?? (settings["auto_check_updates"] as? Bool) {
            UpdateChecker.autoCheckEnabled = flag
        }
    }

    // MARK: Safety copies

    private func safetyCopyURLs() -> [URL] {
        let directory = LibraryStore.libraryFileURL
            .deletingLastPathComponent()
        let names = (try? FileManager.default.contentsOfDirectory(
            atPath: directory.path)) ?? []
        let urls = names
            .filter { $0.hasPrefix("backup-safety-") && $0.hasSuffix(".zip") }
            .map { directory.appendingPathComponent($0) }
        return urls.sorted { a, b in
            let dateA = (try? a.resourceValues(
                forKeys: [.contentModificationDateKey]))?
                .contentModificationDate ?? .distantPast
            let dateB = (try? b.resourceValues(
                forKeys: [.contentModificationDateKey]))?
                .contentModificationDate ?? .distantPast
            return dateA > dateB
        }
    }

    private func pruneSafetyCopies(keep: Int) {
        for url in safetyCopyURLs().dropFirst(keep) {
            try? FileManager.default.removeItem(at: url)
        }
    }

    /// The newest safety copy, if one exists — the in-app way back
    /// from a restore the user regrets.
    func latestSafetyCopyURL() -> URL? {
        safetyCopyURLs().first
    }

    /// Restore the newest safety copy (which itself writes a fresh
    /// safety copy of the current state first).
    func restoreLatestSafetyCopy() throws {
        guard let url = latestSafetyCopyURL() else {
            throw NSError(domain: "Scholara.Restore", code: 1, userInfo: [
                NSLocalizedDescriptionKey: "No safety copy exists yet."
            ])
        }
        let data = try Data(contentsOf: url)
        guard applyRestore(data) != nil else {
            throw NSError(domain: "Scholara.Restore", code: 2, userInfo: [
                NSLocalizedDescriptionKey:
                    "The safety copy could not be restored."
            ])
        }
    }

    /// Android backup payload -> LibraryData (field names differ:
    /// creators/container_title/abstract_text/item_type/is_favorite/
    /// reading_status/deleted, collections as names). Strict: a
    /// paper without a string title refuses the whole payload.
    private static func decodeAndroidLibrary(_ data: Data) -> LibraryData? {
        guard let object = try? JSONSerialization.jsonObject(with: data),
              let root = object as? [String: Any],
              let rawPapers = root["papers"] as? [[String: Any]] else {
            return nil
        }
        var result = LibraryData()
        var order = 10
        for raw in rawPapers {
            guard let title = raw["title"] as? String else { return nil }
            let creators = (raw["creators"] as? String) ?? ""
            var authors = creators.split(separator: ";")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
            if authors.isEmpty,
               let creatorList = raw["creator_list"] as? [[String: Any]] {
                authors = creatorList.compactMap { creator in
                    let family = (creator["family_name"] as? String) ?? ""
                    let given = (creator["given_name"] as? String) ?? ""
                    if family.isEmpty { return nil }
                    return given.isEmpty ? family : "\(family), \(given)"
                }
            }
            let type = ((raw["item_type"] as? String) ?? "journal_article")
                .replacingOccurrences(of: "_", with: "-")
            let year: Int
            if let value = raw["year"] as? Int {
                year = value
            } else if let text = raw["year"] as? String {
                year = Int(text) ?? 0
            } else {
                year = 0
            }
            result.papers.append(Paper(
                id: (raw["id"] as? String) ?? UUID().uuidString,
                title: title,
                authors: authors,
                year: year,
                venue: (raw["container_title"] as? String) ?? "",
                type: type,
                doi: (raw["doi"] as? String) ?? "",
                url: (raw["url"] as? String) ?? "",
                abstractText: (raw["abstract_text"] as? String) ?? "",
                tags: (raw["tags"] as? [String]) ?? [],
                collections: (raw["collections"] as? [String]) ?? [],
                isFavorite: (raw["is_favorite"] as? Bool) ?? false,
                readingStatus: ReadingStatus(
                    rawValue: (raw["reading_status"] as? String) ?? "unread") ?? .unread,
                priority: min(3, max(0, (raw["priority"] as? Int) ?? 0)),
                note: (raw["note"] as? String) ?? "",
                isTrashed: (raw["deleted"] as? Bool) ?? false,
                addedOrder: order,
                isbn: (raw["isbn"] as? String) ?? "",
                arxivId: (raw["arxiv_id"] as? String) ?? "",
                volume: (raw["volume"] as? String) ?? "",
                pages: (raw["pages"] as? String) ?? "",
                publisher: (raw["publisher"] as? String) ?? ""
            ))
            order += 10
        }
        result.collections = (root["collections"] as? [String]) ?? []
        if let searches = root["saved_searches"] as? [[String: Any]] {
            result.savedSearches = searches.compactMap { entry in
                guard let name = entry["name"] as? String,
                      !name.isEmpty else { return nil }
                return SavedSearch(name: name,
                                   query: (entry["query"] as? String) ?? "",
                                   isRecent: (entry["is_recent"] as? Bool) ?? false)
            }
        }
        return result
    }

    // MARK: Scopes

    /// Papers in a scope, before search/sort. Trash is the only scope that
    /// shows trashed papers; every other scope hides them.
    func scopedPapers(_ scope: Scope) -> [Paper] {
        let live = papers.filter { !$0.isTrashed }
        switch scope {
        case .all:
            return live
        case .favorites:
            return live.filter { $0.isFavorite }
        case .unfiled:
            return live.filter { $0.collections.isEmpty }
        case .trash:
            return papers.filter { $0.isTrashed }
        case .readingQueue:
            return live.filter { $0.readingStatus == .unread
                || $0.readingStatus == .reading }
        case .duplicates:
            let ids = duplicatePaperIds
            return live.filter { ids.contains($0.id) }
        case .collection(let name):
            return live.filter { paper in
                paper.collections.contains {
                    $0.lowercased() == name.lowercased()
                }
            }
        case .savedSearch(let name):
            guard let search = savedSearches.first(where: { $0.name == name }) else { return [] }
            // Empty query means "Recent" only for the seeded
            // Recent search; a deliberately saved empty search
            // (legacy data) matches nothing, not the top 3.
            if search.isRecent {
                return Array(live.sorted { $0.addedOrder > $1.addedOrder }.prefix(3))
            }
            if search.query.trimmingCharacters(
                in: .whitespacesAndNewlines).isEmpty {
                return []
            }
            return live.filter { matches($0, query: search.query) }
        case .feed:
            return []
        case .tag(let name):
            return live.filter { paper in
                paper.tags.contains {
                    $0.lowercased() == name.lowercased()
                }
            }
        }
    }

    /// Cached folded haystack per paper (invalidated on mutation),
    /// so search does not re-fold every abstract per render.
    private func matches(_ paper: Paper, query: String) -> Bool {
        if query.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
            return true
        }
        let haystack: String
        if let cached = cachedHaystacks[paper.id] {
            haystack = cached
        } else {
            haystack = paper.searchHaystack
            cachedHaystacks[paper.id] = haystack
        }
        return Paper.matches(haystack: haystack, query: query)
    }

    /// Drawer count for a scope, cached until the next mutation.
    func scopeCount(_ scope: Scope) -> Int {
        let key: String
        switch scope {
        case .all: key = "all"
        case .favorites: key = "favorites"
        case .unfiled: key = "unfiled"
        case .trash: key = "trash"
        case .readingQueue: key = "queue"
        case .duplicates: key = "duplicates"
        case .collection(let name): key = "collection:" + name.lowercased()
        case .savedSearch(let name): key = "search:" + name.lowercased()
        case .feed: key = "feed"
        case .tag(let name): key = "tag:" + name.lowercased()
        }
        if let cached = cachedScopeCounts[key] { return cached }
        let count = scopedPapers(scope).count
        cachedScopeCounts[key] = count
        return count
    }

    func visiblePapers(scope: Scope, query: String, sort: SortMode) -> [Paper] {
        let filtered = scopedPapers(scope).filter { matches($0, query: query) }
        func bySort(_ a: Paper, _ b: Paper) -> Bool {
            switch sort {
            case .newest:
                return a.addedOrder > b.addedOrder
            case .oldest:
                return a.addedOrder < b.addedOrder
            case .yearDesc:
                return a.year != b.year
                    ? a.year > b.year : a.addedOrder > b.addedOrder
            case .alpha:
                return a.title.lowercased() < b.title.lowercased()
            }
        }
        if scope == .readingQueue {
            // Queue order is priority first (1 highest, 0 = unset
            // last), then the chosen sort within a priority.
            func rank(_ paper: Paper) -> Int {
                paper.priority > 0 ? paper.priority : 4
            }
            return filtered.sorted {
                rank($0) != rank($1) ? rank($0) < rank($1) : bySort($0, $1)
            }
        }
        return filtered.sorted(by: bySort)
    }

    /// Drawer tags: de-duplicated case-insensitively (first
    /// spelling wins), so #ML and #ml are one tag with one scope.
    var allTags: [String] {
        if let cached = cachedTags { return cached }
        var seen: Set<String> = []
        var tags: [String] = []
        for paper in papers where !paper.isTrashed {
            for tag in paper.tags
            where seen.insert(tag.lowercased()).inserted {
                tags.append(tag)
            }
        }
        let result = tags.sorted {
            $0.lowercased() < $1.lowercased()
        }
        cachedTags = result
        return result
    }

    var collectionNames: [String] {
        if let cached = cachedCollectionNames { return cached }
        var seen: Set<String> = []
        var names: [String] = []
        for name in collections
        where seen.insert(name.lowercased()).inserted {
            names.append(name)
        }
        for paper in papers where !paper.isTrashed {
            for name in paper.collections
            where seen.insert(name.lowercased()).inserted {
                names.append(name)
            }
        }
        let result = names.sorted {
            $0.lowercased() < $1.lowercased()
        }
        cachedCollectionNames = result
        return result
    }

    /// Papers sharing a tag (case-insensitive), most shared tags
    /// first, then newest; capped so Details stays bounded.
    func relatedPapers(to paper: Paper) -> [Paper] {
        let mine = Set(paper.tags.map { $0.lowercased() })
        guard !mine.isEmpty else { return [] }
        let scored: [(paper: Paper, shared: Int)] = papers.compactMap { other in
            guard other.id != paper.id, !other.isTrashed else { return nil }
            let shared = mine.intersection(
                Set(other.tags.map { $0.lowercased() })).count
            return shared > 0 ? (other, shared) : nil
        }
        return scored.sorted {
            $0.shared != $1.shared
                ? $0.shared > $1.shared
                : $0.paper.addedOrder > $1.paper.addedOrder
        }.prefix(20).map { $0.paper }
    }
}

// MARK: - Example library (fake demo data, loaded only on request)

enum Seed {
    static let collections = ["Thesis", "Reading List"]

    static let savedSearches = [
        SavedSearch(name: "Recent PDFs", query: "", isRecent: true)
    ]

    // Same fake papers as the Android demo library. Every record is
    // invented and labelled as an example; never seeded on first launch.
    static let papers: [Paper] = [
        Paper(
            id: "example-alpha",
            title: "Example Paper Alpha: Getting Started with Scholara",
            authors: ["Example, Ada", "Sample, Alan"],
            year: 2024,
            venue: "Journal of Example Studies",
            type: "journal-article",
            doi: "10.0000/example.alpha",
            abstractText: "A local-first reference manager keeps your library on your own devices first — a local-first library keeps sync optional. Papers, notes and highlights stay readable offline; sync is optional. (Fake example record.)",
            tags: ["methods", "reading"],
            collections: ["Thesis"],
            isFavorite: false,
            readingStatus: .unread,
            priority: 2,
            note: "",
            isTrashed: false,
            addedOrder: 60
        ),
        Paper(
            id: "example-beta",
            title: "Example Paper Beta: Syncing a Library Between Devices",
            authors: ["Placeholder, Grace"],
            year: 2025,
            venue: "Proceedings of the Imaginary Systems Conference",
            type: "conference-paper",
            doi: "10.0000/example.beta",
            abstractText: "An invented walkthrough of folder-based group sync for a local-first library: sync merges notes and highlights between devices without an account or a server in the middle. (Fake example record.)",
            tags: ["reading", "sync"],
            collections: ["Thesis", "Reading List"],
            isFavorite: true,
            readingStatus: .reading,
            priority: 1,
            note: "",
            isTrashed: false,
            addedOrder: 50
        ),
        Paper(
            id: "example-gamma",
            title: "Example Book Gamma: A Field Guide to Personal Libraries",
            authors: ["Mockauthor, Edsger"],
            year: 2023,
            venue: "Example Press",
            type: "book",
            doi: "",
            abstractText: "A made-up book about organising papers: collections, tags and reading queues for a personal library that stays on your own devices. (Fake example record.)",
            tags: ["methods"],
            collections: [],
            isFavorite: false,
            readingStatus: .read,
            priority: 3,
            note: "",
            isTrashed: false,
            addedOrder: 40
        ),
        Paper(
            id: "example-delta",
            title: "Example Paper Delta: Notes on Imaginary Archives",
            authors: ["Mockauthor, Edsger"],
            year: 2022,
            venue: "Journal of Example Studies",
            type: "journal-article",
            doi: "10.0000/example.delta",
            abstractText: "Invented notes on keeping an imaginary archive readable for decades: plain files, stable identifiers and exports that outlive any single app. (Fake example record.)",
            tags: ["reading"],
            collections: [],
            isFavorite: false,
            readingStatus: .reading,
            priority: 2,
            note: "",
            isTrashed: false,
            addedOrder: 30
        ),
        Paper(
            id: "example-epsilon",
            title: "Example Paper Epsilon: Benchmarks Nobody Ran",
            authors: ["Sample, Alan"],
            year: 2026,
            venue: "Example Preprint Server",
            type: "misc",
            doi: "10.0000/example.epsilon",
            abstractText: "A fictional benchmark suite for imaginary reference managers, measuring search speed over libraries that do not exist. (Fake example record.)",
            tags: ["methods", "sync"],
            collections: [],
            isFavorite: false,
            readingStatus: .unread,
            priority: 3,
            note: "",
            isTrashed: false,
            addedOrder: 20
        ),
        Paper(
            id: "example-zeta",
            title: "Example Paper Zeta: Citation Graphs for Beginners",
            authors: ["Placeholder, Grace", "Example, Ada"],
            year: 2021,
            venue: "Proceedings of the Imaginary Systems Conference",
            type: "conference-paper",
            doi: "10.0000/example.zeta",
            abstractText: "An invented introduction to citation graphs: following references forwards and backwards from a paper you already trust. (Fake example record.)",
            tags: ["sync"],
            collections: [],
            isFavorite: false,
            readingStatus: .unread,
            priority: 2,
            note: "",
            isTrashed: false,
            addedOrder: 10
        )
    ]
}

// MARK: - Identifier validation (Add by identifier)

enum IdentifierKind: String {
    case doi = "DOI"
    case arxiv = "arXiv ID"
    case isbn = "ISBN"
    case pmid = "PMID"
}

enum IdentifierValidator {
    /// Recognise a DOI / arXiv ID / ISBN / PMID, or return nil.
    /// Pasted doi.org / arxiv.org / PubMed URLs are normalised first.
    static func kind(of raw: String) -> IdentifierKind? {
        let value = normalised(raw)
        if isDOI(value) { return .doi }
        if isArxiv(value) { return .arxiv }
        if isISBN(value) { return .isbn }
        if isPMID(value) { return .pmid }
        return nil
    }

    /// Strip a pasted URL / prefix, leaving the bare identifier.
    /// Handles schemeless hosts (doi.org/10.…), "arXiv:…",
    /// "PMID 12345678", "ISBN 978-…", URL query/fragment, the
    /// canonical PubMed trailing slash, and citation paste
    /// punctuation ("(doi:10.1000/xyz).").
    static func normalised(_ raw: String) -> String {
        var value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if value.hasPrefix("<"), value.hasSuffix(">"), value.count > 2 {
            value = String(value.dropFirst().dropLast())
                .trimmingCharacters(in: .whitespaces)
        }
        let lower = value.lowercased()
        let urlPrefixes = [
            "https://doi.org/", "http://doi.org/", "doi.org/",
            "https://dx.doi.org/", "http://dx.doi.org/", "dx.doi.org/",
            "https://arxiv.org/abs/", "https://arxiv.org/pdf/",
            "http://arxiv.org/abs/", "http://arxiv.org/pdf/",
            "https://www.arxiv.org/abs/", "https://www.arxiv.org/pdf/",
            "arxiv.org/abs/", "arxiv.org/pdf/",
            "https://pubmed.ncbi.nlm.nih.gov/",
            "http://pubmed.ncbi.nlm.nih.gov/",
            "pubmed.ncbi.nlm.nih.gov/",
            "https://openlibrary.org/isbn/", "openlibrary.org/isbn/"
        ]
        var wasUrl = false
        for prefix in urlPrefixes where lower.hasPrefix(prefix) {
            value = String(value.dropFirst(prefix.count))
            wasUrl = true
            break
        }
        if wasUrl {
            // Query/fragment are URL dressing, not identifier.
            if let cut = value.firstIndex(where: { $0 == "?" || $0 == "#" }) {
                value = String(value[..<cut])
            }
        }
        for prefix in ["doi:", "arxiv:", "isbn:", "pmid:",
                       "isbn ", "pmid ", "arxiv "]
        where value.lowercased().hasPrefix(prefix) {
            value = String(value.dropFirst(prefix.count))
                .trimmingCharacters(in: .whitespaces)
            break
        }
        if value.lowercased().hasSuffix(".pdf") {
            value = String(value.dropLast(4))
        }
        // Trailing citation punctuation, including an unbalanced
        // closing bracket from "(see 10.1000/xyz)".
        while let last = value.last {
            if ".,;:".contains(last) {
                value = String(value.dropLast())
            } else if last == ")" || last == "]" || last == "}" {
                let opener: Character = last == ")" ? "("
                    : last == "]" ? "[" : "{"
                let opens = value.filter { $0 == opener }.count
                let closes = value.filter { $0 == last }.count
                if closes > opens {
                    value = String(value.dropLast())
                } else {
                    break
                }
            } else {
                break
            }
        }
        // Canonical PubMed/arXiv/ISBN URLs end in a slash; a DOI
        // suffix may legitimately end in one, so only strip it
        // when the rest is not DOI-shaped.
        if value.hasSuffix("/"), !value.hasPrefix("10.") {
            value = String(value.dropLast())
        }
        return value.trimmingCharacters(in: .whitespaces)
    }

    /// arXiv id inside a 10.48550/arXiv.<id> DOI, or nil.
    static func arxivId(fromDoi doi: String) -> String? {
        let prefix = "10.48550/arxiv."
        let value = normalised(doi)
        guard value.lowercased().hasPrefix(prefix) else { return nil }
        return String(value.dropFirst(prefix.count))
    }

    /// Bare arXiv id: no "arXiv:" prefix, no version suffix.
    static func canonicalArxivId(_ value: String) -> String {
        var result = normalised(value)
        if result.lowercased().hasPrefix("arxiv:") {
            result = String(result.dropFirst(6))
                .trimmingCharacters(in: .whitespaces)
        }
        if let range = result.range(
            of: "v[0-9]+$", options: .regularExpression) {
            result = String(result[..<range.lowerBound])
        }
        return result
    }

    /// ISBN digits only (X kept, uppercased).
    static func isbnDigits(_ value: String) -> String {
        normalised(value).filter { $0.isNumber || $0 == "X" || $0 == "x" }
            .uppercased()
    }

    /// Canonical ISBN-13 for an ISBN-10 or ISBN-13, so the two
    /// forms of the same book share one duplicate key.
    static func canonicalISBN13(_ value: String) -> String? {
        let digits = isbnDigits(value)
        if digits.count == 13, digits.allSatisfy({ $0.isNumber }) {
            return digits
        }
        if digits.count == 10 {
            let core = "978" + digits.prefix(9)
            var sum = 0
            for (index, character) in core.enumerated() {
                let digit = Int(String(character)) ?? 0
                sum += digit * (index % 2 == 0 ? 1 : 3)
            }
            let check = (10 - sum % 10) % 10
            return core + String(check)
        }
        return nil
    }

    /// ISBN-10 equivalent of a 978-prefixed ISBN-13, or nil.
    static func isbn10(fromISBN13 value: String) -> String? {
        let digits = isbnDigits(value)
        guard digits.count == 13, digits.hasPrefix("978") else { return nil }
        let core = String(digits.dropFirst(3).prefix(9))
        var sum = 0
        for (index, character) in core.enumerated() {
            sum += (10 - index) * (Int(String(character)) ?? 0)
        }
        let check = (11 - sum % 11) % 11
        return core + (check == 10 ? "X" : String(check))
    }

    /// Duplicate-detection key; the arXiv DOI and the bare arXiv
    /// id are the same paper, and ISBN-10/13 share the ISBN-13 key.
    static func key(kind: IdentifierKind, value: String) -> String {
        let bare = normalised(value)
        switch kind {
        case .doi:
            if let arxiv = arxivId(fromDoi: bare) {
                return "arxiv:" + canonicalArxivId(arxiv).lowercased()
            }
            return "doi:" + bare.lowercased()
        case .arxiv:
            return "arxiv:" + canonicalArxivId(bare).lowercased()
        case .isbn:
            return "isbn:" + (canonicalISBN13(bare) ?? isbnDigits(bare))
        case .pmid:
            return "pmid:" + bare.filter { $0.isNumber }
        }
    }

    /// Every duplicate key a record carries: DOI, arXiv (field,
    /// DOI or URL), ISBN (field or URL, canonicalised), and PMID
    /// (URL) — a PubMed record with a DOI matches on both.
    static func keys(doi: String, url: String,
                     isbn: String = "", arxivId: String = "") -> Set<String> {
        var result: Set<String> = []
        let cleanDoi = normalised(doi)
        if isDOI(cleanDoi) {
            result.insert(key(kind: .doi, value: cleanDoi))
            if let arxiv = Self.arxivId(fromDoi: cleanDoi) {
                result.insert(key(kind: .arxiv, value: arxiv))
            }
        }
        if !arxivId.isEmpty, isArxiv(normalised(arxivId)) {
            result.insert(key(kind: .arxiv, value: arxivId))
        }
        if !isbn.isEmpty, canonicalISBN13(isbn) != nil {
            result.insert(key(kind: .isbn, value: isbn))
        }
        let cleanUrl = url.trimmingCharacters(in: .whitespaces)
        if !cleanUrl.isEmpty {
            if let kind = kind(of: cleanUrl) {
                result.insert(key(kind: kind, value: cleanUrl))
            }
            // Identifier embedded in a URL query, e.g.
            // books.google…?vid=ISBN978… or ?isbn=978…
            let lowerUrl = cleanUrl.lowercased()
            for marker in ["isbn=", "isbn:", "vid=isbn"] {
                if let range = lowerUrl.range(of: marker) {
                    let tail = cleanUrl[range.upperBound...]
                        .prefix(while: { $0.isNumber || $0 == "X"
                            || $0 == "x" || $0 == "-" })
                    if canonicalISBN13(String(tail)) != nil {
                        result.insert(key(kind: .isbn, value: String(tail)))
                    }
                }
            }
        }
        return result
    }

    static func keys(for paper: Paper) -> Set<String> {
        keys(doi: paper.doi, url: paper.url,
             isbn: paper.isbn, arxivId: paper.arxivId)
    }

    /// Single key recoverable from a stored record's doi/url pair
    /// (kept for compatibility; duplicate checks use `keys`).
    static func storedKey(doi: String, url: String) -> String? {
        keys(doi: doi, url: url).sorted().first
    }

    /// Canonical stored (doi, url) for an identifier.
    static func storedDoiAndUrl(kind: IdentifierKind,
                                value: String) -> (String, String) {
        let bare = normalised(value)
        switch kind {
        case .doi:
            if let arxiv = arxivId(fromDoi: bare) {
                let id = canonicalArxivId(arxiv)
                return ("10.48550/arXiv.\(id)", "https://arxiv.org/abs/\(id)")
            }
            return (bare, "https://doi.org/\(bare)")
        case .arxiv:
            let id = canonicalArxivId(bare)
            return ("10.48550/arXiv.\(id)", "https://arxiv.org/abs/\(id)")
        case .isbn:
            let isbn = isbnDigits(bare)
            return ("", "https://openlibrary.org/isbn/\(isbn)")
        case .pmid:
            let pmid = bare.filter { $0.isNumber }
            return ("", "https://pubmed.ncbi.nlm.nih.gov/\(pmid)/")
        }
    }

    /// Manual-add DOI validation: the normalised DOI when the text
    /// is a valid DOI (URL/prefix forms accepted), else nil — so
    /// "hello" is never stored as a DOI.
    static func validatedManualDoi(_ raw: String) -> String? {
        let value = normalised(raw)
        return isDOI(value) ? value : nil
    }

    static func isValidDOI(_ raw: String) -> Bool {
        validatedManualDoi(raw) != nil
    }

    private static func isDOI(_ value: String) -> Bool {
        // 10.<registrant 4-9 digits>/<suffix>
        guard value.hasPrefix("10.") else { return false }
        let rest = value.dropFirst(3)
        guard let slash = rest.firstIndex(of: "/") else { return false }
        let registrant = rest[..<slash]
        let suffix = rest[rest.index(after: slash)...]
        return (4...9).contains(registrant.count)
            && registrant.allSatisfy { $0.isNumber }
            && !suffix.isEmpty
            && !suffix.contains(where: { $0.isWhitespace })
    }

    private static func isArxiv(_ value: String) -> Bool {
        var candidate = value
        if candidate.lowercased().hasPrefix("arxiv:") {
            candidate = String(candidate.dropFirst(6))
                .trimmingCharacters(in: .whitespaces)
        }
        // Old style: hep-th/9901001, math.AG/0601001 (optional vN).
        if candidate.range(
            of: "^[a-z][a-z-]*(\\.[A-Z]{2})?/[0-9]{7}(v[0-9]+)?$",
            options: .regularExpression) != nil {
            return true
        }
        // New style: YYMM.NNNN(N) with optional version.
        let core = candidate.range(
            of: "v[0-9]+$", options: .regularExpression)
            .map { String(candidate[..<$0.lowerBound]) } ?? candidate
        let parts = core.split(separator: ".")
        guard parts.count == 2 else { return false }
        let month = Int(parts[0].suffix(2)) ?? 0
        return parts[0].count == 4 && parts[0].allSatisfy { $0.isNumber }
            && (1...12).contains(month)
            && (parts[1].count == 4 || parts[1].count == 5)
            && parts[1].allSatisfy { $0.isNumber }
    }

    private static func isISBN(_ value: String) -> Bool {
        let stripped = value.replacingOccurrences(of: "-", with: "")
            .replacingOccurrences(of: " ", with: "")
            .uppercased()
        if stripped.count == 13 {
            guard stripped.allSatisfy({ $0.isNumber }),
                  stripped.hasPrefix("978") || stripped.hasPrefix("979")
            else { return false }
            var sum = 0
            for (index, character) in stripped.enumerated() {
                sum += (Int(String(character)) ?? 0)
                    * (index % 2 == 0 ? 1 : 3)
            }
            return sum % 10 == 0
        }
        if stripped.count == 10 {
            var sum = 0
            for (index, character) in stripped.enumerated() {
                let digit: Int
                if character == "X", index == 9 {
                    digit = 10
                } else if let value = Int(String(character)) {
                    digit = value
                } else {
                    return false
                }
                sum += (10 - index) * digit
            }
            return sum % 11 == 0
        }
        return false
    }

    private static func isPMID(_ value: String) -> Bool {
        !value.isEmpty && value.count <= 9
            && value.allSatisfy { $0.isNumber }
    }
}

// MARK: - Debug / screenshot routing

/// CI screenshot routing: `SCHOLARA_SCREEN` (empty, drawer, library,
/// details, delete, backup, theme-editor, add, palette, settings),
/// optionally `SCHOLARA_THEME` and `SCHOLARA_DEMO=1`, passed as
/// environment variables (simctl: `SIMCTL_CHILD_SCHOLARA_SCREEN=
/// details`) or as a launch argument (`SCHOLARA_SCREEN=details`).
/// The data-mutating routes (demo seeding, doi fetch) exist only
/// in DEBUG builds; a release build ignores them entirely.
enum DebugRouting {
    static func value(for key: String) -> String? {
        if let env = ProcessInfo.processInfo.environment[key], !env.isEmpty {
            return env
        }
        for argument in ProcessInfo.processInfo.arguments {
            if argument.hasPrefix(key + "=") {
                return String(argument.dropFirst(key.count + 1))
            }
        }
        return nil
    }

    static var screen: String {
        let raw = (value(for: "SCHOLARA_SCREEN") ?? "library").lowercased()
        #if DEBUG
        return raw
        #else
        // The doi route fetches and inserts a real paper: debug only.
        return raw == "doi" ? "library" : raw
        #endif
    }

    static var theme: ThemeId? {
        guard let raw = value(for: "SCHOLARA_THEME")?.lowercased() else { return nil }
        return ThemeId(rawValue: raw)
    }

    /// CI screenshot routing: load the labelled example library.
    /// Debug builds only — release never seeds from the environment.
    static var demo: Bool {
        #if DEBUG
        return value(for: "SCHOLARA_DEMO") == "1"
        #else
        return false
        #endif
    }
}

// MARK: - Zip container (backup)
//
// iOS has no zip library in the standard SDK. The writer emits
// STORED entries (readable by Android's ZipInputStream); the
// reader parses the central directory, so data-descriptor entries
// work, verifies CRC32, refuses duplicate entry names, supports
// DEFLATED entries (a backup re-zipped by a normal tool) through
// the Compression framework, and caps decompressed size at 64 MB
// like Android.

enum StoredZip {
    enum ZipError: Error {
        case tooLarge
        case tooManyEntries
    }

    private static let crcTable: [UInt32] = (0..<256).map { value in
        var crc = UInt32(value)
        for _ in 0..<8 {
            crc = (crc >> 1) ^ (0xEDB88320 & (0 &- (crc & 1)))
        }
        return crc
    }

    static func crc32(_ data: Data) -> UInt32 {
        var crc: UInt32 = 0xFFFFFFFF
        for byte in data {
            crc = crcTable[Int((crc ^ UInt32(byte)) & 0xFF)] ^ (crc >> 8)
        }
        return crc ^ 0xFFFFFFFF
    }

    private static func append16(_ value: UInt16, to data: inout Data) {
        data.append(UInt8(value & 0xFF))
        data.append(UInt8((value >> 8) & 0xFF))
    }

    private static func append32(_ value: UInt32, to data: inout Data) {
        data.append(UInt8(value & 0xFF))
        data.append(UInt8((value >> 8) & 0xFF))
        data.append(UInt8((value >> 16) & 0xFF))
        data.append(UInt8((value >> 24) & 0xFF))
    }

    /// Throwing writer: oversize payloads throw instead of trapping
    /// on a UInt32 conversion.
    static func writeThrowing(entries: [(String, Data)]) throws -> Data {
        guard entries.count <= 0xFFFF else { throw ZipError.tooManyEntries }
        var out = Data()
        var central = Data()
        for (name, payload) in entries {
            let nameData = Data(name.utf8)
            guard nameData.count <= 0xFFFF,
                  let payloadSize = UInt32(exactly: payload.count),
                  let offset = UInt32(exactly: out.count) else {
                throw ZipError.tooLarge
            }
            let crc = crc32(payload)
            // Local file header.
            append32(0x04034B50, to: &out)
            append16(20, to: &out)          // version needed
            append16(0x0800, to: &out)      // UTF-8 names
            append16(0, to: &out)           // stored
            append16(0, to: &out)           // time
            append16(0x21, to: &out)        // date (1980-01-01)
            append32(crc, to: &out)
            append32(payloadSize, to: &out)
            append32(payloadSize, to: &out)
            append16(UInt16(nameData.count), to: &out)
            append16(0, to: &out)           // extra length
            out.append(nameData)
            out.append(payload)
            // Central directory entry.
            append32(0x02014B50, to: &central)
            append16(20, to: &central)      // version made by
            append16(20, to: &central)      // version needed
            append16(0x0800, to: &central)
            append16(0, to: &central)
            append16(0, to: &central)
            append16(0x21, to: &central)
            append32(crc, to: &central)
            append32(payloadSize, to: &central)
            append32(payloadSize, to: &central)
            append16(UInt16(nameData.count), to: &central)
            append16(0, to: &central)       // extra
            append16(0, to: &central)       // comment
            append16(0, to: &central)       // disk
            append16(0, to: &central)       // internal attrs
            append32(0, to: &central)       // external attrs
            append32(offset, to: &central)
            central.append(nameData)
        }
        guard let centralOffset = UInt32(exactly: out.count),
              let centralSize = UInt32(exactly: central.count) else {
            throw ZipError.tooLarge
        }
        out.append(central)
        append32(0x06054B50, to: &out)
        append16(0, to: &out)
        append16(0, to: &out)
        append16(UInt16(entries.count), to: &out)
        append16(UInt16(entries.count), to: &out)
        append32(centralSize, to: &out)
        append32(centralOffset, to: &out)
        append16(0, to: &out)
        return out
    }

    static func write(entries: [(String, Data)]) -> Data {
        (try? writeThrowing(entries: entries)) ?? Data()
    }

    private static let maxDecompressed = 64 * 1024 * 1024

    /// Read a zip via its central directory. Returns nil for
    /// anything malformed, encrypted, duplicated, CRC-mismatched,
    /// or over the 64 MB decompressed cap.
    static func read(_ data: Data) -> [String: Data]? {
        guard data.count <= maxDecompressed, data.count >= 22 else {
            return nil
        }
        let bytes = [UInt8](data)
        func u16(_ offset: Int) -> Int {
            Int(bytes[offset]) | (Int(bytes[offset + 1]) << 8)
        }
        func u32(_ offset: Int) -> Int {
            Int(bytes[offset]) | (Int(bytes[offset + 1]) << 8)
                | (Int(bytes[offset + 2]) << 16)
                | (Int(bytes[offset + 3]) << 24)
        }
        // Find the end-of-central-directory record (scan back over
        // the maximum comment size).
        var eocd: Int?
        let scanStart = max(0, bytes.count - 22 - 0xFFFF)
        var candidate = bytes.count - 22
        while candidate >= scanStart {
            if u32(candidate) == 0x06054B50,
               candidate + 22 + u16(candidate + 20) == bytes.count {
                eocd = candidate
                break
            }
            candidate -= 1
        }
        guard let eocdOffset = eocd else { return nil }
        let entryCount = u16(eocdOffset + 10)
        let centralSize = u32(eocdOffset + 12)
        let centralOffset = u32(eocdOffset + 16)
        guard entryCount > 0, entryCount != 0xFFFF,
              centralOffset + centralSize <= bytes.count else {
            return nil
        }
        var entries: [String: Data] = [:]
        var totalDecompressed = 0
        var offset = centralOffset
        for _ in 0..<entryCount {
            guard offset + 46 <= bytes.count,
                  u32(offset) == 0x02014B50 else { return nil }
            let flags = u16(offset + 8)
            let method = u16(offset + 10)
            let expectedCrc = UInt32(u32(offset + 16))
            let compressedSize = u32(offset + 20)
            let uncompressedSize = u32(offset + 24)
            let nameLength = u16(offset + 28)
            let extraLength = u16(offset + 30)
            let commentLength = u16(offset + 32)
            let localOffset = u32(offset + 42)
            let nameStart = offset + 46
            guard nameStart + nameLength <= bytes.count,
                  flags & 0x1 == 0 else { return nil }  // not encrypted
            let name = String(
                bytes: bytes[nameStart..<(nameStart + nameLength)],
                encoding: .utf8) ?? ""
            guard !name.isEmpty, entries[name] == nil else {
                return nil  // duplicate entry names are refused
            }
            totalDecompressed += uncompressedSize
            guard uncompressedSize <= maxDecompressed,
                  totalDecompressed <= maxDecompressed else { return nil }
            // Local header: name/extra lengths may differ from central.
            guard localOffset + 30 <= bytes.count,
                  u32(localOffset) == 0x04034B50 else { return nil }
            let localNameLength = u16(localOffset + 26)
            let localExtraLength = u16(localOffset + 28)
            let dataStart = localOffset + 30 + localNameLength
                + localExtraLength
            guard dataStart + compressedSize <= bytes.count else {
                return nil
            }
            let payload = Data(
                bytes[dataStart..<(dataStart + compressedSize)])
            let entryData: Data
            switch method {
            case 0:
                guard compressedSize == uncompressedSize else { return nil }
                entryData = payload
            case 8:
                guard let inflated = inflate(
                    payload, expectedSize: uncompressedSize) else {
                    return nil
                }
                entryData = inflated
            default:
                return nil
            }
            guard entryData.count == uncompressedSize,
                  crc32(entryData) == expectedCrc else { return nil }
            entries[name] = entryData
            offset = nameStart + nameLength + extraLength + commentLength
        }
        return entries.isEmpty ? nil : entries
    }

    /// Raw DEFLATE (zip method 8) via the Compression framework,
    /// whose COMPRESSION_ZLIB stream is the raw deflate format.
    private static func inflate(_ data: Data, expectedSize: Int) -> Data? {
        guard expectedSize > 0, expectedSize <= maxDecompressed else {
            return expectedSize == 0 ? Data() : nil
        }
        var output = Data(count: expectedSize)
        let written = output.withUnsafeMutableBytes { destination -> Int in
            data.withUnsafeBytes { source -> Int in
                guard let destinationBase = destination.baseAddress,
                      let sourceBase = source.baseAddress else {
                    return 0
                }
                return compression_decode_buffer(
                    destinationBase.assumingMemoryBound(to: UInt8.self),
                    expectedSize,
                    sourceBase.assumingMemoryBound(to: UInt8.self),
                    data.count, nil, COMPRESSION_ZLIB)
            }
        }
        guard written == expectedSize else { return nil }
        return output
    }
}

// MARK: - BibTeX / RIS import
//
// The same import convenience as Android's MobileLogic.parseImport:
// typical Zotero/BibTeX exports, entries without a title skipped.

enum ImportParser {
    static func parse(_ text: String) -> [[String: String]] {
        let trimmed = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if trimmed.hasPrefix("TY  -") || trimmed.contains("\nTY  -") {
            return parseRis(text)
        }
        return parseBibtex(text)
    }

    private static func clean(_ value: String?) -> String {
        guard let value = value else { return "" }
        return value
            .replacingOccurrences(of: "{", with: "")
            .replacingOccurrences(of: "}", with: "")
            .split(whereSeparator: { $0.isWhitespace })
            .joined(separator: " ")
    }

    private static func firstYear(_ values: [String?]) -> String {
        for value in values {
            guard let value = value else { continue }
            let digits = value.filter { $0.isNumber }
            if digits.count >= 4 {
                return String(digits.prefix(4))
            }
        }
        return ""
    }

    private static func bibtexType(_ type: String) -> String {
        switch type {
        case "article": return "journal-article"
        case "inproceedings", "conference": return "conference-paper"
        case "book", "inbook", "incollection": return "book"
        case "phdthesis", "mastersthesis", "thesis": return "thesis"
        case "techreport", "report": return "report"
        case "online", "misc": return "web-page"
        default: return "journal-article"
        }
    }

    private static func parseBibtex(_ text: String) -> [[String: String]] {
        var papers: [[String: String]] = []
        let chars = Array(text)
        var index = 0
        while index < chars.count {
            guard let at = chars[index...].firstIndex(of: "@") else { break }
            guard let brace = chars[at...].firstIndex(of: "{") else { break }
            let type = String(chars[(at + 1)..<brace])
                .trimmingCharacters(in: .whitespaces).lowercased()
            var depth = 0
            var end: Int? = nil
            for position in brace..<chars.count {
                if chars[position] == "{" { depth += 1 }
                if chars[position] == "}" {
                    depth -= 1
                    if depth == 0 {
                        end = position
                        break
                    }
                }
            }
            guard let entryEnd = end else { break }
            let body = String(chars[(brace + 1)..<entryEnd])
            index = entryEnd + 1
            if ["string", "preamble", "comment"].contains(type) { continue }
            let fields = bibtexFields(body)
            let title = clean(fields["title"])
            if title.isEmpty { continue }
            let venue = [fields["journaltitle"], fields["journal"],
                         fields["booktitle"], fields["publisher"], fields["school"]]
                .compactMap { $0 }.first(where: { !clean($0).isEmpty }) ?? ""
            let keywords = [fields["keywords"], fields["tags"]]
                .compactMap { $0 }.first(where: { !clean($0).isEmpty }) ?? ""
            papers.append([
                "title": title,
                "authors": clean(fields["author"])
                    .replacingOccurrences(of: " and ", with: "; "),
                "year": firstYear([fields["year"], fields["date"]]),
                "venue": clean(venue),
                "doi": clean(fields["doi"]),
                "abstract": clean(fields["abstract"]),
                "tags": clean(keywords).replacingOccurrences(of: ";", with: ","),
                "type": bibtexType(type),
                "isbn": clean(fields["isbn"]),
                "eprint": clean(fields["eprint"]),
                "url": clean(fields["url"]),
                "volume": clean(fields["volume"]),
                "pages": clean(fields["pages"]),
                "publisher": clean(fields["publisher"])
            ])
        }
        return papers
    }

    private static func bibtexFields(_ body: String) -> [String: String] {
        var fields: [String: String] = [:]
        guard let comma = body.firstIndex(of: ",") else { return fields }
        let rest = Array(body[body.index(after: comma)...])
        var i = 0
        while i < rest.count {
            while i < rest.count, rest[i].isWhitespace || rest[i] == "," {
                i += 1
            }
            guard let equals = rest[i...].firstIndex(of: "=") else { break }
            let name = String(rest[i..<equals])
                .trimmingCharacters(in: .whitespaces).lowercased()
            i = equals + 1
            while i < rest.count, rest[i].isWhitespace { i += 1 }
            var value = ""
            if i < rest.count, rest[i] == "{" {
                var depth = 0
                var end: Int? = nil
                for position in i..<rest.count {
                    if rest[position] == "{" { depth += 1 }
                    if rest[position] == "}" {
                        depth -= 1
                        if depth == 0 {
                            end = position
                            break
                        }
                    }
                }
                guard let valueEnd = end else { break }
                value = String(rest[(i + 1)..<valueEnd])
                i = valueEnd + 1
            } else if i < rest.count, rest[i] == "\"" {
                guard let end = rest[(i + 1)...].firstIndex(of: "\"") else { break }
                value = String(rest[(i + 1)..<end])
                i = end + 1
            } else {
                let end = rest[i...].firstIndex(of: ",") ?? rest.count
                value = String(rest[i..<end]).trimmingCharacters(in: .whitespaces)
                i = end
            }
            if !name.isEmpty {
                fields[name] = value
            }
        }
        return fields
    }

    private static func risType(_ type: String) -> String {
        switch type.uppercased() {
        case "JOUR": return "journal-article"
        case "CONF", "CPAPER": return "conference-paper"
        case "BOOK", "CHAP": return "book"
        case "THES": return "thesis"
        case "RPRT": return "report"
        default: return "journal-article"
        }
    }

    private static func parseRis(_ text: String) -> [[String: String]] {
        var papers: [[String: String]] = []
        var paper: [String: String]? = nil
        var authors: [String] = []
        var tags: [String] = []
        for line in text.split(separator: "\n", omittingEmptySubsequences: false) {
            let raw = String(line)
            guard raw.count >= 6 else { continue }
            let chars = Array(raw)
            guard chars[2] == " ", chars[3] == " ", chars[4] == "-" else { continue }
            let tag = String(chars[0..<2])
            let value = String(chars[6...]).trimmingCharacters(in: .whitespaces)
            if tag == "TY" {
                paper = ["type": risType(value)]
                authors = []
                tags = []
            } else if tag == "ER" {
                if var finished = paper, !clean(finished["title"]).isEmpty {
                    finished["authors"] = authors.joined(separator: "; ")
                    finished["tags"] = tags.joined(separator: ", ")
                    papers.append(finished)
                }
                paper = nil
            } else if paper != nil {
                switch tag {
                case "TI", "T1": paper?["title"] = value
                case "AU", "A1": authors.append(value)
                case "PY", "Y1": paper?["year"] = firstYear([value])
                case "JO", "JF", "T2":
                    if paper?["venue"] == nil { paper?["venue"] = value }
                case "DO": paper?["doi"] = value
                case "AB", "N2": paper?["abstract"] = value
                case "KW": tags.append(value)
                case "SN": paper?["isbn"] = value
                case "UR": paper?["url"] = value
                case "VL": paper?["volume"] = value
                case "SP": paper?["pages"] = value
                case "EP":
                    if let start = paper?["pages"], !start.isEmpty {
                        paper?["pages"] = "\(start)-\(value)"
                    } else {
                        paper?["pages"] = value
                    }
                case "PB": paper?["publisher"] = value
                default: break
                }
            }
        }
        return papers
    }
}
