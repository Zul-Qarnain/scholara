package org.scholara.android;

import java.io.ByteArrayOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Locale;
import java.util.Map;
import java.util.regex.Matcher;
import java.util.regex.Pattern;
import java.util.zip.ZipEntry;
import java.util.zip.ZipInputStream;
import java.util.zip.ZipOutputStream;

/**
 * Pure-Java logic shared by the mobile shell and its JVM unit tests:
 * identifier recognition, BibTeX/RIS import parsing, custom-theme JSON,
 * colour contrast, and the single-file backup container. No Android or
 * org.json types here, so {@code :app:testDebugUnitTest} can exercise
 * exactly the code the phone runs.
 */
public final class MobileLogic {

    private MobileLogic() {
    }

    // ------------------------------------------------------ identifiers

    private static final Pattern DOI = Pattern.compile("(?i)^10\\.\\d{4,9}/\\S+$");
    private static final Pattern ARXIV_NEW =
            Pattern.compile("(?i)^(arxiv:)?\\d{4}\\.\\d{4,5}(v\\d+)?$");
    private static final Pattern ARXIV_OLD =
            Pattern.compile("(?i)^(arxiv:)?[a-z-]+(\\.[a-z]{2})?/\\d{7}(v\\d+)?$");
    private static final Pattern PMID = Pattern.compile("(?i)^(pmid:)?\\d{1,9}$");

    /**
     * Strip a pasted URL / prefix, leaving the bare identifier:
     * doi.org and dx.doi.org links, "doi:", arxiv.org/abs|pdf links,
     * pubmed.ncbi.nlm.nih.gov links and "isbn:" / "pmid:" prefixes.
     * Trailing sentence punctuation from a paste is dropped.
     */
    public static String normaliseIdentifier(String raw) {
        if (raw == null) {
            return "";
        }
        String value = raw.trim()
                .replaceFirst("(?i)^https?://(dx\\.)?doi\\.org/", "")
                .replaceFirst("(?i)^doi:\\s*", "")
                .replaceFirst("(?i)^https?://(www\\.)?arxiv\\.org/(abs|pdf)/", "")
                .replaceFirst("(?i)^https?://pubmed\\.ncbi\\.nlm\\.nih\\.gov/", "")
                .replaceFirst("(?i)^(isbn|pmid):\\s*", "");
        value = value.replaceFirst("(?i)\\.pdf$", "");
        while (!value.isEmpty()
                && ".,;)".indexOf(value.charAt(value.length() - 1)) >= 0
                && !value.endsWith(")")) {
            value = value.substring(0, value.length() - 1);
        }
        return value.trim();
    }

    /** arXiv id inside a 10.48550/arXiv.<id> DOI, or null. */
    public static String arxivIdFromDoi(String doi) {
        if (doi == null) {
            return null;
        }
        Matcher matcher = Pattern.compile("(?i)^10\\.48550/arxiv\\.(.+)$")
                .matcher(doi.trim());
        return matcher.matches() ? matcher.group(1) : null;
    }

    /** Bare arXiv id: no "arXiv:" prefix, no version suffix. */
    public static String canonicalArxivId(String value) {
        return normaliseIdentifier(value)
                .replaceFirst("(?i)^arxiv:", "")
                .replaceFirst("(?i)v\\d+$", "");
    }

    /**
     * Duplicate-detection key for an identifier, or null when the kind
     * is unknown. DOIs compare case-insensitively; the arXiv DOI and
     * the bare arXiv id are the same paper, so both map to one key.
     */
    public static String identifierKey(String kind, String value) {
        if (kind == null || value == null) {
            return null;
        }
        String bare = normaliseIdentifier(value);
        switch (kind) {
            case "DOI": {
                String arxiv = arxivIdFromDoi(bare);
                if (arxiv != null) {
                    return "arxiv:" + canonicalArxivId(arxiv).toLowerCase(Locale.ROOT);
                }
                return "doi:" + bare.toLowerCase(Locale.ROOT);
            }
            case "arXiv ID":
                return "arxiv:" + canonicalArxivId(bare).toLowerCase(Locale.ROOT);
            case "ISBN":
                return "isbn:" + bare.replaceAll("[-\\s]", "").toUpperCase(Locale.ROOT);
            case "PMID":
                return "pmid:" + bare.replaceAll("\\D", "");
            default:
                return null;
        }
    }

    /**
     * Duplicate key recoverable from a stored record's doi/url pair
     * (the phone schema has no identifier column): DOI field first,
     * then the canonical arXiv / OpenLibrary / PubMed URL written at
     * add time. Null when neither carries an identifier.
     */
    public static String storedIdentifierKey(String doi, String url) {
        if (doi != null && !doi.trim().isEmpty()) {
            return identifierKey("DOI", doi);
        }
        if (url == null) {
            return null;
        }
        String value = url.trim();
        Matcher arxiv = Pattern.compile("(?i)arxiv\\.org/abs/([^/?#]+)")
                .matcher(value);
        if (arxiv.find()) {
            return identifierKey("arXiv ID", arxiv.group(1));
        }
        Matcher isbn = Pattern.compile("(?i)openlibrary\\.org/isbn/([0-9Xx-]+)")
                .matcher(value);
        if (isbn.find()) {
            return identifierKey("ISBN", isbn.group(1));
        }
        Matcher pmid = Pattern.compile("(?i)pubmed\\.ncbi\\.nlm\\.nih\\.gov/(\\d+)")
                .matcher(value);
        if (pmid.find()) {
            return identifierKey("PMID", pmid.group(1));
        }
        return null;
    }

    /** Canonical stored doi/url for an identifier (see above). */
    public static String[] storedDoiAndUrl(String kind, String value) {
        String bare = normaliseIdentifier(value);
        switch (kind == null ? "" : kind) {
            case "DOI": {
                String arxiv = arxivIdFromDoi(bare);
                if (arxiv != null) {
                    String id = canonicalArxivId(arxiv);
                    return new String[]{"10.48550/arXiv." + id,
                            "https://arxiv.org/abs/" + id};
                }
                return new String[]{bare, "https://doi.org/" + bare};
            }
            case "arXiv ID": {
                String id = canonicalArxivId(bare);
                return new String[]{"10.48550/arXiv." + id,
                        "https://arxiv.org/abs/" + id};
            }
            case "ISBN": {
                String isbn = bare.replaceAll("[-\\s]", "");
                return new String[]{"", "https://openlibrary.org/isbn/" + isbn};
            }
            case "PMID": {
                String pmid = bare.replaceAll("\\D", "");
                return new String[]{"",
                        "https://pubmed.ncbi.nlm.nih.gov/" + pmid + "/"};
            }
            default:
                return new String[]{"", ""};
        }
    }

