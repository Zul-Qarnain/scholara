import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

// Real network work, identical behaviour to Android: metadata
// fetching for Add-by-identifier (Crossref / OpenAlex for DOIs, the
// arXiv API for arXiv ids and arXiv DOIs, Open Library / Google
// Books for ISBNs, PubMed for PMIDs — no API key, polite
// User-Agent) and update checking against GitHub Releases. iOS
// cannot install updates itself, so an available update only
// notifies and opens the release page; nothing is silent.

enum ScholaraVersion {
    static let current = "0.1.0-alpha.10"
    static let userAgent =
        "Scholara/\(current) (iOS; +https://github.com/Zul-Qarnain/scholara)"
    static let releasesAPI =
        "https://api.github.com/repos/Zul-Qarnain/scholara/releases?per_page=10"
    static let releasesPage =
        "https://github.com/Zul-Qarnain/scholara/releases"
}

/// Metadata resolved from an identifier; authors "Family, Given".
struct FetchedPaper {
    var title = ""
    var authors: [String] = []
    var year = 0
    var venue = ""
    var doi = ""
    var url = ""
    var abstractText = ""
    var type = "journal-article"
    var source = ""
}

enum MetadataFetcher {
    /// Ordered (source, url) lookups. An arXiv DOI
    /// (10.48550/arXiv.…) is DataCite-registered, not Crossref, so
    /// it goes to the arXiv API first — Crossref 404s it.
    static func sources(kind: IdentifierKind, value: String) -> [(String, URL)] {
        let bare = IdentifierValidator.normalised(value)
        func url(_ string: String) -> URL? { URL(string: string) }
        func encoded(_ string: String) -> String {
            string.addingPercentEncoding(
                withAllowedCharacters: .alphanumerics
                    .union(CharacterSet(charactersIn: "-._~"))) ?? string
        }
        var result: [(String, URL)] = []
        switch kind {
        case .doi:
            if let arxiv = IdentifierValidator.arxivId(fromDoi: bare) {
                if let u = url("https://export.arxiv.org/api/query?id_list="
                               + encoded(IdentifierValidator.canonicalArxivId(arxiv))) {
                    result.append(("arXiv", u))
                }
            } else if let u = url("https://api.crossref.org/works/" + encoded(bare)) {
                result.append(("Crossref", u))
            }
            if let u = url("https://api.openalex.org/works/https://doi.org/"
                           + encoded(bare)) {
                result.append(("OpenAlex", u))
            }
        case .arxiv:
            if let u = url("https://export.arxiv.org/api/query?id_list="
                           + encoded(IdentifierValidator.canonicalArxivId(bare))) {
                result.append(("arXiv", u))
            }
        case .isbn:
            let isbn = bare.filter { $0.isNumber || $0 == "X" || $0 == "x" }
            if let u = url("https://openlibrary.org/search.json?q=isbn:\(isbn)"
                           + "&fields=title,author_name,first_publish_year,publisher&limit=1") {
                result.append(("Open Library", u))
            }
            if let u = url("https://www.googleapis.com/books/v1/volumes?q=isbn:\(isbn)") {
                result.append(("Google Books", u))
            }
        case .pmid:
            let pmid = bare.filter { $0.isNumber }
            if let u = url("https://eutils.ncbi.nlm.nih.gov/entrez/eutils/efetch.fcgi?db=pubmed&id=\(pmid)&retmode=xml") {
                result.append(("PubMed", u))
            }
            if let u = url("https://eutils.ncbi.nlm.nih.gov/entrez/eutils/esummary.fcgi?db=pubmed&id=\(pmid)&retmode=json") {
                result.append(("PubMed", u))
            }
        }
        return result
    }

