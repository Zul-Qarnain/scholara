import Foundation

// MARK: - Model
//
// TODO(rust-core): this Swift model is a stand-in for the Rust core. The real
// library lives in `scholara-db` (SQLite) behind the same crates the desktop
// and Android (JNI) builds use. The iOS app should eventually link those
// crates through a small FFI layer (UniFFI or a hand-written C ABI over
// scholara-db / scholara-ingest / scholara-sync) and delete this file's
// persistence. Until that exists, nothing here pretends to be the Rust core:
// the seed below is clearly-fake example data (same papers as the Android
// seed in `crates/scholara-android/examples/seed_db.rs`, plus Delta/Epsilon/
// Zeta), and local edits are kept in UserDefaults on this device only.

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
        parts.append(String(year))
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
        case .feed: return "Example Journal Feed"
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

final class LibraryStore: ObservableObject {
    @Published var papers: [Paper]
    @Published var collections: [String]
    @Published var savedSearches: [SavedSearch]
    @Published var themeId: ThemeId {
        didSet {
            UserDefaults.standard.set(themeId.rawValue, forKey: LibraryStore.themeKey)
        }
    }

    var palette: Palette { themeId.palette }

    private static let themeKey = "scholara.theme"
    private static let papersKey = "scholara.papers.v1"
    private static let collectionsKey = "scholara.collections.v1"
    private static let savedSearchesKey = "scholara.savedSearches.v1"

    init() {
        let defaults = UserDefaults.standard
        // Screenshot routing (CI) may pin a theme for one launch; that must
        // not overwrite the user's remembered choice.
        if let forced = DebugRouting.theme {
            themeId = forced
        } else if let saved = defaults.string(forKey: LibraryStore.themeKey),
                  let parsed = ThemeId(rawValue: saved) {
            themeId = parsed
        } else {
            themeId = .midnight
        }
        papers = LibraryStore.load([Paper].self, key: LibraryStore.papersKey) ?? Seed.papers
        collections = LibraryStore.load([String].self, key: LibraryStore.collectionsKey)
            ?? Seed.collections
        savedSearches = LibraryStore.load([SavedSearch].self, key: LibraryStore.savedSearchesKey)
            ?? Seed.savedSearches
    }

    private static func load<T: Decodable>(_ type: T.Type, key: String) -> T? {
        guard let data = UserDefaults.standard.data(forKey: key) else { return nil }
        return try? JSONDecoder().decode(type, from: data)
    }

    private func persist() {
        let encoder = JSONEncoder()
        if let data = try? encoder.encode(papers) {
            UserDefaults.standard.set(data, forKey: LibraryStore.papersKey)
        }
        if let data = try? encoder.encode(collections) {
            UserDefaults.standard.set(data, forKey: LibraryStore.collectionsKey)
        }
        if let data = try? encoder.encode(savedSearches) {
            UserDefaults.standard.set(data, forKey: LibraryStore.savedSearchesKey)
        }
    }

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
                  type: String, doi: String) -> Paper {
        let nextOrder = (papers.map { $0.addedOrder }.max() ?? 0) + 10
        let paper = Paper(
            id: UUID().uuidString,
            title: title,
            authors: authors,
            year: year,
            venue: venue,
            type: type,
            doi: doi,
            abstractText: "",
            tags: [],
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
            return live.filter { $0.readingStatus == .reading }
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
            if search.isRecent {
                return Array(live.sorted { $0.addedOrder > $1.addedOrder }.prefix(3))
            }
            return live.filter { $0.matches(query: search.query) }
        case .feed:
            // TODO(rust-core): feeds need the Rust ingest crate; until then
            // the example feed lists the journal articles already here.
            return live.filter { $0.type == "journal-article" }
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

    func relatedPapers(to paper: Paper) -> [Paper] {
        papers.filter { other in
            other.id != paper.id && !other.isTrashed
                && !Set(other.tags).isDisjoint(with: Set(paper.tags))
        }
    }
}

// MARK: - Seed (fake example data only)

enum Seed {
    static let collections = ["Thesis", "Reading List"]

    static let savedSearches = [
        SavedSearch(name: "Recent PDFs", query: "", isRecent: true)
    ]

    // Same fake papers as the Android seed (Alpha/Beta/Gamma), plus Delta
    // from the approved mobile design and Epsilon/Zeta so sorting, tags and
    // scopes have something to show. Every record is invented.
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
    /// Recognise a DOI / arXiv ID / ISBN / PMID, or return nil. This only
    /// validates the shape locally; resolving it to metadata is the Rust
    /// ingest crate's job and is not wired on iOS yet.
    static func kind(of raw: String) -> IdentifierKind? {
        var value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if value.lowercased().hasPrefix("https://doi.org/") {
            value = String(value.dropFirst("https://doi.org/".count))
        } else if value.lowercased().hasPrefix("doi:") {
            value = String(value.dropFirst(4)).trimmingCharacters(in: .whitespaces)
        }
        if isDOI(value) { return .doi }
        if isArxiv(value) { return .arxiv }
        if isISBN(value) { return .isbn }
        if isPMID(value) { return .pmid }
        return nil
    }

    static func normalised(_ raw: String) -> String {
        var value = raw.trimmingCharacters(in: .whitespacesAndNewlines)
        if value.lowercased().hasPrefix("https://doi.org/") {
            value = String(value.dropFirst("https://doi.org/".count))
        } else if value.lowercased().hasPrefix("doi:") {
            value = String(value.dropFirst(4)).trimmingCharacters(in: .whitespaces)
        }
        return value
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

/// CI screenshot routing: `SCHOLARA_SCREEN` (library, sidebar, details, add,
/// palette, settings) and optionally `SCHOLARA_THEME`, passed as environment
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
}