    /** The identifier kind ("DOI", "arXiv ID", "ISBN", "PMID") or null. */
    public static String identifierKind(String raw) {
        String value = normaliseIdentifier(raw);
        if (DOI.matcher(value).matches()) {
            return "DOI";
        }
        if (ARXIV_NEW.matcher(value).matches() || ARXIV_OLD.matcher(value).matches()) {
            return "arXiv ID";
        }
        if (isIsbn(value)) {
            return "ISBN";
        }
        if (PMID.matcher(value).matches()) {
            return "PMID";
        }
        return null;
    }

    private static boolean isIsbn(String raw) {
        String digits = raw.replaceAll("(?i)^isbn:?\\s*", "").replaceAll("[-\\s]", "");
        if (digits.matches("\\d{13}")) {
            int sum = 0;
            for (int i = 0; i < 13; i++) {
                int d = digits.charAt(i) - '0';
                sum += (i % 2 == 0) ? d : d * 3;
            }
            return sum % 10 == 0;
        }
        if (digits.matches("\\d{9}[\\dXx]")) {
            int sum = 0;
            for (int i = 0; i < 10; i++) {
                char c = digits.charAt(i);
                int d = (c == 'X' || c == 'x') ? 10 : c - '0';
                sum += d * (10 - i);
            }
            return sum % 11 == 0;
        }
        return false;
    }

    // --------------------------------------------------------- colours

    /** "#RGB" / "#RRGGBB" (any case) -> "#RRGGBB" uppercase, else null. */
    public static String normaliseHex(String raw) {
        if (raw == null) {
            return null;
        }
        String value = raw.trim();
        if (value.matches("#[0-9a-fA-F]{3}")) {
            StringBuilder out = new StringBuilder("#");
            for (int i = 1; i < 4; i++) {
                out.append(value.charAt(i)).append(value.charAt(i));
            }
            return out.toString().toUpperCase(Locale.ROOT);
        }
        if (value.matches("#[0-9a-fA-F]{6}")) {
            return value.toUpperCase(Locale.ROOT);
        }
        return null;
    }

    public static boolean isHex(String raw) {
        return normaliseHex(raw) != null;
    }

    private static double luminance(String hex) {
        String value = normaliseHex(hex);
        if (value == null) {
            return 0;
        }
        double[] channels = new double[3];
        for (int i = 0; i < 3; i++) {
            double c = Integer.parseInt(value.substring(1 + i * 2, 3 + i * 2), 16) / 255.0;
            channels[i] = c <= 0.03928 ? c / 12.92 : Math.pow((c + 0.055) / 1.055, 2.4);
        }
        return 0.2126 * channels[0] + 0.7152 * channels[1] + 0.0722 * channels[2];
    }

    /** WCAG contrast ratio between two hex colours (1.0 .. 21.0). */
    public static double contrastRatio(String a, String b) {
        double la = luminance(a);
        double lb = luminance(b);
        double light = Math.max(la, lb);
        double dark = Math.min(la, lb);
        return (light + 0.05) / (dark + 0.05);
    }

    // ----------------------------------------------------- theme JSON

    /** Colour roles of a custom theme, in editor/export order. */
    public static final String[] THEME_ROLES = {
            "app_bg", "panel_bg", "bar_bg", "card_bg", "card_active_bg",
            "border", "text", "text_muted", "text_faint", "accent",
            "tag_bg", "tag_text", "button_bg", "button_hover_bg", "code_bg",
            "logo_stroke", "logo_badge_bg", "on_accent"};

    /** One custom theme: the exact interchange shape both platforms use. */
    public static final class ThemeData {
        public String name = "";
        public boolean isDark = true;
        public final LinkedHashMap<String, String> colors = new LinkedHashMap<>();
    }

    /**
     * Serialise as
     * {@code {"name":...,"is_dark":bool,"colors":{"app_bg":"#0A1018",...}}}.
     * Every role must be present and a valid hex colour.
     */
    public static String themeToJson(ThemeData theme) {
        StringBuilder out = new StringBuilder();
        out.append("{\"name\":").append(jsonString(theme.name));
        out.append(",\"is_dark\":").append(theme.isDark);
        out.append(",\"colors\":{");
        boolean first = true;
        for (String role : THEME_ROLES) {
            String hex = normaliseHex(theme.colors.get(role));
            if (hex == null) {
                throw new IllegalArgumentException("Missing/invalid colour for " + role);
            }
            if (!first) {
                out.append(',');
            }
            first = false;
            out.append(jsonString(role)).append(':').append(jsonString(hex));
        }
        out.append("}}");
        return out.toString();
    }

    /**
     * Parse the interchange shape (whitespace/key order tolerant).
     * Returns null when the name is empty or any role is missing or
     * not a hex colour — a partial theme is never applied.
     */
    public static ThemeData themeFromJson(String json) {
        if (json == null) {
            return null;
        }
        ThemeData theme = new ThemeData();
        theme.name = jsonStringField(json, "name");
        if (theme.name == null || theme.name.trim().isEmpty()) {
            return null;
        }
        theme.name = theme.name.trim();
        Matcher dark = Pattern.compile("\"is_dark\"\\s*:\\s*(true|false)").matcher(json);
        theme.isDark = !dark.find() || Boolean.parseBoolean(dark.group(1));
        for (String role : THEME_ROLES) {
            String hex = normaliseHex(jsonStringField(json, role));
            if (hex == null) {
                return null;
            }
            theme.colors.put(role, hex);
        }
        return theme;
    }

    /** Value of a simple {@code "key":"value"} string field, or null. */
    static String jsonStringField(String json, String key) {
        Matcher matcher = Pattern.compile(
                "\"" + Pattern.quote(key) + "\"\\s*:\\s*\"((?:[^\"\\\\]|\\\\.)*)\"")
                .matcher(json);
        if (!matcher.find()) {
            return null;
        }
        return unescapeJson(matcher.group(1));
    }