    /// Fetch, trying each source in order; completion on the main queue.
    static func fetch(kind: IdentifierKind, value: String,
                      completion: @escaping (Result<FetchedPaper, Error>) -> Void) {
        let queue = sources(kind: kind, value: value)
        func attempt(_ index: Int, lastError: String) {
            guard index < queue.count else {
                DispatchQueue.main.async {
                    completion(.failure(NSError(
                        domain: "Scholara.Metadata", code: 1,
                        userInfo: [NSLocalizedDescriptionKey: lastError])))
                }
                return
            }
            let (source, url) = queue[index]
            var request = URLRequest(url: url)
            request.setValue(ScholaraVersion.userAgent,
                             forHTTPHeaderField: "User-Agent")
            request.setValue("application/json, application/atom+xml, text/xml",
                             forHTTPHeaderField: "Accept")
            request.timeoutInterval = 20
            URLSession.shared.dataTask(with: request) { data, response, error in
                let status = (response as? HTTPURLResponse)?.statusCode ?? 0
                if error != nil {
                    attempt(index + 1, lastError:
                        "Could not reach \(source) — check the connection and try again.")
                    return
                }
                guard (200..<300).contains(status), let data = data,
                      let body = String(data: data, encoding: .utf8) else {
                    attempt(index + 1, lastError: status == 404
                        ? "\(source) has no record for this \(kind.rawValue)."
                        : "\(source) answered HTTP \(status).")
                    return
                }
                if var paper = parse(source: source, body: body),
                   !paper.title.isEmpty {
                    paper.source = source
                    let stored = IdentifierValidator.storedDoiAndUrl(
                        kind: kind, value: value)
                    if paper.doi.isEmpty { paper.doi = stored.0 }
                    if paper.url.isEmpty { paper.url = stored.1 }
                    DispatchQueue.main.async { completion(.success(paper)) }
                } else {
                    attempt(index + 1, lastError:
                        "\(source) has no record for this \(kind.rawValue).")
                }
            }.resume()
        }
        attempt(0, lastError: "No metadata source for this identifier.")
    }

    // MARK: Parsing (mirrors Android MobileLogic)

    static func parse(source: String, body: String) -> FetchedPaper? {
        switch source {
        case "Crossref": return parseCrossref(body)
        case "OpenAlex": return parseOpenAlex(body)
        case "arXiv": return parseArxiv(body)
        case "Open Library": return parseOpenLibrary(body)
        case "Google Books": return parseGoogleBooks(body)
        case "PubMed":
            return body.trimmingCharacters(in: .whitespaces).hasPrefix("<")
                ? parsePubMedXml(body) : parsePubMedJson(body)
        default: return nil
        }
    }

    private static func json(_ body: String) -> [String: Any] {
        (try? JSONSerialization.jsonObject(with: Data(body.utf8)))
            as? [String: Any] ?? [:]
    }

    private static func clean(_ value: String?) -> String {
        (value ?? "").split(whereSeparator: { $0.isWhitespace })
            .joined(separator: " ")
    }

    /// "Ashish Vaswani" -> "Vaswani, Ashish" (already-comma kept).
    static func familyGiven(_ name: String) -> String {
        let value = clean(name)
        if value.isEmpty || value.contains(",") { return value }
        guard let space = value.lastIndex(of: " ") else { return value }
        return String(value[value.index(after: space)...])
            + ", " + String(value[..<space])
    }

    private static func firstYear(_ values: [String?]) -> Int {
        for value in values {
            guard let value = value else { continue }
            let digits = value.filter { $0.isNumber }
            if digits.count >= 4, let year = Int(digits.prefix(4)) {
                return year
            }
        }
        return 0
    }

    private static func stripTags(_ value: String) -> String {
        value.replacingOccurrences(
            of: "<[^>]+>", with: " ", options: .regularExpression)
    }

