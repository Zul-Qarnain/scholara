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
import java.util.LinkedHashSet;
import java.util.Set;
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
            Pattern.compile("(?i)^(arxiv:)?(\\d{2})(\\d{2})\\.\\d{4,5}(v\\d+)?$");
    private static final Pattern ARXIV_OLD =
            Pattern.compile("(?i)^(arxiv:)?[a-z-]+(\\.[a-z]{2})?/(\\d{2})(\\d{2})\\d{3}(v\\d+)?$");
    private static final Pattern PMID = Pattern.compile("(?i)^(pmid[:\\s]*)?\\d{1,9}$");

    /**
     * Strip a pasted URL / prefix, leaving the bare identifier:
     * doi.org and dx.doi.org links (with or without scheme), "doi:",
     * arxiv.org/abs|pdf links, "arXiv:" (space allowed),
     * pubmed.ncbi.nlm.nih.gov links (trailing slash allowed),
     * "PMID 12345678" / "pmid:" and "ISBN 978-…" / "isbn:" prefixes.
     * Query strings and fragments on pasted URLs are dropped, as is
     * trailing sentence punctuation (including an unbalanced closing
     * bracket from a citation paste, e.g. "(doi:10.1000/xyz).").
     *
     * <p>A trailing ".pdf" is stripped only from an arxiv.org/pdf/ URL.
     * It is never stripped from a DOI: "10.1000/xyz.pdf" is a DOI whose
     * suffix happens to end in .pdf, and truncating it would fetch and
     * key a different (or no) paper.
     */
    public static String normaliseIdentifier(String raw) {
        if (raw == null) {
            return "";
        }
        String value = raw.replace("\uFEFF", "").trim();
        // Surrounding angle brackets from a pasted link.
        if (value.length() > 2 && value.startsWith("<") && value.endsWith(">")) {
            value = value.substring(1, value.length() - 1).trim();
        }
        // A citation paste may wrap the identifier in brackets:
        // "(doi:10.1000/xyz)." — drop the leading bracket too.
        while (value.startsWith("(") || value.startsWith("[")) {
            value = value.substring(1).trim();
        }
        boolean wasUrl = false;
        boolean wasArxivPdf = false;
        boolean wasPubmed = false;
        boolean wasArxiv = false;
        boolean wasIsbn = false;
        // Prefixes can stack ("doi:https://doi.org/…"), so loop.
        for (int pass = 0; pass < 4; pass++) {
            String before = value;
            if (value.matches("(?i)^https?://(www\\.)?arxiv\\.org/pdf/.*")
                    || value.matches("(?i)^(www\\.)?arxiv\\.org/pdf/.*")) {
                wasArxivPdf = true;
                wasArxiv = true;
                wasUrl = true;
            }
            if (value.matches("(?i)^(https?://)?(www\\.)?arxiv\\.org/(abs|pdf)/.*")) {
                wasArxiv = true;
                wasUrl = true;
            }
            if (value.matches("(?i)^(https?://)?pubmed\\.ncbi\\.nlm\\.nih\\.gov/.*")) {
                wasPubmed = true;
                wasUrl = true;
            }
            if (value.matches("(?i)^(https?://)?(dx\\.)?doi\\.org/.*")
                    || value.matches("(?i)^(https?://)?openlibrary\\.org/isbn/.*")) {
                wasUrl = true;
                if (value.toLowerCase(Locale.ROOT).contains("openlibrary.org/isbn/")) {
                    wasIsbn = true;
                }
            }
            value = value
                    .replaceFirst("(?i)^https?://(dx\\.)?doi\\.org/", "")
                    .replaceFirst("(?i)^(dx\\.)?doi\\.org/", "")
                    .replaceFirst("(?i)^doi:\\s*", "")
                    .replaceFirst("(?i)^https?://(www\\.)?arxiv\\.org/(abs|pdf)/", "")
                    .replaceFirst("(?i)^(www\\.)?arxiv\\.org/(abs|pdf)/", "")
                    .replaceFirst("(?i)^arxiv:\\s*", "")
                    .replaceFirst("(?i)^https?://pubmed\\.ncbi\\.nlm\\.nih\\.gov/", "")
                    .replaceFirst("(?i)^pubmed\\.ncbi\\.nlm\\.nih\\.gov/", "")
                    .replaceFirst("(?i)^https?://openlibrary\\.org/isbn/", "")
                    .replaceFirst("(?i)^openlibrary\\.org/isbn/", "")
                    .replaceFirst("(?i)^isbn(?:-1[03])?[:\\s]+", "")
                    .replaceFirst("(?i)^pmid[:\\s]+", "");
            if (value.equals(before)) {
                break;
            }
            value = value.trim();
        }
        if (wasUrl) {
            // "?download=1" / "#abstract" belong to the web page, not
            // to the identifier inside it.
            int cut = value.length();
            int query = value.indexOf('?');
            int fragment = value.indexOf('#');
            if (query >= 0) {
                cut = Math.min(cut, query);
            }
            if (fragment >= 0) {
                cut = Math.min(cut, fragment);
            }
            value = value.substring(0, cut);
        }
        if (wasArxivPdf) {
            value = value.replaceFirst("(?i)\\.pdf$", "");
        }
        if ((wasPubmed || wasArxiv || wasIsbn) && value.endsWith("/")) {
            value = value.substring(0, value.length() - 1);
        }
        // Trailing sentence punctuation. A closing bracket is dropped
        // only when unbalanced, so DOIs legitimately ending in ")"
        // (balanced) survive.
        while (!value.isEmpty()) {
            char last = value.charAt(value.length() - 1);
            if (".,;:".indexOf(last) >= 0) {
                value = value.substring(0, value.length() - 1);
            } else if (last == ')' && countChar(value, ')') > countChar(value, '(')) {
                value = value.substring(0, value.length() - 1);
            } else if (last == ']' && countChar(value, ']') > countChar(value, '[')) {
                value = value.substring(0, value.length() - 1);
            } else {
                break;
            }
        }
        return value.trim();
    }

    private static int countChar(String value, char wanted) {
        int count = 0;
        for (int i = 0; i < value.length(); i++) {
            if (value.charAt(i) == wanted) {
                count++;
            }
        }
        return count;
    }

    /** True when the text is a syntactically valid DOI (prefixes allowed). */
    public static boolean isValidDoi(String raw) {
        return DOI.matcher(normaliseIdentifier(raw)).matches();
    }

    /**
     * The bare DOI for manual-entry/import fields, or "" when the text
     * is not a DOI at all — callers must not store "hello" as a DOI.
     */
    public static String normaliseDoi(String raw) {
        String value = normaliseIdentifier(raw);
        return DOI.matcher(value).matches() ? value : "";
    }

    /** arXiv id inside a 10.48550/arXiv.<id> DOI, or null. */
    public static String arxivIdFromDoi(String doi) {
        if (doi == null) {
            return null;
        }
        Matcher matcher = Pattern.compile("(?i)^10\\.48550/arxiv\\.(.+)$")
                .matcher(normaliseIdentifier(doi));
        return matcher.matches() ? matcher.group(1) : null;
    }

    /** Bare arXiv id: no "arXiv:" prefix, no version suffix. */
    public static String canonicalArxivId(String value) {
        return normaliseIdentifier(value)
                .replaceFirst("(?i)^arxiv:\\s*", "")
                .replaceFirst("(?i)v\\d+$", "");
    }

    /** Digits/X of an ISBN with hyphens, spaces and prefix removed. */
    public static String cleanIsbn(String value) {
        return normaliseIdentifier(value).replaceAll("[-\\s]", "")
                .toUpperCase(Locale.ROOT);
    }

    /** True for a checksum-valid ISBN-10 or ISBN-13 (prefix allowed). */
    public static boolean isValidIsbn(String raw) {
        return isIsbn(normaliseIdentifier(raw));
    }

    /** ISBN-10 -> its 978- ISBN-13, or null when not a valid ISBN-10. */
    public static String isbn10To13(String value) {
        String isbn = cleanIsbn(value);
        if (!isbn.matches("\\d{9}[\\dX]") || !isIsbn(isbn)) {
            return null;
        }
        String core = "978" + isbn.substring(0, 9);
        int sum = 0;
        for (int i = 0; i < 12; i++) {
            int d = core.charAt(i) - '0';
            sum += (i % 2 == 0) ? d : d * 3;
        }
        return core + ((10 - (sum % 10)) % 10);
    }

    /**
     * ISBN-13 -> ISBN-10, or null. Only 978- ISBN-13s have an ISBN-10
     * equivalent; 979- (and other) prefixes do not.
     */
    public static String isbn13To10(String value) {
        String isbn = cleanIsbn(value);
        if (!isbn.matches("\\d{13}") || !isbn.startsWith("978") || !isIsbn(isbn)) {
            return null;
        }
        String core = isbn.substring(3, 12);
        int sum = 0;
        for (int i = 0; i < 9; i++) {
            sum += (core.charAt(i) - '0') * (10 - i);
        }
        int check = (11 - (sum % 11)) % 11;
        return core + (check == 10 ? "X" : String.valueOf(check));
    }

    /** Canonical ISBN for keying: the ISBN-13 form when one exists. */
    public static String canonicalIsbn(String value) {
        String isbn = cleanIsbn(value);
        String as13 = isbn10To13(isbn);
        return as13 != null ? as13 : isbn;
    }

    /** PMID with leading zeros removed ("000123" -> "123"). */
    public static String canonicalPmid(String value) {
        String digits = normaliseIdentifier(value).replaceAll("\\D", "");
        String stripped = digits.replaceFirst("^0+(?=\\d)", "");
        return stripped;
    }

    /**
     * Duplicate-detection key for an identifier, or null when the kind
     * is unknown. DOIs compare case-insensitively; the arXiv DOI and
     * the bare arXiv id are the same paper, so both map to one key;
     * ISBN-10 and its ISBN-13 map to the ISBN-13 key; PMID leading
     * zeros do not matter.
     */
    public static String identifierKey(String kind, String value) {
        Set<String> keys = identifierKeys(kind, value);
        if (keys.isEmpty()) {
            return null;
        }
        // The arXiv key is the canonical one for an arXiv DOI, so the
        // single-key form keeps colliding with a bare arXiv id.
        for (String key : keys) {
            if (key.startsWith("arxiv:")) {
                return key;
            }
        }
        for (String key : keys) {
            if (key.startsWith("isbn:") && key.length() == 5 + 13) {
                return key;
            }
        }
        return keys.iterator().next();
    }

    /**
     * Every duplicate-detection key one identifier yields. An arXiv
     * DOI yields both its DOI key and its arXiv key; an ISBN yields
     * both the ISBN-10 and ISBN-13 keys when both forms exist, so a
     * record stored under either form blocks re-adding under the other.
     */
    public static Set<String> identifierKeys(String kind, String value) {
        Set<String> keys = new LinkedHashSet<>();
        if (kind == null || value == null) {
            return keys;
        }
        String bare = normaliseIdentifier(value);
        if (bare.isEmpty()) {
            return keys;
        }
        switch (kind) {
            case "DOI": {
                if (!DOI.matcher(bare).matches()) {
                    return keys;
                }
                keys.add("doi:" + bare.toLowerCase(Locale.ROOT));
                String arxiv = arxivIdFromDoi(bare);
                if (arxiv != null) {
                    keys.add("arxiv:" + canonicalArxivId(arxiv)
                            .toLowerCase(Locale.ROOT));
                }
                break;
            }
            case "arXiv ID":
                keys.add("arxiv:" + canonicalArxivId(bare).toLowerCase(Locale.ROOT));
                keys.add("doi:10.48550/arxiv."
                        + canonicalArxivId(bare).toLowerCase(Locale.ROOT));
                break;
            case "ISBN": {
                String isbn = cleanIsbn(bare);
                if (!isbn.isEmpty()) {
                    keys.add("isbn:" + isbn);
                    String as13 = isbn10To13(isbn);
                    if (as13 != null) {
                        keys.add("isbn:" + as13);
                    }
                    String as10 = isbn13To10(isbn);
                    if (as10 != null) {
                        keys.add("isbn:" + as10);
                    }
                }
                break;
            }
            case "PMID": {
                String pmid = canonicalPmid(bare);
                if (!pmid.isEmpty()) {
                    keys.add("pmid:" + pmid);
                }
                break;
            }
            default:
                break;
        }
        return keys;
    }

    /**
     * One duplicate key recoverable from a stored record's doi/url
     * pair, or null. Kept for existing callers; new code should use
     * {@link #storedIdentifierKeys(String, String)}, because one
     * record routinely carries several identifiers at once (a PubMed
     * paper with a DOI, an arXiv DOI plus its bare id, …).
     */
    public static String storedIdentifierKey(String doi, String url) {
        Set<String> keys = storedIdentifierKeys(doi, url);
        if (keys.isEmpty()) {
            return null;
        }
        for (String key : keys) {
            if (key.startsWith("arxiv:")) {
                return key;
            }
        }
        return keys.iterator().next();
    }

    /**
     * ALL duplicate keys a stored record yields, from its doi and url
     * fields together: the DOI (plus the arXiv id inside an arXiv
     * DOI), and whatever identifier the canonical URL carries
     * (arXiv abs/pdf including old-style hep-th/9901001, OpenLibrary
     * ISBN in both 10/13 forms, PubMed PMID, doi.org DOI).
     */
    public static Set<String> storedIdentifierKeys(String doi, String url) {
        return storedIdentifierKeys(doi, url, null, null, null);
    }

    /**
     * As {@link #storedIdentifierKeys(String, String)}, plus the
     * explicit isbn / pmid / arXiv-id fields some records carry.
     * Any argument may be null or empty.
     */
    public static Set<String> storedIdentifierKeys(String doi, String url,
                                                   String isbn, String pmid,
                                                   String arxivId) {
        Set<String> keys = new LinkedHashSet<>();
        if (doi != null && !doi.trim().isEmpty()) {
            keys.addAll(identifierKeys("DOI", doi));
        }
        if (isbn != null && !isbn.trim().isEmpty()) {
            keys.addAll(identifierKeys("ISBN", isbn));
        }
        if (pmid != null && !pmid.trim().isEmpty()) {
            keys.addAll(identifierKeys("PMID", pmid));
        }
        if (arxivId != null && !arxivId.trim().isEmpty()) {
            keys.addAll(identifierKeys("arXiv ID", arxivId));
        }
        if (url != null && !url.trim().isEmpty()) {
            String value = url.trim();
            Matcher arxiv = Pattern.compile(
                    "(?i)arxiv\\.org/(?:abs|pdf)/([^?#\\s]+)").matcher(value);
            if (arxiv.find()) {
                keys.addAll(identifierKeys("arXiv ID", arxiv.group(1)));
            }
            Matcher isbnUrl = Pattern.compile(
                    "(?i)openlibrary\\.org/isbn/([0-9Xx-]+)").matcher(value);
            if (isbnUrl.find()) {
                keys.addAll(identifierKeys("ISBN", isbnUrl.group(1)));
            }
            Matcher pmidUrl = Pattern.compile(
                    "(?i)pubmed\\.ncbi\\.nlm\\.nih\\.gov/(\\d+)").matcher(value);
            if (pmidUrl.find()) {
                keys.addAll(identifierKeys("PMID", pmidUrl.group(1)));
            }
            Matcher doiUrl = Pattern.compile(
                    "(?i)(?:dx\\.)?doi\\.org/(10\\.\\d{4,9}/[^?#\\s]+)")
                    .matcher(value);
            if (doiUrl.find()) {
                keys.addAll(identifierKeys("DOI", doiUrl.group(1)));
            }
        }
        return keys;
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
                String isbn = cleanIsbn(bare);
                return new String[]{"", "https://openlibrary.org/isbn/" + isbn};
            }
            case "PMID": {
                String pmid = canonicalPmid(bare);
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
        if (isArxivId(value)) {
            return "arXiv ID";
        }
        if (isIsbn(value)) {
            return "ISBN";
        }
        if (PMID.matcher(value).matches()
                && !canonicalPmid(value).isEmpty()
                && !"0".equals(canonicalPmid(value))) {
            return "PMID";
        }
        return null;
    }

    /**
     * arXiv id with a real month: new-style YYMM.NNNNN and old-style
     * archive/YYMMNNN both reject month 00 and 13+ ("9999.99999" is
     * not an arXiv id, however identifier-shaped it looks).
     */
    public static boolean isArxivId(String raw) {
        String value = normaliseIdentifier(raw);
        Matcher fresh = ARXIV_NEW.matcher(value);
        if (fresh.matches()) {
            return isMonth(fresh.group(3));
        }
        Matcher old = ARXIV_OLD.matcher(value);
        return old.matches() && isMonth(old.group(4));
    }

    private static boolean isMonth(String mm) {
        try {
            int month = Integer.parseInt(mm);
            return month >= 1 && month <= 12;
        } catch (NumberFormatException e) {
            return false;
        }
    }

    private static boolean isIsbn(String raw) {
        String digits = raw.replaceAll("(?i)^isbn(?:-1[03])?[:\\s]*", "")
                .replaceAll("[-\\s]", "").toUpperCase(Locale.ROOT);
        if (digits.matches("\\d{13}")) {
            int sum = 0;
            for (int i = 0; i < 13; i++) {
                int d = digits.charAt(i) - '0';
                sum += (i % 2 == 0) ? d : d * 3;
            }
            return sum % 10 == 0;
        }
        if (digits.matches("\\d{9}[\\dX]")) {
            int sum = 0;
            for (int i = 0; i < 10; i++) {
                char c = digits.charAt(i);
                int d = (c == 'X') ? 10 : c - '0';
                sum += d * (10 - i);
            }
            return sum % 11 == 0;
        }
        return false;
    }

    // ------------------------------------------------------ citations

    /** BibLaTeX entry type for a stored item type (either separator). */
    public static String biblatexType(String itemType) {
        String type = itemType == null ? ""
                : itemType.trim().toLowerCase(Locale.ROOT).replace('_', '-');
        switch (type) {
            case "journal-article":
            case "article":
                return "article";
            case "conference-paper":
            case "inproceedings":
            case "conference":
                return "inproceedings";
            case "book":
                return "book";
            case "book-section":
            case "inbook":
            case "incollection":
            case "chapter":
                return "incollection";
            case "thesis":
            case "phdthesis":
            case "mastersthesis":
                return "thesis";
            case "report":
            case "techreport":
                return "report";
            case "preprint":
            case "web-page":
            case "online":
                return "online";
            default:
                return "misc";
        }
    }

    /** Year for a citation, or "" when unknown/invalid (never "0"). */
    public static String citationYear(int year) {
        return (year > 0 && year < 10000) ? String.valueOf(year) : "";
    }

    /** Escape a field value for BibLaTeX braces. */
    public static String escapeBiblatex(String value) {
        if (value == null) {
            return "";
        }
        StringBuilder out = new StringBuilder();
        for (int i = 0; i < value.length(); i++) {
            char c = value.charAt(i);
            if ("\\{}&%$#_".indexOf(c) >= 0) {
                out.append('\\');
            }
            out.append(c);
        }
        return out.toString();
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
     *
     * <p>Parity rules (identical on iOS): the roles may live under a
     * {@code "colors"} object or at the top level; duplicate keys are
     * last-wins; a missing or wrong-typed {@code is_dark} is inferred
     * from the {@code app_bg} luminance instead of defaulting to dark
     * (so a light theme without the flag stays light); a malformed
     * {@code \\u} escape is a clean parse failure (null), never an
     * exception escaping to the caller.
     */
    public static ThemeData themeFromJson(String json) {
        if (json == null) {
            return null;
        }
        Map<String, Object> root = asMap(parseJson(json));
        if (root.isEmpty()) {
            return null;
        }
        Object nameValue = root.get("name");
        if (!(nameValue instanceof String)
                || ((String) nameValue).trim().isEmpty()) {
            return null;
        }
        ThemeData theme = new ThemeData();
        theme.name = ((String) nameValue)
                .replaceAll("^\\s+|\\s+$", "");
        Object colorsValue = root.get("colors");
        Map<String, Object> colors;
        if (colorsValue instanceof Map) {
            colors = asMap(colorsValue);
        } else if (colorsValue == null && root.keySet().stream()
                .anyMatch(role -> java.util.Arrays.asList(THEME_ROLES)
                        .contains(role))) {
            // Roles at the top level, no "colors" wrapper.
            colors = root;
        } else {
            return null;
        }
        for (String role : THEME_ROLES) {
            Object raw = colors.get(role);
            String hex = raw instanceof String ? normaliseHex((String) raw) : null;
            if (hex == null) {
                return null;
            }
            theme.colors.put(role, hex);
        }
        Object dark = root.get("is_dark");
        if (dark instanceof Boolean) {
            theme.isDark = (Boolean) dark;
        } else {
            // Infer from the background: relative luminance below
            // roughly mid-grey reads as a dark theme.
            theme.isDark = luminance(theme.colors.get("app_bg")) < 0.25;
        }
        return theme;
    }

    /**
     * Value of a simple {@code "key":"value"} string field, or null.
     * Duplicate keys are last-wins, matching the JSON parser above.
     */
    static String jsonStringField(String json, String key) {
        Matcher matcher = Pattern.compile(
                "\"" + Pattern.quote(key) + "\"\\s*:\\s*\"((?:[^\"\\\\]|\\\\.)*)\"")
                .matcher(json);
        String found = null;
        boolean any = false;
        while (matcher.find()) {
            found = matcher.group(1);
            any = true;
        }
        return any ? unescapeJson(found) : null;
    }

    public static String jsonString(String value) {
        if (value == null) {
            value = "";
        }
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
                case '\b':
                    out.append("\\b");
                    break;
                case '\f':
                    out.append("\\f");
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

    /** Unescape a JSON string body; null on a malformed escape. */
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
                    case 'b':
                        out.append('\b');
                        break;
                    case 'f':
                        out.append('\f');
                        break;
                    case 'u': {
                        if (i + 4 >= value.length()) {
                            return null;
                        }
                        try {
                            out.append((char) Integer.parseInt(
                                    value.substring(i + 1, i + 5), 16));
                        } catch (NumberFormatException e) {
                            return null;
                        }
                        i += 4;
                        break;
                    }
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
     * tags (comma separated)/type, plus isbn/pmid/arxiv/url when the
     * entry carries them (BibTeX eprint/isbn/pmid/url, RIS SN/UR) so
     * imported papers can be duplicate-matched. DOIs are normalised
     * (a doi.org URL becomes the bare DOI). Entries without a title
     * are skipped. A leading BOM is tolerated in both formats.
     */
    public static List<Map<String, String>> parseImport(String text) {
        if (text == null) {
            return new ArrayList<>();
        }
        String stripped = text.replace("\uFEFF", "");
        String trimmed = stripped.trim();
        if (trimmed.matches("(?s)TY\\s+-.*")
                || trimmed.contains("\nTY  -")) {
            return parseRis(stripped);
        }
        return parseBibtex(stripped);
    }

    /**
     * Duplicate keys for one parsed import entry, including a
     * title+year fallback key for identifier-less entries so that
     * re-importing the same file does not double the library.
     */
    public static Set<String> importKeys(Map<String, String> paper) {
        Set<String> keys = new LinkedHashSet<>();
        if (paper == null) {
            return keys;
        }
        keys.addAll(storedIdentifierKeys(paper.get("doi"), paper.get("url"),
                paper.get("isbn"), paper.get("pmid"), paper.get("arxiv")));
        if (keys.isEmpty()) {
            String title = clean(paper.get("title")).toLowerCase(Locale.ROOT)
                    .replaceAll("[^a-z0-9]+", " ").trim();
            if (!title.isEmpty()) {
                keys.add("title:" + title + "|" + clean(paper.get("year")));
            }
        }
        return keys;
    }

    /**
     * Split parsed import entries into the ones to insert: an entry
     * whose keys collide with {@code existingKeys} (the library's
     * keys, trashed papers included) or with an earlier entry in the
     * same batch is skipped. Skipped entries are appended to
     * {@code skippedOut} when non-null, so the caller can report
     * "Imported N, skipped M duplicates" honestly.
     */
    public static List<Map<String, String>> filterDuplicateImports(
            List<Map<String, String>> papers, Set<String> existingKeys,
            List<Map<String, String>> skippedOut) {
        List<Map<String, String>> kept = new ArrayList<>();
        Set<String> seen = new LinkedHashSet<>();
        if (existingKeys != null) {
            seen.addAll(existingKeys);
        }
        for (Map<String, String> paper : papers) {
            Set<String> keys = importKeys(paper);
            boolean duplicate = false;
            for (String key : keys) {
                if (seen.contains(key)) {
                    duplicate = true;
                    break;
                }
            }
            if (duplicate) {
                if (skippedOut != null) {
                    skippedOut.add(paper);
                }
            } else {
                kept.add(paper);
                seen.addAll(keys);
            }
        }
        return kept;
    }

    private static List<Map<String, String>> parseBibtex(String text) {
        List<Map<String, String>> papers = new ArrayList<>();
        Map<String, String> macros = new LinkedHashMap<>();
        // BibTeX's built-in month macros.
        String[] months = {"jan", "feb", "mar", "apr", "may", "jun",
                "jul", "aug", "sep", "oct", "nov", "dec"};
        String[] monthNames = {"January", "February", "March", "April",
                "May", "June", "July", "August", "September", "October",
                "November", "December"};
        for (int i = 0; i < months.length; i++) {
            macros.put(months[i], monthNames[i]);
        }
        int index = 0;
        while (true) {
            int at = text.indexOf('@', index);
            if (at < 0) {
                break;
            }
            int open = -1;
            char openChar = '{';
            for (int i = at + 1; i < text.length(); i++) {
                char c = text.charAt(i);
                if (c == '{' || c == '(') {
                    open = i;
                    openChar = c;
                    break;
                }
                if (!Character.isLetter(c) && !Character.isWhitespace(c)) {
                    break;
                }
            }
            if (open < 0) {
                index = at + 1;
                continue;
            }
            String type = text.substring(at + 1, open).trim()
                    .toLowerCase(Locale.ROOT);
            int end = matchingDelimiter(text, open, openChar);
            if (end < 0) {
                break;
            }
            String body = text.substring(open + 1, end);
            index = end + 1;
            if (type.equals("comment") || type.equals("preamble")) {
                continue;
            }
            if (type.equals("string")) {
                // @string{name = value} — remember it for expansion.
                Map<String, String> definitions = bibtexFields(body, macros, true);
                macros.putAll(definitions);
                continue;
            }
            Map<String, String> fields = bibtexFields(body, macros, false);
            String title = clean(fields.get("title"));
            if (title.isEmpty()) {
                continue;
            }
            Map<String, String> paper = new LinkedHashMap<>();
            paper.put("title", title);
            paper.put("authors", bibtexAuthors(fields.get("author")));
            paper.put("year", firstYear(fields.get("year"), fields.get("date")));
            paper.put("venue", clean(firstNonEmpty(fields.get("journaltitle"),
                    fields.get("journal"), fields.get("booktitle"),
                    fields.get("publisher"), fields.get("school"),
                    fields.get("institution"))));
            String url = clean(fields.get("url"));
            String doi = normaliseDoi(clean(fields.get("doi")));
            if (doi.isEmpty()) {
                doi = normaliseDoi(url);
            }
            String arxiv = "";
            String eprint = clean(fields.get("eprint"));
            String archive = clean(firstNonEmpty(fields.get("archiveprefix"),
                    fields.get("eprinttype"))).toLowerCase(Locale.ROOT);
            if (!eprint.isEmpty()
                    && (archive.isEmpty() || archive.contains("arxiv"))) {
                String candidate = canonicalArxivId(eprint);
                if (isArxivId(candidate)) {
                    arxiv = candidate;
                }
            }
            if (arxiv.isEmpty()) {
                String fromDoi = arxivIdFromDoi(doi);
                if (fromDoi != null) {
                    arxiv = canonicalArxivId(fromDoi);
                }
            }
            if (doi.isEmpty() && !arxiv.isEmpty()) {
                doi = "10.48550/arXiv." + arxiv;
            }
            String isbn = cleanIsbn(clean(fields.get("isbn")));
            String pmid = canonicalPmid(clean(fields.get("pmid")));
            if (url.isEmpty() && !arxiv.isEmpty()) {
                url = "https://arxiv.org/abs/" + arxiv;
            } else if (url.isEmpty() && !isbn.isEmpty()) {
                url = "https://openlibrary.org/isbn/" + isbn;
            } else if (url.isEmpty() && !pmid.isEmpty()) {
                url = "https://pubmed.ncbi.nlm.nih.gov/" + pmid + "/";
            } else if (url.isEmpty() && !doi.isEmpty()) {
                url = "https://doi.org/" + doi;
            }
            paper.put("doi", doi);
            paper.put("isbn", isbn);
            paper.put("pmid", pmid);
            paper.put("arxiv", arxiv);
            paper.put("url", url);
            paper.put("abstract", clean(fields.get("abstract")));
            paper.put("tags", clean(firstNonEmpty(fields.get("keywords"),
                    fields.get("tags"))).replace(';', ','));
            String mapped = bibtexType(type);
            if (!arxiv.isEmpty() && (type.equals("misc")
                    || type.equals("unpublished") || type.equals("online"))) {
                mapped = "preprint";
            }
            paper.put("type", mapped);
            papers.add(paper);
        }
        return papers;
    }

    /** "Family, Given and Family, Given" -> "Family, Given; …". */
    private static String bibtexAuthors(String raw) {
        if (raw == null || raw.trim().isEmpty()) {
            return "";
        }
        List<String> authors = new ArrayList<>();
        int depth = 0;
        int start = 0;
        for (int i = 0; i < raw.length(); i++) {
            char c = raw.charAt(i);
            if (c == '{') {
                depth++;
            } else if (c == '}') {
                depth = Math.max(0, depth - 1);
            } else if (depth == 0 && raw.regionMatches(true, i, " and ", 0, 5)) {
                authors.add(clean(raw.substring(start, i)));
                i += 4;
                start = i + 1;
            }
        }
        authors.add(clean(raw.substring(start)));
        authors.removeIf(String::isEmpty);
        return String.join("; ", authors);
    }

    /**
     * Index of the delimiter closing the one at {@code open}, or -1.
     * Braces inside quoted strings and escaped braces do not count,
     * so {@code title = "a } b"} does not end the entry early.
     */
    private static int matchingDelimiter(String text, int open, char openChar) {
        char closeChar = openChar == '(' ? ')' : '}';
        int depth = 0;
        int braceDepth = 0;
        boolean inQuote = false;
        for (int i = open; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == '\\') {
                i++;
                continue;
            }
            if (c == '"' && braceDepth <= (openChar == '{' ? 1 : 0)) {
                inQuote = !inQuote;
                continue;
            }
            if (inQuote) {
                continue;
            }
            if (c == '{') {
                braceDepth++;
                if (openChar == '{') {
                    depth++;
                }
            } else if (c == '}') {
                braceDepth = Math.max(0, braceDepth - 1);
                if (openChar == '{') {
                    depth--;
                    if (depth == 0) {
                        return i;
                    }
                }
            } else if (openChar == '(' && braceDepth == 0) {
                if (c == '(') {
                    depth++;
                } else if (c == ')') {
                    depth--;
                    if (depth == 0) {
                        return i;
                    }
                }
            }
        }
        return -1;
    }

    private static int matchingBrace(String text, int open) {
        return matchingDelimiter(text, open, '{');
    }

    /**
     * Fields of one BibTeX entry body. For a normal entry the citation
     * key before the first comma is skipped; for {@code @string} the
     * whole body is name = value pairs. Values may be braced, quoted,
     * bare numbers, macro names, or concatenations joined with '#'
     * ("Part " # suffix) — concatenation joins literally and macros
     * expand from {@code macros}.
     */
    private static Map<String, String> bibtexFields(String body,
                                                    Map<String, String> macros,
                                                    boolean isStringDef) {
        Map<String, String> fields = new LinkedHashMap<>();
        String rest = body;
        if (!isStringDef) {
            int comma = body.indexOf(',');
            if (comma < 0) {
                return fields;
            }
            rest = body.substring(comma + 1);
        }
        int i = 0;
        while (i < rest.length()) {
            while (i < rest.length() && (Character.isWhitespace(rest.charAt(i))
                    || rest.charAt(i) == ',')) {
                i++;
            }
            if (i >= rest.length()) {
                break;
            }
            int nameStart = i;
            while (i < rest.length()
                    && (Character.isLetterOrDigit(rest.charAt(i))
                    || rest.charAt(i) == '_' || rest.charAt(i) == '-')) {
                i++;
            }
            String name = rest.substring(nameStart, i).toLowerCase(Locale.ROOT);
            while (i < rest.length() && Character.isWhitespace(rest.charAt(i))) {
                i++;
            }
            if (name.isEmpty() || i >= rest.length() || rest.charAt(i) != '=') {
                // Not a field; skip to the next comma at brace depth 0.
                int depth = 0;
                while (i < rest.length()) {
                    char c = rest.charAt(i);
                    if (c == '{') {
                        depth++;
                    } else if (c == '}') {
                        depth = Math.max(0, depth - 1);
                    } else if (c == ',' && depth == 0) {
                        break;
                    }
                    i++;
                }
                continue;
            }
            i++; // '='
            StringBuilder value = new StringBuilder();
            boolean ok = true;
            while (true) {
                while (i < rest.length()
                        && Character.isWhitespace(rest.charAt(i))) {
                    i++;
                }
                if (i >= rest.length()) {
                    break;
                }
                char c = rest.charAt(i);
                if (c == '{') {
                    int end = matchingBrace(rest, i);
                    if (end < 0) {
                        ok = false;
                        break;
                    }
                    value.append(rest, i + 1, end);
                    i = end + 1;
                } else if (c == '"') {
                    int end = quotedEnd(rest, i);
                    if (end < 0) {
                        ok = false;
                        break;
                    }
                    value.append(rest, i + 1, end);
                    i = end + 1;
                } else {
                    int end = i;
                    while (end < rest.length()
                            && ",#".indexOf(rest.charAt(end)) < 0) {
                        end++;
                    }
                    String bare = rest.substring(i, end).trim();
                    String expanded = macros.get(bare.toLowerCase(Locale.ROOT));
                    value.append(expanded != null ? expanded : bare);
                    i = end;
                }
                while (i < rest.length()
                        && Character.isWhitespace(rest.charAt(i))) {
                    i++;
                }
                if (i < rest.length() && rest.charAt(i) == '#') {
                    i++;
                    continue;
                }
                break;
            }
            if (!ok) {
                break;
            }
            fields.put(name, value.toString());
        }
        return fields;
    }

    /**
     * Closing quote of a BibTeX quoted value: a quote at brace depth
     * above zero, or an escaped quote, does not end the value.
     */
    private static int quotedEnd(String text, int open) {
        int depth = 0;
        for (int i = open + 1; i < text.length(); i++) {
            char c = text.charAt(i);
            if (c == '\\') {
                i++;
            } else if (c == '{') {
                depth++;
            } else if (c == '}') {
                depth = Math.max(0, depth - 1);
            } else if (c == '"' && depth == 0) {
                return i;
            }
        }
        return -1;
    }

    private static String bibtexType(String type) {
        switch (type) {
            case "article":
                return "journal-article";
            case "inproceedings":
            case "conference":
                return "conference-paper";
            case "book":
                return "book";
            case "inbook":
            case "incollection":
                return "book-section";
            case "phdthesis":
            case "mastersthesis":
            case "thesis":
                return "thesis";
            case "techreport":
            case "report":
                return "report";
            case "online":
                return "web-page";
            case "misc":
            case "unpublished":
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
        String lastField = null;
        for (String rawLine : text.split("\\r?\\n")) {
            String line = rawLine.replace("\uFEFF", "");
            Matcher matcher = Pattern.compile("^([A-Z][A-Z0-9])\\s+-\\s?(.*)$")
                    .matcher(line);
            if (!matcher.matches()) {
                // Wrapped continuation of the previous field.
                if (paper != null && lastField != null
                        && !line.trim().isEmpty()
                        && (lastField.equals("abstract")
                        || lastField.equals("title"))) {
                    String existing = paper.getOrDefault(lastField, "");
                    paper.put(lastField, (existing + " " + line.trim()).trim());
                }
                continue;
            }
            String tag = matcher.group(1);
            String value = matcher.group(2).trim();
            if (tag.equals("TY")) {
                // A second TY before ER flushes the previous entry
                // instead of silently overwriting it.
                flushRis(papers, paper, authors, tags);
                paper = new LinkedHashMap<>();
                authors = new ArrayList<>();
                tags = new ArrayList<>();
                paper.put("type", risType(value));
                lastField = null;
            } else if (tag.equals("ER")) {
                // "ER  -" with no trailing space/value still ends it.
                flushRis(papers, paper, authors, tags);
                paper = null;
                authors = new ArrayList<>();
                tags = new ArrayList<>();
                lastField = null;
            } else if (paper != null) {
                switch (tag) {
                    case "TI":
                    case "T1":
                        // Repeated title: first non-empty wins.
                        if (clean(paper.get("title")).isEmpty()) {
                            paper.put("title", value);
                        }
                        lastField = "title";
                        break;
                    case "AU":
                    case "A1":
                        if (!value.isEmpty()) {
                            authors.add(value);
                        }
                        lastField = null;
                        break;
                    case "PY":
                        String py = firstYear(value, null);
                        if (!py.isEmpty()) {
                            paper.put("year", py);
                        }
                        lastField = null;
                        break;
                    case "Y1":
                    case "DA":
                        // Y1 never overwrites a good PY, and a Y1
                        // without a year changes nothing.
                        if (clean(paper.get("year")).isEmpty()) {
                            String y1 = firstYear(value, null);
                            if (!y1.isEmpty()) {
                                paper.put("year", y1);
                            }
                        }
                        lastField = null;
                        break;
                    case "JO":
                    case "JF":
                    case "T2":
                    case "PB":
                        if (!paper.containsKey("venue")) {
                            paper.put("venue", value);
                        }
                        lastField = null;
                        break;
                    case "DO":
                        paper.put("doi", normaliseDoi(value));
                        lastField = null;
                        break;
                    case "SN":
                        paper.put("isbn", cleanIsbn(value));
                        lastField = null;
                        break;
                    case "UR":
                        if (clean(paper.get("url")).isEmpty()) {
                            paper.put("url", value);
                        }
                        lastField = null;
                        break;
                    case "AB":
                    case "N2":
                        // Repeated abstract: append, do not replace.
                        String existing = paper.getOrDefault("abstract", "");
                        paper.put("abstract", existing.isEmpty()
                                ? value : existing + " " + value);
                        lastField = "abstract";
                        break;
                    case "KW":
                        if (!value.isEmpty()) {
                            tags.add(value);
                        }
                        lastField = null;
                        break;
                    default:
                        lastField = null;
                        break;
                }
            }
        }
        // Truncated final entry (no ER) is flushed, not dropped.
        flushRis(papers, paper, authors, tags);
        return papers;
    }

    private static void flushRis(List<Map<String, String>> papers,
                                 Map<String, String> paper,
                                 List<String> authors, List<String> tags) {
        if (paper == null || clean(paper.get("title")).isEmpty()) {
            return;
        }
        paper.put("title", clean(paper.get("title")));
        paper.put("authors", String.join("; ", authors));
        paper.put("tags", String.join(", ", tags));
        paper.putIfAbsent("year", "");
        paper.putIfAbsent("venue", "");
        paper.putIfAbsent("abstract", "");
        String url = clean(paper.get("url"));
        String doi = normaliseDoi(clean(paper.get("doi")));
        if (doi.isEmpty()) {
            doi = normaliseDoi(url);
        }
        String arxiv = "";
        String fromDoi = arxivIdFromDoi(doi);
        if (fromDoi != null) {
            arxiv = canonicalArxivId(fromDoi);
        } else {
            Matcher arxivUrl = Pattern.compile(
                    "(?i)arxiv\\.org/(?:abs|pdf)/([^?#\\s]+)").matcher(url);
            if (arxivUrl.find() && isArxivId(arxivUrl.group(1))) {
                arxiv = canonicalArxivId(arxivUrl.group(1));
            }
        }
        if (doi.isEmpty() && !arxiv.isEmpty()) {
            doi = "10.48550/arXiv." + arxiv;
        }
        String isbn = cleanIsbn(clean(paper.get("isbn")));
        String pmid = "";
        Matcher pmidUrl = Pattern.compile(
                "(?i)pubmed\\.ncbi\\.nlm\\.nih\\.gov/(\\d+)").matcher(url);
        if (pmidUrl.find()) {
            pmid = canonicalPmid(pmidUrl.group(1));
        }
        if (url.isEmpty() && !arxiv.isEmpty()) {
            url = "https://arxiv.org/abs/" + arxiv;
        } else if (url.isEmpty() && !isbn.isEmpty()) {
            url = "https://openlibrary.org/isbn/" + isbn;
        } else if (url.isEmpty() && !doi.isEmpty()) {
            url = "https://doi.org/" + doi;
        }
        paper.put("doi", doi);
        paper.put("isbn", isbn);
        paper.put("pmid", pmid);
        paper.put("arxiv", arxiv);
        paper.put("url", url);
        paper.putIfAbsent("type", "journal-article");
        papers.add(paper);
    }

    private static String risType(String type) {
        switch (type.toUpperCase(Locale.ROOT)) {
            case "JOUR":
                return "journal-article";
            case "CONF":
            case "CPAPER":
                return "conference-paper";
            case "BOOK":
                return "book";
            case "CHAP":
                return "book-section";
            case "THES":
                return "thesis";
            case "RPRT":
                return "report";
            case "ELEC":
            case "WEB":
                return "web-page";
            default:
                return "journal-article";
        }
    }

    private static String clean(String value) {
        if (value == null) {
            return "";
        }
        return value.replace("\\{", "\u0001").replace("\\}", "\u0002")
                .replace("{", "").replace("}", "")
                .replace("\u0001", "{").replace("\u0002", "}")
                .replaceAll("\\\\([&%$#_])", "$1")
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

    /**
     * First plausible year in the values: a standalone 4-digit year
     * (1000–2999). "12024" yields nothing, not "1202", and a bare
     * "0"/"99999" is not a year.
     */
    private static String firstYear(String... values) {
        for (String value : values) {
            if (value == null) {
                continue;
            }
            Matcher matcher = Pattern.compile(
                    "(?<!\\d)(1\\d{3}|2\\d{3})(?!\\d)").matcher(value);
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
        /** Identifiers the record itself carries (for re-checks). */
        public String isbn = "";
        public String pmid = "";
        public String arxivId = "";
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
                // OpenAlex takes the DOI in the path; the slash must
                // stay a slash, not %2F, or the lookup 404s.
                sources.add(new String[]{"OpenAlex",
                        "https://api.openalex.org/works/https://doi.org/"
                                + urlEncode(bare).replace("%2F", "/")});
                break;
            }
            case "arXiv ID":
                sources.add(new String[]{"arXiv",
                        "https://export.arxiv.org/api/query?id_list="
                                + urlEncode(canonicalArxivId(bare))});
                break;
            case "ISBN": {
                String isbn = cleanIsbn(bare);
                // Several hits, with their ISBN fields, so the parser
                // can verify a hit really is the requested book
                // instead of trusting the first fuzzy match.
                sources.add(new String[]{"Open Library",
                        "https://openlibrary.org/search.json?q=isbn:" + isbn
                                + "&fields=title,author_name,first_publish_year,"
                                + "publisher,isbn&limit=5"});
                sources.add(new String[]{"Google Books",
                        "https://www.googleapis.com/books/v1/volumes?q=isbn:"
                                + isbn + "&maxResults=5"});
                break;
            }
            case "PMID": {
                String pmid = canonicalPmid(bare);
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
                paper = parseArxiv(body, kind, value);
                break;
            case "Open Library":
                paper = parseOpenLibrary(body, value);
                break;
            case "Google Books":
                paper = parseGoogleBooks(body, value);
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
        paper.doi = normaliseDoi(paper.doi);
        String[] doiAndUrl = storedDoiAndUrl(kind, value);
        if (paper.doi.isEmpty()) {
            paper.doi = doiAndUrl[0];
        }
        if (paper.url.isEmpty()) {
            paper.url = doiAndUrl[1];
        }
        // Record every identifier we know, so the post-fetch
        // duplicate re-check can match on any of them.
        if ("ISBN".equals(kind) && paper.isbn.isEmpty()) {
            paper.isbn = cleanIsbn(value);
        }
        if ("PMID".equals(kind) && paper.pmid.isEmpty()) {
            paper.pmid = canonicalPmid(value);
        }
        if (paper.arxivId.isEmpty()) {
            String fromDoi = arxivIdFromDoi(paper.doi);
            if (fromDoi != null) {
                paper.arxivId = canonicalArxivId(fromDoi);
            } else if ("arXiv ID".equals(kind)) {
                paper.arxivId = canonicalArxivId(value);
            }
        }
        if ("0".equals(paper.year)) {
            paper.year = "";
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
        paper.doi = normaliseDoi(clean(asString(message.get("DOI"))));
        paper.isbn = cleanIsbn(firstString(message.get("ISBN")));
        paper.year = crossrefYear(message);
        paper.abstractText = clean(stripTags(asString(message.get("abstract"))));
        String type = asString(message.get("type"));
        paper.type = type.isEmpty() ? "journal-article" : type;
        return paper;
    }

    private static String crossrefYear(Map<String, Object> message) {
        // Publication dates only. The record "created" date is when
        // Crossref ingested it, not when it was published; using it
        // invents a year.
        for (String key : new String[]{"published", "issued",
                "published-print", "published-online"}) {
            Map<String, Object> date = asMap(message.get(key));
            List<Object> parts = asList(date.get("date-parts"));
            if (!parts.isEmpty()) {
                List<Object> first = asList(parts.get(0));
                if (!first.isEmpty() && first.get(0) instanceof Number) {
                    int year = ((Number) first.get(0)).intValue();
                    if (year > 0 && year < 10000) {
                        return String.valueOf(year);
                    }
                }
            }
            String dateTime = asString(date.get("date-time"));
            String year = firstYear(dateTime);
            if (!year.isEmpty()) {
                return year;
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
            int value = ((Number) year).intValue();
            if (value > 0 && value < 10000) {
                paper.year = String.valueOf(value);
            }
        }
        Map<String, Object> ids = asMap(work.get("ids"));
        Matcher pmidMatcher = Pattern.compile("(\\d+)")
                .matcher(asString(ids.get("pmid")));
        if (pmidMatcher.find()) {
            paper.pmid = canonicalPmid(pmidMatcher.group(1));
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

    private static FetchedPaper parseArxiv(String body, String kind,
                                           String value) {
        int entryStart = body.indexOf("<entry>");
        if (entryStart < 0) {
            return null;
        }
        String entry = body.substring(entryStart);
        FetchedPaper paper = new FetchedPaper();
        paper.title = clean(xmlText(entry, "title"));
        paper.abstractText = clean(xmlText(entry, "summary"));
        String idUrl = xmlText(entry, "id");
        // A bad id returns an entry titled "Error" (id .../api/errors);
        // that is not a paper and must never be inserted as one.
        if (paper.title.equalsIgnoreCase("Error")
                || idUrl.contains("/api/errors")
                || paper.abstractText.toLowerCase(Locale.ROOT)
                        .contains("incorrect id format")) {
            return null;
        }
        String published = xmlText(entry, "published");
        paper.year = firstYear(published);
        List<String> authors = new ArrayList<>();
        Matcher matcher = Pattern.compile(
                "<author>\\s*<name>(.*?)</name>", Pattern.DOTALL).matcher(entry);
        while (matcher.find()) {
            authors.add(familyGiven(unescapeXml(matcher.group(1))));
        }
        paper.authors = String.join("; ", authors);
        Matcher idMatcher = Pattern.compile("arxiv\\.org/abs/(.+)$").matcher(idUrl);
        if (idMatcher.find()) {
            String id = canonicalArxivId(idMatcher.group(1));
            paper.arxivId = id;
            paper.doi = "10.48550/arXiv." + id;
            paper.url = "https://arxiv.org/abs/" + id;
        }
        // The returned entry must be the id that was asked for.
        String requested = "arXiv ID".equals(kind)
                ? canonicalArxivId(value)
                : arxivIdFromDoi(normaliseIdentifier(value));
        if (requested != null && !paper.arxivId.isEmpty()
                && !canonicalArxivId(requested)
                        .equalsIgnoreCase(paper.arxivId)) {
            return null;
        }
        Matcher doiMatcher = Pattern.compile(
                "<arxiv:doi[^>]*>([^<]+)</arxiv:doi>").matcher(entry);
        if (doiMatcher.find()) {
            String journalDoi = normaliseDoi(doiMatcher.group(1));
            if (!journalDoi.isEmpty()) {
                // Journal DOI in the doi field, arXiv id in the URL:
                // the stored record then yields both duplicate keys.
                paper.doi = journalDoi;
            }
        }
        paper.venue = "arXiv";
        paper.type = "preprint";
        return paper;
    }

    /** True when a hit's ISBN list contains the requested ISBN (10 or 13). */
    private static boolean isbnMatches(String requested, List<Object> candidates) {
        Set<String> wanted = identifierKeys("ISBN", requested);
        for (Object candidate : candidates) {
            String isbn = candidate instanceof String
                    ? (String) candidate : asString(asMap(candidate).get("identifier"));
            for (String key : identifierKeys("ISBN", isbn)) {
                if (wanted.contains(key)) {
                    return true;
                }
            }
        }
        return false;
    }

    private static FetchedPaper parseOpenLibrary(String body, String requestedIsbn) {
        Map<String, Object> root = asMap(parseJson(body));
        // First hit that verifiably carries the requested ISBN. A hit
        // with no ISBN field, or a different ISBN, is not trusted:
        // a fuzzy search hit must not be stored as the requested book.
        for (Object entry : asList(root.get("docs"))) {
            Map<String, Object> doc = asMap(entry);
            if (!isbnMatches(requestedIsbn, asList(doc.get("isbn")))) {
                continue;
            }
            FetchedPaper paper = new FetchedPaper();
            paper.title = clean(asString(doc.get("title")));
            List<String> authors = new ArrayList<>();
            for (Object name : asList(doc.get("author_name"))) {
                authors.add(familyGiven(asString(name)));
            }
            paper.authors = String.join("; ", authors);
            Object year = doc.get("first_publish_year");
            if (year instanceof Number) {
                int value = ((Number) year).intValue();
                if (value > 0 && value < 10000) {
                    paper.year = String.valueOf(value);
                }
            }
            paper.venue = clean(firstString(doc.get("publisher")));
            paper.isbn = cleanIsbn(requestedIsbn);
            paper.type = "book";
            return paper;
        }
        return null;
    }

    private static FetchedPaper parseGoogleBooks(String body, String requestedIsbn) {
        Map<String, Object> root = asMap(parseJson(body));
        for (Object entry : asList(root.get("items"))) {
            Map<String, Object> info = asMap(asMap(entry).get("volumeInfo"));
            if (!isbnMatches(requestedIsbn,
                    asList(info.get("industryIdentifiers")))) {
                continue;
            }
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
            paper.isbn = cleanIsbn(requestedIsbn);
            paper.type = "book";
            return paper;
        }
        return null;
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
        // Publication year lives in the journal issue's PubDate.
        // With no PubDate there is no year: scanning the whole record
        // would pick up DateCompleted and invent one.
        int pubDateStart = body.indexOf("<PubDate>");
        if (pubDateStart >= 0) {
            String pubDate = body.substring(pubDateStart);
            int pubDateEnd = pubDate.indexOf("</PubDate>");
            if (pubDateEnd >= 0) {
                pubDate = pubDate.substring(0, pubDateEnd);
            }
            paper.year = firstYear(xmlText(pubDate, "Year"),
                    xmlText(pubDate, "MedlineDate"));
        }
        paper.pmid = canonicalPmid(xmlText(body, "PMID"));
        Matcher doiMatcher = Pattern.compile(
                "(?:EIdType|IdType)=\"doi\"[^>]*>([^<]+)<").matcher(body);
        if (doiMatcher.find()) {
            paper.doi = normaliseDoi(clean(doiMatcher.group(1)));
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
                paper.doi = normaliseDoi(clean(asString(id.get("value"))));
            }
            if ("pubmed".equals(asString(id.get("idtype")))) {
                paper.pmid = canonicalPmid(asString(id.get("value")));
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
        try {
            return parseJsonValue(text, pos);
        } catch (IllegalArgumentException e) {
            // Malformed JSON is a clean parse failure for every caller.
            return null;
        }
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
                        case 'u': {
                            if (pos[0] + 4 > text.length()) {
                                throw new IllegalArgumentException(
                                        "Truncated unicode escape");
                            }
                            try {
                                out.append((char) Integer.parseInt(
                                        text.substring(pos[0], pos[0] + 4), 16));
                            } catch (NumberFormatException e) {
                                throw new IllegalArgumentException(
                                        "Bad unicode escape", e);
                            }
                            pos[0] += 4;
                            break;
                        }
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
        Matcher version = Pattern.compile("\"version\"\\s*:\\s*(\\d+)")
                .matcher(manifestJson);
        String found = null;
        while (version.find()) {
            found = version.group(1);
        }
        return BACKUP_FORMAT.equals(format) && found != null
                && Integer.parseInt(found) == BACKUP_VERSION;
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
            if (entries.containsKey(entry.getName())) {
                throw new IOException("Backup contains duplicate entry "
                        + entry.getName() + "; refusing it.");
            }
            entries.put(entry.getName(), data.toByteArray());
        }
        return entries;
    }
}
