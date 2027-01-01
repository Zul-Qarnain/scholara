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

    /** Strip a doi.org URL / "doi:" prefix, leaving the bare identifier. */
    public static String normaliseIdentifier(String raw) {
        return raw.trim()
                .replaceFirst("(?i)^https?://(dx\\.)?doi\\.org/", "")
                .replaceFirst("(?i)^doi:\\s*", "");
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