    private static func parseCrossref(_ body: String) -> FetchedPaper? {
        let root = json(body)
        let message = root["message"] as? [String: Any] ?? root
        var paper = FetchedPaper()
        paper.title = clean((message["title"] as? [String])?.first)
        paper.authors = (message["author"] as? [[String: Any]] ?? [])
            .compactMap { author in
                let family = clean(author["family"] as? String)
                let given = clean(author["given"] as? String)
                if !family.isEmpty {
                    return given.isEmpty ? family : "\(family), \(given)"
                }
                let name = clean(author["name"] as? String)
                return name.isEmpty ? nil : familyGiven(name)
            }
        paper.venue = clean((message["container-title"] as? [String])?.first)
        paper.doi = clean(message["DOI"] as? String)
        for key in ["published", "issued", "published-print",
                    "published-online", "created"] {
            if let date = message[key] as? [String: Any],
               let parts = date["date-parts"] as? [[Any]],
               let year = parts.first?.first as? Int {
                paper.year = year
                break
            }
        }
        paper.abstractText = clean(stripTags(message["abstract"] as? String ?? ""))
        paper.type = (message["type"] as? String) ?? "journal-article"
        return paper.title.isEmpty ? nil : paper
    }

    private static func parseOpenAlex(_ body: String) -> FetchedPaper? {
        let work = json(body)
        var paper = FetchedPaper()
        paper.title = clean(work["title"] as? String)
        if paper.title.isEmpty {
            paper.title = clean(work["display_name"] as? String)
        }
        paper.authors = (work["authorships"] as? [[String: Any]] ?? [])
            .compactMap { entry in
                let author = entry["author"] as? [String: Any]
                let name = clean(author?["display_name"] as? String)
                return name.isEmpty ? nil : familyGiven(name)
            }
        paper.year = work["publication_year"] as? Int ?? 0
        let location = work["primary_location"] as? [String: Any]
        let venue = location?["source"] as? [String: Any]
        paper.venue = clean(venue?["display_name"] as? String)
        paper.doi = IdentifierValidator.normalised(work["doi"] as? String ?? "")
        let type = work["type"] as? String ?? ""
        paper.type = type == "article" || type.isEmpty
            ? "journal-article" : type
        if let index = work["abstract_inverted_index"] as? [String: [Int]] {
            var words: [Int: String] = [:]
            for (word, positions) in index {
                for position in positions { words[position] = word }
            }
            paper.abstractText = words.keys.sorted()
                .compactMap { words[$0] }.joined(separator: " ")
        }
        return paper.title.isEmpty ? nil : paper
    }

    private static func xmlText(_ xml: String, _ tag: String) -> String {
        let pattern = "<\(tag)(?:\\s[^>]*)?>(.*?)</\(tag)>"
        guard let regex = try? NSRegularExpression(
                pattern: pattern, options: [.dotMatchesLineSeparators]),
              let match = regex.firstMatch(
                in: xml, range: NSRange(xml.startIndex..., in: xml)),
              let range = Range(match.range(at: 1), in: xml) else {
            return ""
        }
        return unescapeXml(String(xml[range]))
    }

    private static func unescapeXml(_ value: String) -> String {
        value.replacingOccurrences(of: "&lt;", with: "<")
            .replacingOccurrences(of: "&gt;", with: ">")
            .replacingOccurrences(of: "&quot;", with: "\"")
            .replacingOccurrences(of: "&apos;", with: "'")
            .replacingOccurrences(of: "&#39;", with: "'")
            .replacingOccurrences(of: "&amp;", with: "&")
    }

