import Foundation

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
        default: return "misc"
        }
    }

    /// Citation key like the desktop's: first author family + year + first
    /// distinctive title word ("example2024alpha").
    var citationKey: String {
        let family = (authors.first ?? "anon")
            .split(separator: ",").first.map(String.init) ?? "anon"
        let words = title.lowercased()
            .components(separatedBy: CharacterSet.alphanumerics.inverted)
            .filter { !$0.isEmpty }
        let stop: Set<String> = ["example", "paper", "book", "the", "a", "an", "of", "on", "for"]
        let distinctive = words.first(where: { !stop.contains($0) }) ?? "item"
        let cleanFamily = family.lowercased().filter { $0.isLetter }
        return "\(cleanFamily)\(year)\(distinctive)"
    }

    var biblatex: String {
        var lines: [String] = []
        lines.append("@\(bibType){\(citationKey),")
        if !authors.isEmpty {
            lines.append("  author = {\(authors.joined(separator: " and "))},")
        }
        lines.append("  title = {\(title)},")
        if !venue.isEmpty {
            let field = bibType == "article" ? "journaltitle" : (bibType == "book" ? "publisher" : "booktitle")
            lines.append("  \(field) = {\(venue)},")
        }
        lines.append("  year = {\(year)},")
        if !doi.isEmpty {
            lines.append("  doi = {\(doi)},")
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
        var text = "\(shortAuthors) (\(year)). \(title)."
        if !venue.isEmpty { text += " \(venue)." }
        if !doi.isEmpty { text += " https://doi.org/\(doi)" }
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

    func matches(query: String) -> Bool {
        let needle = query.trimmingCharacters(in: .whitespaces).lowercased()
        if needle.isEmpty { return true }
        let haystack = ([title, authorsLine, venue, doi, abstractText, type]
            + tags).joined(separator: " ").lowercased()
        return needle.split(separator: " ").allSatisfy { haystack.contains($0) }
    }
}

extension Paper {
    enum CodingKeys: String, CodingKey {
        case id, title, authors, year, venue, type, doi, url
        case abstractText, tags, collections, isFavorite
        case readingStatus, priority, note, isTrashed, addedOrder
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        id = try container.decode(String.self, forKey: .id)
        title = try container.decode(String.self, forKey: .title)
        authors = try container.decode([String].self, forKey: .authors)
        year = try container.decode(Int.self, forKey: .year)
        venue = try container.decode(String.self, forKey: .venue)
        type = try container.decode(String.self, forKey: .type)
        doi = try container.decode(String.self, forKey: .doi)
        url = try container.decodeIfPresent(String.self, forKey: .url) ?? ""
        abstractText = try container.decode(String.self, forKey: .abstractText)
        tags = try container.decode([String].self, forKey: .tags)
        collections = try container.decode([String].self, forKey: .collections)
        isFavorite = try container.decode(Bool.self, forKey: .isFavorite)
        readingStatus = try container.decode(ReadingStatus.self,
                                             forKey: .readingStatus)
        priority = try container.decode(Int.self, forKey: .priority)
        note = try container.decode(String.self, forKey: .note)
        isTrashed = try container.decode(Bool.self, forKey: .isTrashed)
        addedOrder = try container.decode(Int.self, forKey: .addedOrder)
    }
}

struct SavedSearch: Identifiable, Codable, Equatable {
    var name: String
    var query: String
    /// The seeded "Recent PDFs" search: the most recently added papers.
    var isRecent: Bool
    var id: String { name }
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

final class LibraryStore: ObservableObject {
    @Published var papers: [Paper] = []
    @Published var collections: [String] = []
    @Published var savedSearches: [SavedSearch] = []
    @Published var customThemes: [CustomTheme] = []
    @Published var selectedTheme: String = "midnight" {
        didSet { if !suppressPersist { persist() } }
    }
    /// Screenshot routing pins a theme for one launch without
    /// overwriting the user's remembered choice.
    private var suppressPersist = false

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

    static var libraryFileURL: URL {
        let documents = FileManager.default.urls(
            for: .documentDirectory, in: .userDomainMask).first
            ?? FileManager.default.temporaryDirectory
        return documents.appendingPathComponent("library.json")
    }

    init() {
        if let data = try? Data(contentsOf: LibraryStore.libraryFileURL),
           let decoded = try? JSONDecoder().decode(LibraryData.self, from: data) {
            apply(decoded)
        } else {
            migrateFromAlpha8()
        }
        // Screenshot routing (CI) may pin a theme / load the labelled
        // demo library for one launch; normal launches seed nothing.
        if let forced = DebugRouting.theme {
            suppressPersist = true
            selectedTheme = forced.rawValue
            suppressPersist = false
        }
        if DebugRouting.demo {
            loadExampleLibrary()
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

    func persist() {
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        if let data = try? encoder.encode(libraryData) {
            try? data.write(to: LibraryStore.libraryFileURL, options: [.atomic])
        }
    }

    /// Alpha.8 kept papers in UserDefaults and seeded examples. Migrate
    /// only papers the user actually added/kept (non-example ids); the
    /// example library does not carry over — v3 starts empty.
    private func migrateFromAlpha8() {
        let defaults = UserDefaults.standard
        if let theme = defaults.string(forKey: "scholara.theme"),
           ThemeId(rawValue: theme) != nil {
            selectedTheme = theme
        }
        if let data = defaults.data(forKey: "scholara.papers.v1"),
           let old = try? JSONDecoder().decode([Paper].self, from: data) {
            papers = old.filter { !$0.id.hasPrefix("example-") }
        }
        if !papers.isEmpty {
            if let data = defaults.data(forKey: "scholara.collections.v1"),
               let old = try? JSONDecoder().decode([String].self, from: data) {
                collections = old
            }
            if let data = defaults.data(forKey: "scholara.savedSearches.v1"),
               let old = try? JSONDecoder().decode([SavedSearch].self, from: data) {
                savedSearches = old
            }
        }
        persist()
    }

    // MARK: Papers

    func paper(id: String?) -> Paper? {
        guard let id = id else { return nil }
        return papers.first(where: { $0.id == id })
    }

    func update(_ paper: Paper) {
        guard let index = papers.firstIndex(where: { $0.id == paper.id }) else { return }
        papers[index] = paper
        persist()
    }

    @discardableResult
    func addPaper(title: String, authors: [String], year: Int, venue: String,
                  type: String, doi: String, abstractText: String = "",
                  tags: [String] = [], url: String = "") -> Paper {
        let nextOrder = (papers.map { $0.addedOrder }.max() ?? 0) + 10
        let paper = Paper(
            id: UUID().uuidString,
            title: title,
            authors: authors,
            year: year,
            venue: venue,
            type: type,
            doi: doi,
            url: url,
            abstractText: abstractText,
            tags: tags,
            collections: [],
            isFavorite: false,
            readingStatus: .unread,
            priority: 2,
            note: "",
            isTrashed: false,
            addedOrder: nextOrder
        )
        papers.append(paper)
        persist()
        return paper
    }

    /// Local create for a recognised identifier with no metadata —
    /// only the explicit offline fallback now. The canonical doi/url
    /// pair is stored so duplicate detection still recognises it.
    @discardableResult
    func addByIdentifier(kind: IdentifierKind, value: String) -> Paper {
        let stored = IdentifierValidator.storedDoiAndUrl(kind: kind, value: value)
        return addPaper(
            title: "\(kind.rawValue): \(value)", authors: [], year: 0,
            venue: "",
            type: kind == .isbn ? "book"
                : kind == .arxiv ? "preprint" : "journal-article",
            doi: stored.0, url: stored.1)
    }

    /// Insert a fetched record with its real metadata.
    @discardableResult
    func addFetched(_ fetched: FetchedPaper) -> Paper {
        addPaper(title: fetched.title, authors: fetched.authors,
                 year: fetched.year, venue: fetched.venue,
                 type: fetched.type, doi: fetched.doi,
                 abstractText: fetched.abstractText, url: fetched.url)
    }

    /// The live paper already carrying this identifier, if any.
    /// Comparison is by normalised key: doi.org URL vs bare DOI,
    /// DOI case, and arXiv DOI vs bare arXiv id all collide.
    func findDuplicate(kind: IdentifierKind, value: String) -> Paper? {
        let key = IdentifierValidator.key(kind: kind, value: value)
        return papers.first {
            !$0.isTrashed
                && IdentifierValidator.storedKey(doi: $0.doi, url: $0.url) == key
        }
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
        persist()
    }

    @discardableResult
    func emptyTrash() -> Int {
        let removed = papers.filter { $0.isTrashed }.count
        papers.removeAll { $0.isTrashed }
        persist()
        return removed
    }

    // MARK: Collections / saved searches / themes

    func addCollection(named name: String) {
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty, !collections.contains(trimmed) else { return }
        collections.append(trimmed)
        persist()
    }

    func addSavedSearch(named name: String, query: String) {
        let trimmed = name.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty,
              !savedSearches.contains(where: { $0.name == trimmed }) else { return }
        savedSearches.append(SavedSearch(name: trimmed, query: query, isRecent: false))
        persist()
    }

    func saveCustomTheme(_ theme: CustomTheme, apply: Bool) {
        customThemes.removeAll { $0.name == theme.name }
        customThemes.append(theme)
        if apply {
            selectedTheme = "custom:" + theme.name
        }
        persist()
    }

    func deleteCustomTheme(named name: String) {
        customThemes.removeAll { $0.name == name }
        if selectedTheme == "custom:" + name {
            selectedTheme = ThemeId.midnight.rawValue
        }
        persist()
    }

    /// The labelled demo library; returns how many papers were added.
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
        let parsed = ImportParser.parse(text)
        for entry in parsed {
            _ = addPaper(
                title: entry["title"] ?? "",
                authors: (entry["authors"] ?? "")
                    .split(separator: ";")
                    .map { $0.trimmingCharacters(in: .whitespaces) }
                    .filter { !$0.isEmpty },
                year: Int(entry["year"] ?? "") ?? 0,
                venue: entry["venue"] ?? "",
                type: entry["type"] ?? "journal-article",
                doi: entry["doi"] ?? "",
                abstractText: entry["abstract"] ?? "",
                tags: (entry["tags"] ?? "")
                    .split(separator: ",")
                    .map { $0.trimmingCharacters(in: .whitespaces) }
                    .filter { !$0.isEmpty }
            )
        }
        return parsed.count
    }

    // MARK: Backup

    /// The single-file backup zip (manifest + library.json +
    /// settings.json). Entries are STORED so Android's zip reader and
    /// this small reader both handle the container; an Android backup
    /// restores here from its library.json entry.
    func backupData() -> Data {
        let manifest = "{\"format\":\"scholara-backup\",\"version\":1,"
            + "\"platform\":\"ios\",\"app_version\":\"\(ScholaraVersion.current)\","
            + "\"created_at_ms\":\(Int(Date().timeIntervalSince1970 * 1000))}"
        let encoder = JSONEncoder()
        encoder.outputFormatting = [.sortedKeys]
        let library = (try? encoder.encode(libraryData)) ?? Data()
        let settingsObject: [String: String] = ["selected_theme": selectedTheme]
        let settings = (try? encoder.encode(settingsObject)) ?? Data()
        return StoredZip.write(entries: [
            ("manifest.json", Data(manifest.utf8)),
            ("library.json", library),
            ("settings.json", settings)
        ])
    }

    /// Validate a picked backup without applying it; returns a summary
    /// for the confirmation, or nil when it is not a Scholara backup.
    func backupSummary(_ data: Data) -> String? {
        guard let entries = StoredZip.read(data),
              let manifest = entries["manifest.json"],
              let manifestText = String(data: manifest, encoding: .utf8),
              manifestText.contains("\"scholara-backup\""),
              entries["library.json"] != nil else {
            return nil
        }
        var count = 0
        if let library = entries["library.json"],
           let decoded = try? JSONDecoder().decode(LibraryData.self, from: library) {
            count = decoded.papers.count
        }
        let platform = entries["library.sqlite"] != nil ? "Android" : "iOS"
        return "Backup from \(platform) · \(count) papers. Restoring replaces "
            + "the library and settings on this device. A safety copy of "
            + "the current state is saved first."
    }

    /// Apply a confirmed restore. A safety copy is written first; its
    /// file name is returned for the confirmation message.
    func applyRestore(_ data: Data) -> String? {
        guard let entries = StoredZip.read(data),
              let library = entries["library.json"] else {
            return nil
        }
        // Android library.json shape: {"papers":[...],...} with Android
        // field names; iOS shape is LibraryData directly.
        let restored: LibraryData?
        if let decoded = try? JSONDecoder().decode(LibraryData.self, from: library) {
            restored = decoded
        } else {
            restored = LibraryStore.decodeAndroidLibrary(library)
        }
        guard let restored = restored else { return nil }

        let stamp = Int(Date().timeIntervalSince1970)
        let safetyName = "backup-safety-\(stamp).zip"
        let safetyURL = LibraryStore.libraryFileURL
            .deletingLastPathComponent().appendingPathComponent(safetyName)
        try? backupData().write(to: safetyURL, options: [.atomic])

        apply(restored)
        // Android backups carry settings (theme choice + custom themes)
        // in settings.json rather than library.json; honour them.
        if let settings = entries["settings.json"],
           let object = try? JSONSerialization.jsonObject(with: settings),
           let root = object as? [String: Any],
           let prefs = root["scholara"] as? [String: Any] {
            if let rawThemes = prefs["custom_themes"] as? String,
               let data = rawThemes.data(using: .utf8),
               let list = try? JSONSerialization.jsonObject(with: data),
               let jsonStrings = list as? [String] {
                customThemes = jsonStrings.compactMap {
                    CustomTheme.fromJSON(Data($0.utf8))
                }
            }
            if let theme = prefs["theme"] as? String {
                selectedTheme = theme
            }
        }
        persist()
        return safetyName
    }

    /// Android backup payload -> LibraryData (field names differ:
    /// creators/container_title/abstract_text/item_type/is_favorite/
    /// reading_status/deleted, collections as names).
    private static func decodeAndroidLibrary(_ data: Data) -> LibraryData? {
        guard let object = try? JSONSerialization.jsonObject(with: data),
              let root = object as? [String: Any],
              let rawPapers = root["papers"] as? [[String: Any]] else {
            return nil
        }
        var result = LibraryData()
        var order = 10
        for raw in rawPapers {
            let creators = (raw["creators"] as? String) ?? ""
            let authors = creators.split(separator: ";")
                .map { $0.trimmingCharacters(in: .whitespaces) }
                .filter { !$0.isEmpty }
            let type = ((raw["item_type"] as? String) ?? "journal_article")
                .replacingOccurrences(of: "_", with: "-")
            result.papers.append(Paper(
                id: (raw["id"] as? String) ?? UUID().uuidString,
                title: (raw["title"] as? String) ?? "",
                authors: authors,
                year: (raw["year"] as? Int) ?? 0,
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
                priority: (raw["priority"] as? Int) ?? 0,
                note: "",
                isTrashed: (raw["deleted"] as? Bool) ?? false,
                addedOrder: order
            ))
            order += 10
        }
        result.collections = (root["collections"] as? [String]) ?? []
        if let searches = root["saved_searches"] as? [[String: Any]] {
            result.savedSearches = searches.compactMap { entry in
                guard let name = entry["name"] as? String else { return nil }
                return SavedSearch(name: name,
                                   query: (entry["query"] as? String) ?? "",
                                   isRecent: false)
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
            var seen: [String: Int] = [:]
            for paper in live where !paper.doi.isEmpty {
                seen[paper.doi.lowercased(), default: 0] += 1
            }
            return live.filter { !$0.doi.isEmpty && (seen[$0.doi.lowercased()] ?? 0) > 1 }
        case .collection(let name):
            return live.filter { $0.collections.contains(name) }
        case .savedSearch(let name):
            guard let search = savedSearches.first(where: { $0.name == name }) else { return [] }
            if search.isRecent || search.query.isEmpty {
                return Array(live.sorted { $0.addedOrder > $1.addedOrder }.prefix(3))
            }
            return live.filter { $0.matches(query: search.query) }
        case .feed:
            return []
        case .tag(let name):
            return live.filter { $0.tags.contains(name) }
        }
    }

    func visiblePapers(scope: Scope, query: String, sort: SortMode) -> [Paper] {
        let filtered = scopedPapers(scope).filter { $0.matches(query: query) }
        switch sort {
        case .newest:
            return filtered.sorted { $0.addedOrder > $1.addedOrder }
        case .oldest:
            return filtered.sorted { $0.addedOrder < $1.addedOrder }
        case .yearDesc:
            return filtered.sorted {
                $0.year != $1.year ? $0.year > $1.year : $0.addedOrder > $1.addedOrder
            }
        case .alpha:
            return filtered.sorted {
                $0.title.lowercased() < $1.title.lowercased()
            }
        }
    }

    var allTags: [String] {
        var tags: [String] = []
        for paper in papers where !paper.isTrashed {
            for tag in paper.tags where !tags.contains(tag) {
                tags.append(tag)
            }
        }
        return tags.sorted()
    }

    var collectionNames: [String] {
        var names = collections
        for paper in papers where !paper.isTrashed {
            for name in paper.collections where !names.contains(name) {
                names.append(name)
            }
        }
        return names.sorted()
    }

    func relatedPapers(to paper: Paper) -> [Paper] {
        papers.filter { other in
            other.id != paper.id && !other.isTrashed
                && !Set(other.tags).isDisjoint(with: Set(paper.tags))
        }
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
            isFavorite: false,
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
    static func normalised(_ raw: String) -> String {
        var value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        let prefixes = [
            "https://doi.org/", "http://doi.org/",
            "https://dx.doi.org/", "http://dx.doi.org/",
            "https://arxiv.org/abs/", "https://arxiv.org/pdf/",
            "http://arxiv.org/abs/", "http://arxiv.org/pdf/",
            "https://www.arxiv.org/abs/", "https://www.arxiv.org/pdf/",
            "https://pubmed.ncbi.nlm.nih.gov/",
            "http://pubmed.ncbi.nlm.nih.gov/"
        ]
        for prefix in prefixes where value.lowercased().hasPrefix(prefix) {
            value = String(value.dropFirst(prefix.count))
            break
        }
        for prefix in ["doi:", "isbn:", "pmid:"]
        where value.lowercased().hasPrefix(prefix) {
            value = String(value.dropFirst(prefix.count))
                .trimmingCharacters(in: .whitespaces)
            break
        }
        if value.lowercased().hasSuffix(".pdf") {
            value = String(value.dropLast(4))
        }
        while let last = value.last, ".,;".contains(last) {
            value = String(value.dropLast())
        }
        return value.trimmingCharacters(in: .whitespaces)
    }

    /// arXiv id inside a 10.48550/arXiv.<id> DOI, or nil.
    static func arxivId(fromDoi doi: String) -> String? {
        let prefix = "10.48550/arxiv."
        let value = doi.trimmingCharacters(in: .whitespaces)
        guard value.lowercased().hasPrefix(prefix) else { return nil }
        return String(value.dropFirst(prefix.count))
    }

    /// Bare arXiv id: no "arXiv:" prefix, no version suffix.
    static func canonicalArxivId(_ value: String) -> String {
        var result = normalised(value)
        if result.lowercased().hasPrefix("arxiv:") {
            result = String(result.dropFirst(6))
        }
        if let range = result.range(
            of: "v[0-9]+$", options: .regularExpression) {
            result = String(result[..<range.lowerBound])
        }
        return result
    }

    /// Duplicate-detection key; the arXiv DOI and the bare arXiv id
    /// are the same paper and map to one key. Mirrors Android.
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
            return "isbn:" + bare.filter { $0.isNumber || $0 == "X" || $0 == "x" }
                .uppercased()
        case .pmid:
            return "pmid:" + bare.filter { $0.isNumber }
        }
    }

    /// Key recoverable from a stored record's doi/url pair.
    static func storedKey(doi: String, url: String) -> String? {
        if !doi.trimmingCharacters(in: .whitespaces).isEmpty {
            return key(kind: .doi, value: doi)
        }
        let value = url.trimmingCharacters(in: .whitespaces)
        if let range = value.range(of: "arxiv.org/abs/") {
            let id = value[range.upperBound...]
                .split(whereSeparator: { "/?#".contains($0) }).first
                .map(String.init) ?? ""
            return key(kind: .arxiv, value: id)
        }
        if let range = value.range(of: "openlibrary.org/isbn/") {
            let isbn = value[range.upperBound...]
                .split(whereSeparator: { "/?#".contains($0) }).first
                .map(String.init) ?? ""
            return key(kind: .isbn, value: isbn)
        }
        if let range = value.range(of: "pubmed.ncbi.nlm.nih.gov/") {
            let pmid = value[range.upperBound...]
                .split(whereSeparator: { "/?#".contains($0) }).first
                .map(String.init) ?? ""
            return key(kind: .pmid, value: pmid)
        }
        return nil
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
            let isbn = bare.filter { $0.isNumber || $0 == "X" || $0 == "x" }
            return ("", "https://openlibrary.org/isbn/\(isbn)")
        case .pmid:
            let pmid = bare.filter { $0.isNumber }
            return ("", "https://pubmed.ncbi.nlm.nih.gov/\(pmid)/")
        }
    }

    private static func isDOI(_ value: String) -> Bool {
        // 10.<registrant>/<suffix>
        guard value.hasPrefix("10.") else { return false }
        let rest = value.dropFirst(3)
        guard let slash = rest.firstIndex(of: "/") else { return false }
        let registrant = rest[..<slash]
        let suffix = rest[rest.index(after: slash)...]
        return registrant.count >= 4 && registrant.allSatisfy { $0.isNumber }
            && !suffix.isEmpty && !suffix.contains(" ")
    }

    private static func isArxiv(_ value: String) -> Bool {
        var candidate = value
        if candidate.lowercased().hasPrefix("arxiv:") {
            candidate = String(candidate.dropFirst(6))
        }
        // New style: YYMM.NNNNN with optional version, e.g. 2401.01234v2.
        let core = candidate.split(separator: "v").first.map(String.init) ?? candidate
        let parts = core.split(separator: ".")
        guard parts.count == 2 else { return false }
        return parts[0].count == 4 && parts[0].allSatisfy { $0.isNumber }
            && (parts[1].count == 4 || parts[1].count == 5)
            && parts[1].allSatisfy { $0.isNumber }
    }

    private static func isISBN(_ value: String) -> Bool {
        let digits = value.filter { $0.isNumber || $0 == "X" || $0 == "x" }
        let stripped = value.replacingOccurrences(of: "-", with: "")
            .replacingOccurrences(of: " ", with: "")
        guard digits.count == stripped.count else { return false }
        if stripped.count == 13 {
            return stripped.allSatisfy { $0.isNumber }
                && (stripped.hasPrefix("978") || stripped.hasPrefix("979"))
        }
        if stripped.count == 10 {
            let body = stripped.dropLast()
            let last = stripped.last
            return body.allSatisfy { $0.isNumber }
                && (last?.isNumber == true || last == "X" || last == "x")
        }
        return false
    }

    private static func isPMID(_ value: String) -> Bool {
        !value.isEmpty && value.count <= 8 && value.allSatisfy { $0.isNumber }
    }
}

// MARK: - Debug / screenshot routing

/// CI screenshot routing: `SCHOLARA_SCREEN` (empty, drawer, library,
/// details, delete, backup, theme-editor, add, palette, settings),
/// optionally `SCHOLARA_THEME` and `SCHOLARA_DEMO=1`, passed as environment
/// variables (simctl: `SIMCTL_CHILD_SCHOLARA_SCREEN=details`) or as a launch
/// argument (`SCHOLARA_SCREEN=details`). Harmless in normal use: unset means
/// the library screen in the remembered theme.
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
        (value(for: "SCHOLARA_SCREEN") ?? "library").lowercased()
    }

    static var theme: ThemeId? {
        guard let raw = value(for: "SCHOLARA_THEME")?.lowercased() else { return nil }
        return ThemeId(rawValue: raw)
    }

    /// CI screenshot routing: load the labelled example library.
    static var demo: Bool {
        value(for: "SCHOLARA_DEMO") == "1"
    }
}