    public static String jsonString(String value) {
        StringBuilder out = new StringBuilder("\"");
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            switch (c) {
                case '"':
                    out.append("\\\"");
                    break;
                case '\\':
                    out.append("\\\\");
                    break;
                case '\n':
                    out.append("\\n");
                    break;
                case '\r':
                    out.append("\\r");
                    break;
                case '\t':
                    out.append("\\t");
                    break;
                default:
                    if (c < 0x20) {
                        out.append(String.format(Locale.ROOT, "\\u%04x", (int) c));
                    } else {
                        out.append(c);
                    }
            }
        }
        return out.append('"').toString();
    }

    private static String unescapeJson(String value) {
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if (c == '\\' && i + 1 < value.length()) {
                char next = value.charAt(++i);
                switch (next) {
                    case 'n':
                        out.append('\n');
                        break;
                    case 'r':
                        out.append('\r');
                        break;
                    case 't':
                        out.append('\t');
                        break;
                    case 'u':
                        if (i + 4 < value.length()) {
                            out.append((char) Integer.parseInt(
                                    value.substring(i + 1, i + 5), 16));
                            i += 4;
                        }
                        break;
                    default:
                        out.append(next);
                        break;
                }
            } else {
                out.append(c);
            }
        }
        return out.toString();
    }

    // ------------------------------------------------- BibTeX / RIS in

    /**
     * Parse BibTeX or RIS text into paper field maps with keys
     * title/authors ("Family, Given; …")/year/venue/doi/abstract/
     * tags (comma separated)/type. Entries without a title are skipped.
     * This is an import convenience, not a full BibLaTeX engine:
     * nested braces and {@code @string} macros are handled only as far
     * as typical Zotero/BibTeX exports need.
     */
    public static List<Map<String, String>> parseImport(String text) {
        if (text == null) {
            return new ArrayList<>();
        }
        String trimmed = text.trim();
        if (trimmed.startsWith("TY  -") || trimmed.contains("\nTY  -")) {
            return parseRis(text);
        }
        return parseBibtex(text);
    }

    private static List<Map<String, String>> parseBibtex(String text) {
        List<Map<String, String>> papers = new ArrayList<>();
        int index = 0;
        while (true) {
            int at = text.indexOf('@', index);
            if (at < 0) {
                break;
            }
            int brace = text.indexOf('{', at);
            if (brace < 0) {
                break;
            }
            String type = text.substring(at + 1, brace).trim().toLowerCase(Locale.ROOT);
            int end = matchingBrace(text, brace);
            if (end < 0) {
                break;
            }
            String body = text.substring(brace + 1, end);
            index = end + 1;
            if (type.equals("string") || type.equals("preamble") || type.equals("comment")) {
                continue;
            }
            Map<String, String> fields = bibtexFields(body);
            String title = clean(fields.get("title"));
            if (title.isEmpty()) {
                continue;
            }
            Map<String, String> paper = new LinkedHashMap<>();
            paper.put("title", title);
            paper.put("authors", clean(fields.get("author")).replaceAll("\\s+and\\s+", "; "));
            paper.put("year", firstYear(fields.get("year"), fields.get("date")));
            paper.put("venue", clean(firstNonEmpty(fields.get("journaltitle"),
                    fields.get("journal"), fields.get("booktitle"),
                    fields.get("publisher"), fields.get("school"))));
            paper.put("doi", clean(fields.get("doi")));
            paper.put("abstract", clean(fields.get("abstract")));
            paper.put("tags", clean(firstNonEmpty(fields.get("keywords"),
                    fields.get("tags"))).replace(';', ','));
            paper.put("type", bibtexType(type));
            papers.add(paper);
        }
        return papers;
    }

    private static int matchingBrace(String text, int open) {
        int depth = 0;
        for (int i = open; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == '{') {
                depth++;
            } else if (c == '}') {
                depth--;
                if (depth == 0) {
                    return i;
                }
            }
        }
        return -1;
    }

    /** Fields of one BibTeX entry body (after the citation key). */
    private static Map<String, String> bibtexFields(String body) {
        Map<String, String> fields = new LinkedHashMap<>();
        int comma = body.indexOf(',');
        if (comma < 0) {
            return fields;
        }
        String rest = body.substring(comma + 1);
        int i = 0;
        while (i < rest.length()) {
            // Skip separators/whitespace between fields.
            while (i < rest.length() && (Character.isWhitespace(rest.charAt(i))
                    || rest.charAt(i) == ',')) {
                i++;
            }
            int equals = rest.indexOf('=', i);
            if (equals < 0) {
                break;
            }
            String name = rest.substring(i, equals).trim().toLowerCase(Locale.ROOT);
            i = equals + 1;
            while (i < rest.length() && Character.isWhitespace(rest.charAt(i))) {
                i++;
            }
            String value;
            if (i < rest.length() && rest.charAt(i) == '{') {
                int end = matchingBrace(rest, i);
                if (end < 0) {
                    break;
                }
                value = rest.substring(i + 1, end);
                i = end + 1;
            } else if (i < rest.length() && rest.charAt(i) == '"') {
                int end = rest.indexOf('"', i + 1);
                if (end < 0) {
                    break;
                }
                value = rest.substring(i + 1, end);
                i = end + 1;
            } else {
                int end = rest.indexOf(',', i);
                if (end < 0) {
                    end = rest.length();
                }
                value = rest.substring(i, end).trim();
                i = end;
            }
            if (!name.isEmpty()) {
                fields.put(name, value);
            }
        }
        return fields;
    }

    private static String bibtexType(String type) {
        switch (type) {
            case "article":
                return "journal-article";
            case "inproceedings":
            case "conference":
                return "conference-paper";
            case "book":
            case "inbook":
            case "incollection":
                return "book";
            case "phdthesis":
            case "mastersthesis":
            case "thesis":
                return "thesis";
            case "techreport":
            case "report":
                return "report";
            case "online":
            case "misc":
                return "web-page";
            default:
                return "journal-article";
        }
    }

    private static List<Map<String, String>> parseRis(String text) {
        List<Map<String, String>> papers = new ArrayList<>();
        Map<String, String> paper = null;
        List<String> authors = new ArrayList<>();
        List<String> tags = new ArrayList<>();
        for (String rawLine : text.split("\\r?\\n")) {
            if (rawLine.length() < 6 || rawLine.charAt(2) != ' '
                    || rawLine.charAt(3) != ' ' || rawLine.charAt(4) != '-') {
                continue;
            }
            String tag = rawLine.substring(0, 2);
            String value = rawLine.substring(6).trim();
            if (tag.equals("TY")) {
                paper = new LinkedHashMap<>();
                authors = new ArrayList<>();
                tags = new ArrayList<>();
                paper.put("type", risType(value));
            } else if (tag.equals("ER")) {
                if (paper != null && !clean(paper.get("title")).isEmpty()) {
                    paper.put("authors", String.join("; ", authors));
                    paper.put("tags", String.join(", ", tags));
                    papers.add(paper);
                }
                paper = null;
            } else if (paper != null) {
                switch (tag) {
                    case "TI":
                    case "T1":
                        paper.put("title", value);
                        break;
                    case "AU":
                    case "A1":
                        authors.add(value);
                        break;
                    case "PY":
                    case "Y1":
                        paper.put("year", firstYear(value, null));
                        break;
                    case "JO":
                    case "JF":
                    case "T2":
                    case "PB":
                        if (!paper.containsKey("venue")) {
                            paper.put("venue", value);
                        }
                        break;
                    case "DO":
                        paper.put("doi", value);
                        break;
                    case "AB":
                    case "N2":
                        paper.put("abstract", value);
                        break;
                    case "KW":
                        tags.add(value);
                        break;
                    default:
                        break;
                }
            }
        }
        return papers;
    }

    private static String risType(String type) {
        switch (type.toUpperCase(Locale.ROOT)) {
            case "JOUR":
                return "journal-article";
            case "CONF":
            case "CPAPER":
                return "conference-paper";
            case "BOOK":
            case "CHAP":
                return "book";
            case "THES":
                return "thesis";
            case "RPRT":
                return "report";
            default:
                return "journal-article";
        }
    }

    private static String clean(String value) {
        if (value == null) {
            return "";
        }
        return value.replace("{", "").replace("}", "")
                .replaceAll("\\s+", " ").trim();
    }

    private static String firstNonEmpty(String... values) {
        for (String value : values) {
            if (value != null && !value.trim().isEmpty()) {
                return value;
            }
        }
        return "";
    }

    private static String firstYear(String... values) {
        for (String value : values) {
            if (value == null) {
                continue;
            }
            Matcher matcher = Pattern.compile("(\\d{4})").matcher(value);
            if (matcher.find()) {
                return matcher.group(1);
            }
        }
        return "";
    }

    // ------------------------------------------- metadata fetching
    //
    // Real lookups, no API key, polite sources in order; the first
    // source that answers with a title wins. Parsers are pure (text
    // in, FetchedPaper out) so JVM tests exercise them on fixtures;
    // the Android/iOS shells only do the HTTP.

    /** Metadata resolved from an identifier; authors "Family, Given; …". */
    public static final class FetchedPaper {
        public String title = "";
        public String authors = "";
        public String year = "";
        public String venue = "";
        public String doi = "";
        public String url = "";
        public String abstractText = "";
        public String type = "journal-article";
        /** Which source answered ("Crossref", "arXiv", …). */
        public String source = "";
    }

    private static String urlEncode(String value) {
        try {
            return java.net.URLEncoder.encode(value, "UTF-8")
                    .replace("+", "%20");
        } catch (java.io.UnsupportedEncodingException e) {
            return value;
        }
    }

    /**
     * Ordered {source, url} lookups for one identifier. An arXiv DOI
     * (10.48550/arXiv.…) is DataCite-registered, not Crossref, so it
     * goes to the arXiv API first — Crossref 404s it.
     */
    public static List<String[]> metadataSources(String kind, String value) {
        List<String[]> sources = new ArrayList<>();
        String bare = normaliseIdentifier(value);
        switch (kind == null ? "" : kind) {
            case "DOI": {
                String arxiv = arxivIdFromDoi(bare);
                if (arxiv != null) {
                    sources.add(new String[]{"arXiv",
                            "https://export.arxiv.org/api/query?id_list="
                                    + urlEncode(canonicalArxivId(arxiv))});
                } else {
                    sources.add(new String[]{"Crossref",
                            "https://api.crossref.org/works/" + urlEncode(bare)});
                }
                sources.add(new String[]{"OpenAlex",
                        "https://api.openalex.org/works/https://doi.org/"
                                + urlEncode(bare)});
                break;
            }
            case "arXiv ID":
                sources.add(new String[]{"arXiv",
                        "https://export.arxiv.org/api/query?id_list="
                                + urlEncode(canonicalArxivId(bare))});
                break;
            case "ISBN": {
                String isbn = bare.replaceAll("[-\\s]", "");
                sources.add(new String[]{"Open Library",
                        "https://openlibrary.org/search.json?q=isbn:" + isbn
                                + "&fields=title,author_name,first_publish_year,"
                                + "publisher&limit=1"});
                sources.add(new String[]{"Google Books",
                        "https://www.googleapis.com/books/v1/volumes?q=isbn:"
                                + isbn});
                break;
            }
            case "PMID": {
                String pmid = bare.replaceAll("\\D", "");
                sources.add(new String[]{"PubMed",
                        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/"
                                + "efetch.fcgi?db=pubmed&id=" + pmid
                                + "&retmode=xml"});
                sources.add(new String[]{"PubMed",
                        "https://eutils.ncbi.nlm.nih.gov/entrez/eutils/"
                                + "esummary.fcgi?db=pubmed&id=" + pmid
                                + "&retmode=json"});
                break;
            }
            default:
                break;
        }
        return sources;
    }

    /** Parse one source response; null when it carries no title. */
    public static FetchedPaper parseMetadata(String source, String body,
                                             String kind, String value) {
        if (body == null || body.trim().isEmpty()) {
            return null;
        }
        FetchedPaper paper;
        switch (source == null ? "" : source) {
            case "Crossref":
                paper = parseCrossref(body);
                break;
            case "OpenAlex":
                paper = parseOpenAlex(body);
                break;
            case "arXiv":
                paper = parseArxiv(body);
                break;
            case "Open Library":
                paper = parseOpenLibrary(body);
                break;
            case "Google Books":
                paper = parseGoogleBooks(body);
                break;
            case "PubMed":
                paper = body.trim().startsWith("<")
                        ? parsePubMedXml(body) : parsePubMedJson(body, value);
                break;
            default:
                return null;
        }
        if (paper == null || paper.title.trim().isEmpty()) {
            return null;
        }
        paper.source = source;
        String[] doiAndUrl = storedDoiAndUrl(kind, value);
        if (paper.doi.isEmpty()) {
            paper.doi = doiAndUrl[0];
        }
        if (paper.url.isEmpty()) {
            paper.url = doiAndUrl[1];
        }
        return paper;
    }

    /** "Ashish Vaswani" -> "Vaswani, Ashish" (already-comma kept). */
    static String familyGiven(String name) {
        String clean = clean(name);
        if (clean.isEmpty() || clean.contains(",")) {
            return clean;
        }
        int space = clean.lastIndexOf(' ');
        if (space <= 0) {
            return clean;
        }
        return clean.substring(space + 1) + ", " + clean.substring(0, space);
    }

    private static FetchedPaper parseCrossref(String body) {
        Map<String, Object> root = asMap(parseJson(body));
        Map<String, Object> message = asMap(root.get("message"));
        if (message.isEmpty()) {
            message = root;
        }
        FetchedPaper paper = new FetchedPaper();
        paper.title = clean(firstString(message.get("title")));
        List<String> authors = new ArrayList<>();
        for (Object entry : asList(message.get("author"))) {
            Map<String, Object> author = asMap(entry);
            String family = clean(asString(author.get("family")));
            String given = clean(asString(author.get("given")));
            if (!family.isEmpty()) {
                authors.add(given.isEmpty() ? family : family + ", " + given);
            } else if (!clean(asString(author.get("name"))).isEmpty()) {
                authors.add(familyGiven(asString(author.get("name"))));
            }
        }
        paper.authors = String.join("; ", authors);
        paper.venue = clean(firstString(message.get("container-title")));
        paper.doi = clean(asString(message.get("DOI")));
        paper.year = crossrefYear(message);
        paper.abstractText = clean(stripTags(asString(message.get("abstract"))));
        String type = asString(message.get("type"));
        paper.type = type.isEmpty() ? "journal-article" : type;
        return paper;
    }

    private static String crossrefYear(Map<String, Object> message) {
        for (String key : new String[]{"published", "issued",
                "published-print", "published-online", "created"}) {
            Map<String, Object> date = asMap(message.get(key));
            List<Object> parts = asList(date.get("date-parts"));
            if (!parts.isEmpty()) {
                List<Object> first = asList(parts.get(0));
                if (!first.isEmpty() && first.get(0) instanceof Number) {
                    return String.valueOf(((Number) first.get(0)).intValue());
                }
            }
            String dateTime = asString(date.get("date-time"));
            if (dateTime.length() >= 4) {
                return dateTime.substring(0, 4);
            }
        }
        return "";
    }

    private static FetchedPaper parseOpenAlex(String body) {
        Map<String, Object> work = asMap(parseJson(body));
        FetchedPaper paper = new FetchedPaper();
        paper.title = clean(asString(work.get("title")));
        if (paper.title.isEmpty()) {
            paper.title = clean(asString(work.get("display_name")));
        }
        List<String> authors = new ArrayList<>();
        for (Object entry : asList(work.get("authorships"))) {
            Map<String, Object> author = asMap(asMap(entry).get("author"));
            String name = clean(asString(author.get("display_name")));
            if (!name.isEmpty()) {
                authors.add(familyGiven(name));
            }
        }
        paper.authors = String.join("; ", authors);
        Object year = work.get("publication_year");
        if (year instanceof Number) {
            paper.year = String.valueOf(((Number) year).intValue());
        }
        Map<String, Object> location = asMap(work.get("primary_location"));
        Map<String, Object> venue = asMap(location.get("source"));
        paper.venue = clean(asString(venue.get("display_name")));
        paper.doi = normaliseIdentifier(asString(work.get("doi")));
        String type = asString(work.get("type"));
        paper.type = "article".equals(type) ? "journal-article"
                : (type.isEmpty() ? "journal-article" : type);
        paper.abstractText = openAlexAbstract(
                asMap(work.get("abstract_inverted_index")));
        return paper;
    }

    private static String openAlexAbstract(Map<String, Object> index) {
        if (index.isEmpty()) {
            return "";
        }
        Map<Integer, String> words = new java.util.TreeMap<>();
        for (Map.Entry<String, Object> entry : index.entrySet()) {
            for (Object position : asList(entry.getValue())) {
                if (position instanceof Number) {
                    words.put(((Number) position).intValue(), entry.getKey());
                }
            }
        }
        return String.join(" ", words.values());
    }

    private static FetchedPaper parseArxiv(String body) {
        int entryStart = body.indexOf("<entry>");
        if (entryStart < 0) {
            return null;
        }
        String entry = body.substring(entryStart);
        FetchedPaper paper = new FetchedPaper();
        paper.title = clean(xmlText(entry, "title"));
        paper.abstractText = clean(xmlText(entry, "summary"));
        String published = xmlText(entry, "published");
        paper.year = published.length() >= 4 ? published.substring(0, 4) : "";
        List<String> authors = new ArrayList<>();
        Matcher matcher = Pattern.compile(
                "<author>\\s*<name>(.*?)</name>", Pattern.DOTALL).matcher(entry);
        while (matcher.find()) {
            authors.add(familyGiven(unescapeXml(matcher.group(1))));
        }
        paper.authors = String.join("; ", authors);
        String idUrl = xmlText(entry, "id");
        Matcher idMatcher = Pattern.compile("arxiv\\.org/abs/(.+)$").matcher(idUrl);
        if (idMatcher.find()) {
            String id = canonicalArxivId(idMatcher.group(1));
            paper.doi = "10.48550/arXiv." + id;
            paper.url = "https://arxiv.org/abs/" + id;
        }
        paper.venue = "arXiv";
        paper.type = "preprint";
        return paper;
    }

    private static FetchedPaper parseOpenLibrary(String body) {
        Map<String, Object> root = asMap(parseJson(body));
        List<Object> docs = asList(root.get("docs"));
        if (docs.isEmpty()) {
            return null;
        }
        Map<String, Object> doc = asMap(docs.get(0));
        FetchedPaper paper = new FetchedPaper();
        paper.title = clean(asString(doc.get("title")));
        List<String> authors = new ArrayList<>();
        for (Object name : asList(doc.get("author_name"))) {
            authors.add(familyGiven(asString(name)));
        }
        paper.authors = String.join("; ", authors);
        Object year = doc.get("first_publish_year");
        if (year instanceof Number) {
            paper.year = String.valueOf(((Number) year).intValue());
        }
        paper.venue = clean(firstString(doc.get("publisher")));
        paper.type = "book";
        return paper;
    }

    private static FetchedPaper parseGoogleBooks(String body) {
        Map<String, Object> root = asMap(parseJson(body));
        List<Object> items = asList(root.get("items"));
        if (items.isEmpty()) {
            return null;
        }
        Map<String, Object> info = asMap(asMap(items.get(0)).get("volumeInfo"));
        FetchedPaper paper = new FetchedPaper();
        paper.title = clean(asString(info.get("title")));
        String subtitle = clean(asString(info.get("subtitle")));
        if (!subtitle.isEmpty() && !paper.title.isEmpty()) {
            paper.title = paper.title + ": " + subtitle;
        }
        List<String> authors = new ArrayList<>();
        for (Object name : asList(info.get("authors"))) {
            authors.add(familyGiven(asString(name)));
        }
        paper.authors = String.join("; ", authors);
        paper.year = firstYear(asString(info.get("publishedDate")), null);
        paper.venue = clean(asString(info.get("publisher")));
        paper.abstractText = clean(asString(info.get("description")));
        paper.type = "book";
        return paper;
    }

    private static FetchedPaper parsePubMedXml(String body) {
        FetchedPaper paper = new FetchedPaper();
        paper.title = clean(stripTags(xmlText(body, "ArticleTitle")));
        List<String> abstracts = new ArrayList<>();
        Matcher abstractMatcher = Pattern.compile(
                "<AbstractText[^>]*>(.*?)</AbstractText>", Pattern.DOTALL)
                .matcher(body);
        while (abstractMatcher.find()) {
            abstracts.add(clean(stripTags(unescapeXml(abstractMatcher.group(1)))));
        }
        paper.abstractText = String.join(" ", abstracts);
        List<String> authors = new ArrayList<>();
        Matcher authorMatcher = Pattern.compile(
                "<Author[^>]*>(.*?)</Author>", Pattern.DOTALL).matcher(body);
        while (authorMatcher.find()) {
            String block = authorMatcher.group(1);
            String last = clean(xmlText(block, "LastName"));
            String fore = clean(xmlText(block, "ForeName"));
            if (fore.isEmpty()) {
                fore = clean(xmlText(block, "Initials"));
            }
            if (!last.isEmpty()) {
                authors.add(fore.isEmpty() ? last : last + ", " + fore);
            } else {
                String collective = clean(xmlText(block, "CollectiveName"));
                if (!collective.isEmpty()) {
                    authors.add(collective);
                }
            }
        }
        paper.authors = String.join("; ", authors);
        int journalStart = body.indexOf("<Journal>");
        if (journalStart >= 0) {
            paper.venue = clean(xmlText(body.substring(journalStart), "Title"));
        }
        // Publication year lives in the journal issue's PubDate;
        // the first <Year> in the record is DateCompleted instead.
        int pubDateStart = body.indexOf("<PubDate>");
        String pubDate = pubDateStart >= 0
                ? body.substring(pubDateStart) : body;
        paper.year = firstYear(xmlText(pubDate, "MedlineDate"),
                xmlText(pubDate, "Year"));
        Matcher doiMatcher = Pattern.compile(
                "(?:EIdType|IdType)=\"doi\"[^>]*>([^<]+)<").matcher(body);
        if (doiMatcher.find()) {
            paper.doi = clean(doiMatcher.group(1));
        }
        paper.type = "journal-article";
        return paper;
    }

    private static FetchedPaper parsePubMedJson(String body, String pmid) {
        Map<String, Object> root = asMap(parseJson(body));
        Map<String, Object> result = asMap(root.get("result"));
        Map<String, Object> record = asMap(result.get(
                pmid == null ? "" : pmid.replaceAll("\\D", "")));
        if (record.isEmpty()) {
            return null;
        }
        FetchedPaper paper = new FetchedPaper();
        paper.title = clean(asString(record.get("title")));
        List<String> authors = new ArrayList<>();
        for (Object entry : asList(record.get("authors"))) {
            String name = clean(asString(asMap(entry).get("name")));
            if (!name.isEmpty()) {
                authors.add(familyGiven(name));
            }
        }
        paper.authors = String.join("; ", authors);
        paper.year = firstYear(asString(record.get("pubdate")), null);
        paper.venue = clean(asString(record.get("fulljournalname")));
        for (Object entry : asList(record.get("articleids"))) {
            Map<String, Object> id = asMap(entry);
            if ("doi".equals(asString(id.get("idtype")))) {
                paper.doi = clean(asString(id.get("value")));
            }
        }
        paper.type = "journal-article";
        return paper;
    }

    private static String stripTags(String value) {
        return value == null ? "" : value.replaceAll("<[^>]+>", " ");
    }

    private static String xmlText(String xml, String tag) {
        Matcher matcher = Pattern.compile(
                "<" + tag + "(?:\\s[^>]*)?>(.*?)</" + tag + ">", Pattern.DOTALL)
                .matcher(xml);
        return matcher.find() ? unescapeXml(matcher.group(1)) : "";
    }

    private static String unescapeXml(String value) {
        return value.replace("&lt;", "<").replace("&gt;", ">")
                .replace("&quot;", "\"").replace("&apos;", "'")
                .replace("&#39;", "'").replace("&amp;", "&");
    }

    // ---------------------------------------------------- mini JSON
    //
    // Enough JSON for the metadata/release APIs (objects, arrays,
    // strings, numbers, booleans, null) without org.json, whose
    // Android stub throws in JVM unit tests.

    static Object parseJson(String text) {
        if (text == null) {
            return null;
        }
        int[] pos = {0};
        Object value = parseJsonValue(text, pos);
        return value;
    }

    private static void skipJsonSpace(String text, int[] pos) {
        while (pos[0] < text.length()
                && Character.isWhitespace(text.charAt(pos[0]))) {
            pos[0]++;
        }
    }

    private static Object parseJsonValue(String text, int[] pos) {
        skipJsonSpace(text, pos);
        if (pos[0] >= text.length()) {
            return null;
        }
        char c = text.charAt(pos[0]);
        if (c == '{') {
            pos[0]++;
            Map<String, Object> map = new LinkedHashMap<>();
            skipJsonSpace(text, pos);
            if (pos[0] < text.length() && text.charAt(pos[0]) == '}') {
                pos[0]++;
                return map;
            }
            while (pos[0] < text.length()) {
                skipJsonSpace(text, pos);
                Object key = parseJsonValue(text, pos);
                skipJsonSpace(text, pos);
                if (pos[0] < text.length() && text.charAt(pos[0]) == ':') {
                    pos[0]++;
                }
                map.put(String.valueOf(key), parseJsonValue(text, pos));
                skipJsonSpace(text, pos);
                if (pos[0] < text.length() && text.charAt(pos[0]) == ',') {
                    pos[0]++;
                    continue;
                }
                if (pos[0] < text.length() && text.charAt(pos[0]) == '}') {
                    pos[0]++;
                }
                break;
            }
            return map;
        }
        if (c == '[') {
            pos[0]++;
            List<Object> list = new ArrayList<>();
            skipJsonSpace(text, pos);
            if (pos[0] < text.length() && text.charAt(pos[0]) == ']') {
                pos[0]++;
                return list;
            }
            while (pos[0] < text.length()) {
                list.add(parseJsonValue(text, pos));
                skipJsonSpace(text, pos);
                if (pos[0] < text.length() && text.charAt(pos[0]) == ',') {
                    pos[0]++;
                    continue;
                }
                if (pos[0] < text.length() && text.charAt(pos[0]) == ']') {
                    pos[0]++;
                }
                break;
            }
            return list;
        }
        if (c == '"') {
            pos[0]++;
            StringBuilder out = new StringBuilder();
            while (pos[0] < text.length()) {
                char ch = text.charAt(pos[0]++);
                if (ch == '"') {
                    break;
                }
                if (ch == '\\' && pos[0] < text.length()) {
                    char esc = text.charAt(pos[0]++);
                    switch (esc) {
                        case 'n':
                            out.append('\n');
                            break;
                        case 'r':
                            out.append('\r');
                            break;
                        case 't':
                            out.append('\t');
                            break;
                        case 'b':
                            out.append('\b');
                            break;
                        case 'f':
                            out.append('\f');
                            break;
                        case 'u':
                            if (pos[0] + 4 <= text.length()) {
                                out.append((char) Integer.parseInt(
                                        text.substring(pos[0], pos[0] + 4), 16));
                                pos[0] += 4;
                            }
                            break;
                        default:
                            out.append(esc);
                            break;
                    }
                } else {
                    out.append(ch);
                }
            }
            return out.toString();
        }
        int start = pos[0];
        while (pos[0] < text.length()
                && ",}] \t\r\n".indexOf(text.charAt(pos[0])) < 0) {
            pos[0]++;
        }
        String literal = text.substring(start, pos[0]);
        if ("true".equals(literal)) {
            return Boolean.TRUE;
        }
        if ("false".equals(literal)) {
            return Boolean.FALSE;
        }
        if ("null".equals(literal) || literal.isEmpty()) {
            return null;
        }
        try {
            return Double.parseDouble(literal);
        } catch (NumberFormatException e) {
            return literal;
        }
    }

    @SuppressWarnings("unchecked")
    private static Map<String, Object> asMap(Object value) {
        return value instanceof Map
                ? (Map<String, Object>) value : new LinkedHashMap<>();
    }

    @SuppressWarnings("unchecked")
    private static List<Object> asList(Object value) {
        return value instanceof List
                ? (List<Object>) value : new ArrayList<>();
    }

    private static String asString(Object value) {
        return value instanceof String ? (String) value : "";
    }

    private static String firstString(Object value) {
        List<Object> list = asList(value);
        return list.isEmpty() ? asString(value) : asString(list.get(0));
    }

    // ------------------------------------------------- update check

    /** One GitHub release, with its Android APK asset when present. */
    public static final class ReleaseInfo {
        public String tag = "";
        public String name = "";
        public String htmlUrl = "";
        public String notes = "";
        public boolean prerelease = false;
        public String apkName = "";
        public String apkUrl = "";
        public long apkSize = -1;
        /** "sha256:<hex>" as the GitHub API reports it, or "". */
        public String apkDigest = "";

        public String version() {
            return tag.replaceFirst("(?i)^v", "");
        }
    }

    public static final String RELEASES_API_URL =
            "https://api.github.com/repos/Zul-Qarnain/scholara/releases"
                    + "?per_page=10";
    public static final String RELEASES_PAGE_URL =
            "https://github.com/Zul-Qarnain/scholara/releases";

    /**
     * Compare "0.1.0-alpha.9"-style versions (optional leading v):
     * numeric core first, a release beats its prereleases, and
     * alpha.N / beta.N / rc.N order by stage then number.
     */
    public static int compareVersions(String a, String b) {
        String[] left = splitVersion(a);
        String[] right = splitVersion(b);
        String[] leftCore = left[0].split("\\.");
        String[] rightCore = right[0].split("\\.");
        int length = Math.max(leftCore.length, rightCore.length);
        for (int i = 0; i < length; i++) {
            int l = i < leftCore.length ? parseIntOrZero(leftCore[i]) : 0;
            int r = i < rightCore.length ? parseIntOrZero(rightCore[i]) : 0;
            if (l != r) {
                return Integer.compare(l, r);
            }
        }
        if (left[1].isEmpty() && right[1].isEmpty()) {
            return 0;
        }
        if (left[1].isEmpty()) {
            return 1;
        }
        if (right[1].isEmpty()) {
            return -1;
        }
        String[] leftPre = left[1].split("[.-]");
        String[] rightPre = right[1].split("[.-]");
        int preLength = Math.max(leftPre.length, rightPre.length);
        for (int i = 0; i < preLength; i++) {
            if (i >= leftPre.length) {
                return -1;
            }
            if (i >= rightPre.length) {
                return 1;
            }
            int byStage = Integer.compare(stageRank(leftPre[i]),
                    stageRank(rightPre[i]));
            if (byStage != 0) {
                return byStage;
            }
            if (leftPre[i].matches("\\d+") && rightPre[i].matches("\\d+")) {
                int byNumber = Integer.compare(
                        parseIntOrZero(leftPre[i]), parseIntOrZero(rightPre[i]));
                if (byNumber != 0) {
                    return byNumber;
                }
            } else {
                int byText = leftPre[i].compareToIgnoreCase(rightPre[i]);
                if (byText != 0) {
                    return byText;
                }
            }
        }
        return 0;
    }

    private static String[] splitVersion(String version) {
        String value = version == null ? ""
                : version.trim().replaceFirst("(?i)^v", "");
        int dash = value.indexOf('-');
        if (dash < 0) {
            return new String[]{value, ""};
        }
        return new String[]{value.substring(0, dash),
                value.substring(dash + 1)};
    }

    private static int stageRank(String part) {
        String lower = part.toLowerCase(Locale.ROOT);
        if (lower.startsWith("alpha")) {
            return 0;
        }
        if (lower.startsWith("beta")) {
            return 1;
        }
        if (lower.startsWith("rc")) {
            return 2;
        }
        return 3;
    }

    private static int parseIntOrZero(String value) {
        try {
            return Integer.parseInt(value.replaceAll("\\D", ""));
        } catch (NumberFormatException e) {
            return 0;
        }
    }

    /** All non-draft releases in a GitHub list response, newest first. */
    public static List<ReleaseInfo> parseGitHubReleases(String body) {
        List<ReleaseInfo> releases = new ArrayList<>();
        for (Object entry : asList(parseJson(body))) {
            Map<String, Object> release = asMap(entry);
            if (Boolean.TRUE.equals(release.get("draft"))) {
                continue;
            }
            ReleaseInfo info = new ReleaseInfo();
            info.tag = clean(asString(release.get("tag_name")));
            info.name = clean(asString(release.get("name")));
            info.htmlUrl = asString(release.get("html_url"));
            info.notes = asString(release.get("body"));
            info.prerelease = Boolean.TRUE.equals(release.get("prerelease"));
            if (info.tag.isEmpty()) {
                continue;
            }
            ReleaseInfo fallbackApk = null;
            for (Object assetEntry : asList(release.get("assets"))) {
                Map<String, Object> asset = asMap(assetEntry);
                String name = asString(asset.get("name"));
                if (!name.toLowerCase(Locale.ROOT).endsWith(".apk")) {
                    continue;
                }
                ReleaseInfo candidate = new ReleaseInfo();
                candidate.apkName = name;
                candidate.apkUrl = asString(asset.get("browser_download_url"));
                Object size = asset.get("size");
                candidate.apkSize = size instanceof Number
                        ? ((Number) size).longValue() : -1;
                candidate.apkDigest = asString(asset.get("digest"));
                String lower = name.toLowerCase(Locale.ROOT);
                if (lower.contains("arm64") || lower.contains("aarch64")
                        || lower.contains("universal")) {
                    fallbackApk = candidate;
                    break;
                }
                if (fallbackApk == null) {
                    fallbackApk = candidate;
                }
            }
            if (fallbackApk != null) {
                info.apkName = fallbackApk.apkName;
                info.apkUrl = fallbackApk.apkUrl;
                info.apkSize = fallbackApk.apkSize;
                info.apkDigest = fallbackApk.apkDigest;
            }
            releases.add(info);
        }
        releases.sort((a, b) -> compareVersions(b.version(), a.version()));
        return releases;
    }

    /** The newest release strictly newer than {@code current}, or null. */
    public static ReleaseInfo newerRelease(String body, String current) {
        for (ReleaseInfo release : parseGitHubReleases(body)) {
            if (compareVersions(release.version(), current) > 0) {
                return release;
            }
        }
        return null;
    }

    // -------------------------------------------------------- backup

    public static final String BACKUP_FORMAT = "scholara-backup";
    public static final int BACKUP_VERSION = 1;
    /** Refuse absurd restore files instead of filling the phone. */
    public static final long MAX_BACKUP_BYTES = 64L * 1024 * 1024;

    /** manifest.json contents for one backup. */
    public static String backupManifest(String platform, String appVersion, long createdAtMs) {
        return "{\"format\":\"" + BACKUP_FORMAT + "\",\"version\":" + BACKUP_VERSION
                + ",\"platform\":" + jsonString(platform)
                + ",\"app_version\":" + jsonString(appVersion)
                + ",\"created_at_ms\":" + createdAtMs + "}";
    }

    /** True when a manifest.json body is a backup this build can read. */
    public static boolean isSupportedManifest(String manifestJson) {
        if (manifestJson == null) {
            return false;
        }
        String format = jsonStringField(manifestJson, "format");
        Matcher version = Pattern.compile("\"version\"\\s*:\\s*(\\d+)").matcher(manifestJson);
        return BACKUP_FORMAT.equals(format) && version.find()
                && Integer.parseInt(version.group(1)) == BACKUP_VERSION;
    }

    /**
     * Write a backup zip. Entries are STORED (uncompressed) so the iOS
     * build — which has no zip library — can read the same container
     * with its small stored-entry reader, and vice versa.
     */
    public static void writeBackup(OutputStream out, String manifestJson,
                                   Map<String, byte[]> entries) throws IOException {
        ZipOutputStream zip = new ZipOutputStream(out);
        writeStored(zip, "manifest.json", manifestJson.getBytes(StandardCharsets.UTF_8));
        for (Map.Entry<String, byte[]> entry : entries.entrySet()) {
            writeStored(zip, entry.getKey(), entry.getValue());
        }
        zip.finish();
        zip.flush();
    }

    private static void writeStored(ZipOutputStream zip, String name, byte[] data)
            throws IOException {
        ZipEntry entry = new ZipEntry(name);
        entry.setMethod(ZipEntry.STORED);
        entry.setSize(data.length);
        entry.setCompressedSize(data.length);
        java.util.zip.CRC32 crc = new java.util.zip.CRC32();
        crc.update(data);
        entry.setCrc(crc.getValue());
        zip.putNextEntry(entry);
        zip.write(data);
        zip.closeEntry();
    }

    /** Read every entry of a backup zip (stored or deflated). */
    public static Map<String, byte[]> readBackup(InputStream in) throws IOException {
        Map<String, byte[]> entries = new LinkedHashMap<>();
        ZipInputStream zip = new ZipInputStream(in);
        byte[] buffer = new byte[8192];
        long total = 0;
        ZipEntry entry;
        while ((entry = zip.getNextEntry()) != null) {
            ByteArrayOutputStream data = new ByteArrayOutputStream();
            int read;
            while ((read = zip.read(buffer)) > 0) {
                total += read;
                if (total > MAX_BACKUP_BYTES) {
                    throw new IOException("Backup is larger than 64 MB; refusing it.");
                }
                data.write(buffer, 0, read);
            }
            entries.put(entry.getName(), data.toByteArray());
        }
        return entries;
    }
}