    private static func parseArxiv(_ body: String) -> FetchedPaper? {
        guard let entryRange = body.range(of: "<entry>") else { return nil }
        let entry = String(body[entryRange.lowerBound...])
        var paper = FetchedPaper()
        paper.title = clean(xmlText(entry, "title"))
        paper.abstractText = clean(xmlText(entry, "summary"))
        paper.year = firstYear([xmlText(entry, "published")])
        if let regex = try? NSRegularExpression(
            pattern: "<author>\\s*<name>(.*?)</name>",
            options: [.dotMatchesLineSeparators]) {
            paper.authors = regex.matches(
                in: entry, range: NSRange(entry.startIndex..., in: entry)
            ).compactMap { match in
                Range(match.range(at: 1), in: entry).map {
                    familyGiven(unescapeXml(String(entry[$0])))
                }
            }
        }
        let idUrl = xmlText(entry, "id")
        if let range = idUrl.range(of: "arxiv.org/abs/") {
            let id = IdentifierValidator.canonicalArxivId(
                String(idUrl[range.upperBound...]))
            paper.doi = "10.48550/arXiv.\(id)"
            paper.url = "https://arxiv.org/abs/\(id)"
        }
        paper.venue = "arXiv"
        paper.type = "preprint"
        return paper.title.isEmpty ? nil : paper
    }

    private static func parseOpenLibrary(_ body: String) -> FetchedPaper? {
        guard let doc = (json(body)["docs"] as? [[String: Any]])?.first
        else { return nil }
        var paper = FetchedPaper()
        paper.title = clean(doc["title"] as? String)
        paper.authors = (doc["author_name"] as? [String] ?? [])
            .map { familyGiven($0) }
        paper.year = doc["first_publish_year"] as? Int ?? 0
        paper.venue = clean((doc["publisher"] as? [String])?.first)
        paper.type = "book"
        return paper.title.isEmpty ? nil : paper
    }

    private static func parseGoogleBooks(_ body: String) -> FetchedPaper? {
        guard let item = (json(body)["items"] as? [[String: Any]])?.first,
              let info = item["volumeInfo"] as? [String: Any]
        else { return nil }
        var paper = FetchedPaper()
        paper.title = clean(info["title"] as? String)
        let subtitle = clean(info["subtitle"] as? String)
        if !subtitle.isEmpty, !paper.title.isEmpty {
            paper.title += ": " + subtitle
        }
        paper.authors = (info["authors"] as? [String] ?? [])
            .map { familyGiven($0) }
        paper.year = firstYear([info["publishedDate"] as? String])
        paper.venue = clean(info["publisher"] as? String)
        paper.abstractText = clean(info["description"] as? String)
        paper.type = "book"
        return paper.title.isEmpty ? nil : paper
    }

    private static func parsePubMedXml(_ body: String) -> FetchedPaper? {
        var paper = FetchedPaper()
        paper.title = clean(stripTags(xmlText(body, "ArticleTitle")))
        if let regex = try? NSRegularExpression(
            pattern: "<AbstractText[^>]*>(.*?)</AbstractText>",
            options: [.dotMatchesLineSeparators]) {
            paper.abstractText = regex.matches(
                in: body, range: NSRange(body.startIndex..., in: body)
            ).compactMap { match in
                Range(match.range(at: 1), in: body).map {
                    clean(stripTags(unescapeXml(String(body[$0]))))
                }
            }.joined(separator: " ")
        }
        if let regex = try? NSRegularExpression(
            pattern: "<Author[^>]*>(.*?)</Author>",
            options: [.dotMatchesLineSeparators]) {
            paper.authors = regex.matches(
                in: body, range: NSRange(body.startIndex..., in: body)
            ).compactMap { match in
                guard let range = Range(match.range(at: 1), in: body)
                else { return nil }
                let block = String(body[range])
                let last = clean(xmlText(block, "LastName"))
                var fore = clean(xmlText(block, "ForeName"))
                if fore.isEmpty { fore = clean(xmlText(block, "Initials")) }
                if !last.isEmpty {
                    return fore.isEmpty ? last : "\(last), \(fore)"
                }
                let collective = clean(xmlText(block, "CollectiveName"))
                return collective.isEmpty ? nil : collective
            }
        }
        if let journal = body.range(of: "<Journal>") {
            paper.venue = clean(xmlText(String(body[journal.lowerBound...]),
                                        "Title"))
        }
        // Publication year lives in the journal issue's PubDate;
        // the first <Year> in the record is DateCompleted instead.
        let pubDate = body.range(of: "<PubDate>")
            .map { String(body[$0.lowerBound...]) } ?? body
        paper.year = firstYear([xmlText(pubDate, "MedlineDate"),
                                xmlText(pubDate, "Year")])
        if let regex = try? NSRegularExpression(
            pattern: "(?:EIdType|IdType)=\"doi\"[^>]*>([^<]+)<"),
           let match = regex.firstMatch(
            in: body, range: NSRange(body.startIndex..., in: body)),
           let range = Range(match.range(at: 1), in: body) {
            paper.doi = clean(String(body[range]))
        }
        paper.type = "journal-article"
        return paper.title.isEmpty ? nil : paper
    }