// MARK: - Stored-entry zip (backup container)
//
// iOS has no zip library in the standard SDK, and the backup format
// is a zip of stored (uncompressed) entries on both platforms, so
// this small reader/writer is all that is needed. Android writes the
// same stored entries (MobileLogic.writeBackup) and its ZipInputStream
// reads this output; deflated entries are refused with nil rather
// than guessed at.

enum StoredZip {
    private static func crc32(_ data: Data) -> UInt32 {
        var crc: UInt32 = 0xFFFFFFFF
        for byte in data {
            crc ^= UInt32(byte)
            for _ in 0..<8 {
                crc = (crc >> 1) ^ (0xEDB88320 & (0 &- (crc & 1)))
            }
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

    static func write(entries: [(String, Data)]) -> Data {
        var out = Data()
        var central = Data()
        for (name, payload) in entries {
            let nameData = Data(name.utf8)
            let crc = crc32(payload)
            let offset = UInt32(out.count)
            // Local file header.
            append32(0x04034B50, to: &out)
            append16(20, to: &out)          // version needed
            append16(0x0800, to: &out)      // UTF-8 names
            append16(0, to: &out)           // stored
            append16(0, to: &out)           // time
            append16(0x21, to: &out)        // date (1980-01-01)
            append32(crc, to: &out)
            append32(UInt32(payload.count), to: &out)
            append32(UInt32(payload.count), to: &out)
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
            append32(UInt32(payload.count), to: &central)
            append32(UInt32(payload.count), to: &central)
            append16(UInt16(nameData.count), to: &central)
            append16(0, to: &central)       // extra
            append16(0, to: &central)       // comment
            append16(0, to: &central)       // disk
            append16(0, to: &central)       // internal attrs
            append32(0, to: &central)       // external attrs
            append32(offset, to: &central)
            central.append(nameData)
        }
        let centralOffset = UInt32(out.count)
        out.append(central)
        append32(0x06054B50, to: &out)
        append16(0, to: &out)
        append16(0, to: &out)
        append16(UInt16(entries.count), to: &out)
        append16(UInt16(entries.count), to: &out)
        append32(UInt32(central.count), to: &out)
        append32(centralOffset, to: &out)
        append16(0, to: &out)
        return out
    }

    /// Read stored entries; nil when the data is not a stored zip or
    /// exceeds the same 64 MB cap Android enforces.
    static func read(_ data: Data) -> [String: Data]? {
        guard data.count <= 64 * 1024 * 1024 else { return nil }
        let bytes = [UInt8](data)
        func u16(_ offset: Int) -> Int {
            Int(bytes[offset]) | (Int(bytes[offset + 1]) << 8)
        }
        func u32(_ offset: Int) -> Int {
            Int(bytes[offset]) | (Int(bytes[offset + 1]) << 8)
                | (Int(bytes[offset + 2]) << 16) | (Int(bytes[offset + 3]) << 24)
        }
        var entries: [String: Data] = [:]
        var offset = 0
        while offset + 30 <= bytes.count, u32(offset) == 0x04034B50 {
            let method = u16(offset + 8)
            let compressedSize = u32(offset + 18)
            let nameLength = u16(offset + 26)
            let extraLength = u16(offset + 28)
            let nameStart = offset + 30
            let dataStart = nameStart + nameLength + extraLength
            guard method == 0,
                  dataStart + compressedSize <= bytes.count,
                  nameStart + nameLength <= bytes.count else {
                return nil
            }
            let name = String(bytes: bytes[nameStart..<(nameStart + nameLength)],
                              encoding: .utf8) ?? ""
            entries[name] = Data(bytes[dataStart..<(dataStart + compressedSize)])
            offset = dataStart + compressedSize
        }
        return entries.isEmpty ? nil : entries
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
                "type": bibtexType(type)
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
                case "JO", "JF", "T2", "PB":
                    if paper?["venue"] == nil { paper?["venue"] = value }
                case "DO": paper?["doi"] = value
                case "AB", "N2": paper?["abstract"] = value
                case "KW": tags.append(value)
                default: break
                }
            }
        }
        return papers
    }
}