    private static func parsePubMedJson(_ body: String) -> FetchedPaper? {
        let result = json(body)["result"] as? [String: Any] ?? [:]
        guard let uid = (result["uids"] as? [String])?.first,
              let record = result[uid] as? [String: Any] else { return nil }
        var paper = FetchedPaper()
        paper.title = clean(record["title"] as? String)
        paper.authors = (record["authors"] as? [[String: Any]] ?? [])
            .compactMap { entry in
                let name = clean(entry["name"] as? String)
                return name.isEmpty ? nil : familyGiven(name)
            }
        paper.year = firstYear([record["pubdate"] as? String])
        paper.venue = clean(record["fulljournalname"] as? String)
        for entry in record["articleids"] as? [[String: Any]] ?? []
        where (entry["idtype"] as? String) == "doi" {
            paper.doi = clean(entry["value"] as? String)
        }
        paper.type = "journal-article"
        return paper.title.isEmpty ? nil : paper
    }
}

// MARK: - Update checking

struct ReleaseInfo: Identifiable {
    var tag = ""
    var name = ""
    var htmlUrl = ""
    var notes = ""
    var id: String { tag }
    var version: String {
        tag.hasPrefix("v") || tag.hasPrefix("V")
            ? String(tag.dropFirst()) : tag
    }
}

enum UpdateChecker {
    private static let autoCheckKey = "scholara.autoCheckUpdates"
    private static let lastCheckKey = "scholara.lastUpdateCheck"
    private static var autoChecked = false

    static var autoCheckEnabled: Bool {
        get {
            UserDefaults.standard.object(forKey: autoCheckKey) == nil
                ? true
                : UserDefaults.standard.bool(forKey: autoCheckKey)
        }
        set { UserDefaults.standard.set(newValue, forKey: autoCheckKey) }
    }

    /// When the last check completed, nil if never.
    static var lastCheck: Date? {
        let value = UserDefaults.standard.double(forKey: lastCheckKey)
        return value > 0 ? Date(timeIntervalSince1970: value) : nil
    }

    /// Compare "0.1.0-alpha.9"-style versions (optional leading v):
    /// numeric core, release beats prerelease, alpha < beta < rc.
    static func compareVersions(_ a: String, _ b: String) -> Int {
        func split(_ version: String) -> ([Int], [String]) {
            var value = version.trimmingCharacters(in: .whitespaces)
            if value.hasPrefix("v") || value.hasPrefix("V") {
                value = String(value.dropFirst())
            }
            let parts = value.split(separator: "-", maxSplits: 1)
                .map(String.init)
            let core = (parts.first ?? "").split(separator: ".")
                .map { Int($0.filter { $0.isNumber }) ?? 0 }
            let pre = parts.count > 1
                ? parts[1].split(whereSeparator: { $0 == "." || $0 == "-" })
                    .map(String.init)
                : []
            return (core, pre)
        }
        func rank(_ part: String) -> Int {
            let lower = part.lowercased()
            if lower.hasPrefix("alpha") { return 0 }
            if lower.hasPrefix("beta") { return 1 }
            if lower.hasPrefix("rc") { return 2 }
            return 3
        }
        let (leftCore, leftPre) = split(a)
        let (rightCore, rightPre) = split(b)
        for index in 0..<max(leftCore.count, rightCore.count) {
            let left = index < leftCore.count ? leftCore[index] : 0
            let right = index < rightCore.count ? rightCore[index] : 0
            if left != right { return left < right ? -1 : 1 }
        }
        if leftPre.isEmpty, rightPre.isEmpty { return 0 }
        if leftPre.isEmpty { return 1 }
        if rightPre.isEmpty { return -1 }
        for index in 0..<max(leftPre.count, rightPre.count) {
            if index >= leftPre.count { return -1 }
            if index >= rightPre.count { return 1 }
            let byRank = rank(leftPre[index]) - rank(rightPre[index])
            if byRank != 0 { return byRank < 0 ? -1 : 1 }
            if let left = Int(leftPre[index]), let right = Int(rightPre[index]) {
                if left != right { return left < right ? -1 : 1 }
            } else if leftPre[index].lowercased()
                        != rightPre[index].lowercased() {
                return leftPre[index].lowercased()
                    < rightPre[index].lowercased() ? -1 : 1
            }
        }
        return 0
    }

    /// Newest non-draft release strictly newer than current, or nil.
    /// The list endpoint (not /latest) because alphas are prereleases.
    static func newerRelease(from body: String,
                             current: String) -> ReleaseInfo? {
        guard let list = (try? JSONSerialization.jsonObject(
                with: Data(body.utf8))) as? [[String: Any]] else {
            return nil
        }
        let releases: [ReleaseInfo] = list.compactMap { entry in
            if (entry["draft"] as? Bool) == true { return nil }
            var info = ReleaseInfo()
            info.tag = entry["tag_name"] as? String ?? ""
            info.name = entry["name"] as? String ?? ""
            info.htmlUrl = entry["html_url"] as? String ?? ""
            info.notes = entry["body"] as? String ?? ""
            return info.tag.isEmpty ? nil : info
        }.sorted { compareVersions($0.version, $1.version) > 0 }
        return releases.first {
            compareVersions($0.version, current) > 0
        }
    }

    /// Check GitHub Releases; completion on the main queue with the
    /// newer release, nil when up to date, or an error.
    static func check(completion: @escaping (Result<ReleaseInfo?, Error>) -> Void) {
        guard let url = URL(string: ScholaraVersion.releasesAPI) else {
            completion(.success(nil))
            return
        }
        var request = URLRequest(url: url)
        request.setValue(ScholaraVersion.userAgent,
                         forHTTPHeaderField: "User-Agent")
        request.setValue("application/vnd.github+json",
                         forHTTPHeaderField: "Accept")
        request.timeoutInterval = 20
        URLSession.shared.dataTask(with: request) { data, response, error in
            let status = (response as? HTTPURLResponse)?.statusCode ?? 0
            DispatchQueue.main.async {
                if error != nil || !(200..<300).contains(status) {
                    completion(.failure(NSError(
                        domain: "Scholara.Updates", code: status,
                        userInfo: [NSLocalizedDescriptionKey:
                            "Could not check for updates — check the connection and try again."])))
                    return
                }
                UserDefaults.standard.set(
                    Date().timeIntervalSince1970, forKey: lastCheckKey)
                let body = data.flatMap { String(data: $0, encoding: .utf8) } ?? ""
                completion(.success(newerRelease(
                    from: body, current: ScholaraVersion.current)))
            }
        }.resume()
    }

    /// Launch-time check, at most once per process, only when the
    /// Settings toggle is on. Silent unless an update exists.
    static func autoCheck(onUpdate: @escaping (ReleaseInfo) -> Void) {
        guard !autoChecked, autoCheckEnabled else { return }
        autoChecked = true
        check { result in
            if case .success(let release) = result, let release = release {
                onUpdate(release)
            }
        }
    }
}
