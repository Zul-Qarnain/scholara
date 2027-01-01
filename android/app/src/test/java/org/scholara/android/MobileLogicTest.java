package org.scholara.android;

import static org.junit.Assert.assertEquals;
import static org.junit.Assert.assertFalse;
import static org.junit.Assert.assertNotNull;
import static org.junit.Assert.assertNull;
import static org.junit.Assert.assertTrue;

import org.junit.Test;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Set;

/**
 * JVM tests for the pure-Java mobile logic: the exact code the phone
 * runs for theme JSON, BibTeX/RIS import, the backup container,
 * contrast and identifier recognition. All data is fake.
 */
public class MobileLogicTest {

    private static MobileLogic.ThemeData sampleTheme() {
        MobileLogic.ThemeData theme = new MobileLogic.ThemeData();
        theme.name = "Test Theme";
        theme.isDark = true;
        String[] hexes = {
                "#0A1018", "#0E1622", "#0B131E", "#141D2B", "#1E2C42",
                "#1D2A3D", "#E6EDF7", "#8397B0", "#5D708A", "#38BDF8",
                "#153043", "#7DD3FC", "#1A2637", "#24344A", "#0B1220",
                "#F2E4D4", "#16293B", "#06121C"};
        for (int i = 0; i < MobileLogic.THEME_ROLES.length; i++) {
            theme.colors.put(MobileLogic.THEME_ROLES[i], hexes[i]);
        }
        return theme;
    }

    @Test
    public void themeJsonRoundTripsExactShape() {
        String json = MobileLogic.themeToJson(sampleTheme());
        assertTrue(json.startsWith(
                "{\"name\":\"Test Theme\",\"is_dark\":true,\"colors\":{"
                        + "\"app_bg\":\"#0A1018\""));
        MobileLogic.ThemeData parsed = MobileLogic.themeFromJson(json);
        assertNotNull(parsed);
        assertEquals("Test Theme", parsed.name);
        assertTrue(parsed.isDark);
        assertEquals("#38BDF8", parsed.colors.get("accent"));
        assertEquals(18, parsed.colors.size());
        assertEquals(json, MobileLogic.themeToJson(parsed));
    }

    @Test
    public void themeJsonRejectsPartialOrInvalid() {
        assertNull(MobileLogic.themeFromJson(
                "{\"name\":\"X\",\"is_dark\":false,\"colors\":{\"app_bg\":\"#000000\"}}"));
        String badHex = MobileLogic.themeToJson(sampleTheme())
                .replace("#38BDF8", "blue");
        assertNull(MobileLogic.themeFromJson(badHex));
        assertNull(MobileLogic.themeFromJson("not json"));
        assertNull(MobileLogic.themeFromJson(null));
    }

    @Test
    public void hexValidationAndContrast() {
        assertEquals("#AABBCC", MobileLogic.normaliseHex("#abc"));
        assertEquals("#0A1018", MobileLogic.normaliseHex(" #0a1018 "));
        assertNull(MobileLogic.normaliseHex("0A1018"));
        assertNull(MobileLogic.normaliseHex("#12345"));
        assertTrue(MobileLogic.contrastRatio("#FFFFFF", "#000000") > 20.9);
        assertTrue(MobileLogic.contrastRatio("#777777", "#888888") < 2.0);
        // Midnight text on app background passes WCAG AA.
        assertTrue(MobileLogic.contrastRatio("#E6EDF7", "#0A1018") >= 4.5);
    }

    @Test
    public void identifiersRecognised() {
        assertEquals("DOI", MobileLogic.identifierKind("10.0000/example.alpha"));
        assertEquals("DOI", MobileLogic.identifierKind(
                "https://doi.org/10.0000/example.alpha"));
        assertEquals("arXiv ID", MobileLogic.identifierKind("arXiv:2401.01234v2"));
        assertEquals("ISBN", MobileLogic.identifierKind("978-0-13-468599-1"));
        assertEquals("PMID", MobileLogic.identifierKind("12345678"));
        assertNull(MobileLogic.identifierKind("not an identifier"));
        assertNull(MobileLogic.identifierKind("978-0-13-468599-2"));
    }

    @Test
    public void bibtexImportParsesEntries() {
        String bib = "@article{example2024alpha,\n"
                + "  author = {Example, Ada and Sample, Alan},\n"
                + "  title = {Example Paper {Alpha}},\n"
                + "  journaltitle = {Journal of Example Studies},\n"
                + "  year = {2024},\n"
                + "  doi = {10.0000/example.alpha},\n"
                + "  keywords = {methods; reading},\n"
                + "  abstract = {A fake abstract.}\n"
                + "}\n"
                + "@book{gamma, title={Example Book Gamma}, "
                + "author={Mockauthor, Edsger}, publisher={Example Press}, "
                + "year={2023}}\n"
                + "@string{foo = {bar}}\n";
        List<Map<String, String>> papers = MobileLogic.parseImport(bib);
        assertEquals(2, papers.size());
        assertEquals("Example Paper Alpha", papers.get(0).get("title"));
        assertEquals("Example, Ada; Sample, Alan", papers.get(0).get("authors"));
        assertEquals("2024", papers.get(0).get("year"));
        assertEquals("Journal of Example Studies", papers.get(0).get("venue"));
        assertEquals("10.0000/example.alpha", papers.get(0).get("doi"));
        assertEquals("methods, reading", papers.get(0).get("tags"));
        assertEquals("journal-article", papers.get(0).get("type"));
        assertEquals("book", papers.get(1).get("type"));
        assertEquals("Example Press", papers.get(1).get("venue"));
    }

    @Test
    public void risImportParsesEntries() {
        String ris = "TY  - JOUR\n"
                + "TI  - Example Paper Alpha\n"
                + "AU  - Example, Ada\n"
                + "AU  - Sample, Alan\n"
                + "PY  - 2024\n"
                + "JO  - Journal of Example Studies\n"
                + "DO  - 10.0000/example.alpha\n"
                + "KW  - methods\n"
                + "AB  - A fake abstract.\n"
                + "ER  - \n";
        List<Map<String, String>> papers = MobileLogic.parseImport(ris);
        assertEquals(1, papers.size());
        assertEquals("Example Paper Alpha", papers.get(0).get("title"));
        assertEquals("Example, Ada; Sample, Alan", papers.get(0).get("authors"));
        assertEquals("2024", papers.get(0).get("year"));
        assertEquals("methods", papers.get(0).get("tags"));
        assertEquals("journal-article", papers.get(0).get("type"));
    }

    @Test
    public void backupZipRoundTrips() throws Exception {
        Map<String, byte[]> entries = new LinkedHashMap<>();
        entries.put("library.sqlite", new byte[]{1, 2, 3, 4});
        entries.put("library.json",
                "{\"papers\":[]}".getBytes(StandardCharsets.UTF_8));
        entries.put("settings.json",
                "{}".getBytes(StandardCharsets.UTF_8));
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        String manifest = MobileLogic.backupManifest("android", "0.1.0-alpha.9", 42L);
        MobileLogic.writeBackup(out, manifest, entries);

        Map<String, byte[]> read = MobileLogic.readBackup(
                new ByteArrayInputStream(out.toByteArray()));
        assertEquals(4, read.size());
        String readManifest = new String(read.get("manifest.json"),
                StandardCharsets.UTF_8);
        assertTrue(MobileLogic.isSupportedManifest(readManifest));
        assertEquals(4, read.get("library.sqlite").length);
        assertEquals("{\"papers\":[]}", new String(read.get("library.json"),
                StandardCharsets.UTF_8));
    }

    @Test
    public void manifestValidation() {
        assertTrue(MobileLogic.isSupportedManifest(
                "{\"format\":\"scholara-backup\",\"version\":1}"));
        assertFalse(MobileLogic.isSupportedManifest(
                "{\"format\":\"other\",\"version\":1}"));
        assertFalse(MobileLogic.isSupportedManifest(
                "{\"format\":\"scholara-backup\",\"version\":99}"));
        assertFalse(MobileLogic.isSupportedManifest(null));
    }

    // ------------------------------------- metadata fetching (fixtures)
    //
    // Fixture bodies mirror the real API shapes; the arXiv fixture is
    // the exact paper from the bug report (10.48550/arXiv.1706.03762).

    @Test
    public void arxivDoiRoutesToArxivApiNotCrossref() {
        List<String[]> sources = MobileLogic.metadataSources(
                "DOI", "https://doi.org/10.48550/arXiv.1706.03762");
        assertEquals("arXiv", sources.get(0)[0]);
        assertTrue(sources.get(0)[1].contains("id_list=1706.03762"));
        List<String[]> doiSources = MobileLogic.metadataSources(
                "DOI", "10.0000/example.alpha");
        assertEquals("Crossref", doiSources.get(0)[0]);
        assertEquals("OpenAlex", doiSources.get(1)[0]);
    }

    @Test
    public void arxivFixtureParsesAttentionPaper() {
        String xml = "<?xml version='1.0' encoding='UTF-8'?>"
                + "<feed xmlns=\"http://www.w3.org/2005/Atom\">"
                + "<title>arXiv Query</title><entry>"
                + "<id>http://arxiv.org/abs/1706.03762v7</id>"
                + "<title>Attention Is All You Need</title>"
                + "<summary>We propose a new simple network architecture.</summary>"
                + "<published>2017-06-12T17:57:34Z</published>"
                + "<author><name>Ashish Vaswani</name></author>"
                + "<author><name>Noam Shazeer</name></author>"
                + "</entry></feed>";
        MobileLogic.FetchedPaper paper = MobileLogic.parseMetadata(
                "arXiv", xml, "DOI", "10.48550/arXiv.1706.03762");
        assertNotNull(paper);
        assertEquals("Attention Is All You Need", paper.title);
        assertTrue(paper.authors.contains("Vaswani, Ashish"));
        assertEquals("2017", paper.year);
        assertEquals("10.48550/arXiv.1706.03762", paper.doi);
        assertEquals("preprint", paper.type);
    }

    @Test
    public void crossrefFixtureParses() {
        String json = "{\"status\":\"ok\",\"message\":{"
                + "\"title\":[\"Example Paper Alpha\"],"
                + "\"author\":[{\"given\":\"Ada\",\"family\":\"Example\"},"
                + "{\"given\":\"Alan\",\"family\":\"Sample\"}],"
                + "\"container-title\":[\"Journal of Example Studies\"],"
                + "\"type\":\"journal-article\","
                + "\"DOI\":\"10.0000/example.alpha\","
                + "\"published\":{\"date-parts\":[[2024,5,1]]},"
                + "\"abstract\":\"<jats:p>A fake abstract.</jats:p>\"}}";
        MobileLogic.FetchedPaper paper = MobileLogic.parseMetadata(
                "Crossref", json, "DOI", "10.0000/example.alpha");
        assertNotNull(paper);
        assertEquals("Example Paper Alpha", paper.title);
        assertEquals("Example, Ada; Sample, Alan", paper.authors);
        assertEquals("2024", paper.year);
        assertEquals("Journal of Example Studies", paper.venue);
        assertEquals("A fake abstract.", paper.abstractText);
    }

    @Test
    public void openAlexFixtureParses() {
        String json = "{\"title\":\"Attention Is All You Need\","
                + "\"publication_year\":2017,"
                + "\"doi\":\"https://doi.org/10.48550/arxiv.1706.03762\","
                + "\"type\":\"article\","
                + "\"authorships\":[{\"author\":{\"display_name\":"
                + "\"Ashish Vaswani\"}}],"
                + "\"primary_location\":{\"source\":{\"display_name\":\"arXiv\"}},"
                + "\"abstract_inverted_index\":{\"Attention\":[0],\"works\":[1]}}";
        MobileLogic.FetchedPaper paper = MobileLogic.parseMetadata(
                "OpenAlex", json, "DOI", "10.48550/arXiv.1706.03762");
        assertNotNull(paper);
        assertEquals("Attention Is All You Need", paper.title);
        assertTrue(paper.authors.contains("Vaswani"));
        assertEquals("Attention works", paper.abstractText);
    }

    @Test
    public void isbnAndPmidFixturesParse() {
        String ol = "{\"docs\":[{\"title\":\"Example Book Gamma\","
                + "\"author_name\":[\"Edsger Mockauthor\"],"
                + "\"first_publish_year\":2023,"
                + "\"isbn\":[\"9780134685991\"],"
                + "\"publisher\":[\"Example Press\"]}]}";
        MobileLogic.FetchedPaper book = MobileLogic.parseMetadata(
                "Open Library", ol, "ISBN", "978-0-13-468599-1");
        assertNotNull(book);
        assertEquals("Example Book Gamma", book.title);
        assertEquals("book", book.type);
        assertEquals("https://openlibrary.org/isbn/9780134685991", book.url);

        String pm = "<PubmedArticle><Article>"
                + "<ArticleTitle>Example findings.</ArticleTitle>"
                + "<Abstract><AbstractText>Fake abstract.</AbstractText></Abstract>"
                + "<AuthorList><Author><LastName>Example</LastName>"
                + "<ForeName>Ada</ForeName></Author></AuthorList>"
                + "<Journal><Title>Journal of Examples</Title>"
                + "<JournalIssue><PubDate><Year>2024</Year></PubDate>"
                + "</JournalIssue></Journal>"
                + "<ELocationID EIdType=\"doi\">10.0000/example.alpha</ELocationID>"
                + "</Article></PubmedArticle>";
        MobileLogic.FetchedPaper paper = MobileLogic.parseMetadata(
                "PubMed", pm, "PMID", "12345678");
        assertNotNull(paper);
        assertEquals("Example findings.", paper.title);
        assertEquals("Example, Ada", paper.authors);
        assertEquals("10.0000/example.alpha", paper.doi);
        assertEquals("https://pubmed.ncbi.nlm.nih.gov/12345678/", paper.url);
    }

    @Test
    public void duplicateKeysNormalise() {
        assertEquals(MobileLogic.identifierKey("DOI", "10.48550/arXiv.1706.03762"),
                MobileLogic.identifierKey("arXiv ID", "arXiv:1706.03762v7"));
        assertEquals(MobileLogic.identifierKey("DOI", "https://doi.org/10.0000/EXAMPLE.ALPHA"),
                MobileLogic.identifierKey("DOI", "10.0000/example.alpha"));
        assertEquals("isbn:9780134685991",
                MobileLogic.identifierKey("ISBN", "978-0-13-468599-1"));
        assertEquals(MobileLogic.identifierKey("PMID", "12345678"),
                MobileLogic.storedIdentifierKey("",
                        "https://pubmed.ncbi.nlm.nih.gov/12345678/"));
        assertEquals(MobileLogic.identifierKey("arXiv ID", "1706.03762"),
                MobileLogic.storedIdentifierKey("10.48550/arXiv.1706.03762", ""));
    }

    @Test
    public void pastedUrlsNormalise() {
        assertEquals("1706.03762", MobileLogic.normaliseIdentifier(
                "https://arxiv.org/abs/1706.03762"));
        assertEquals("10.0000/example.alpha", MobileLogic.normaliseIdentifier(
                "https://dx.doi.org/10.0000/example.alpha"));
        assertEquals("DOI", MobileLogic.identifierKind(
                "doi: 10.0000/example.alpha"));
    }

    // ------------------------------------------------ update checking

    @Test
    public void versionComparison() {
        assertTrue(MobileLogic.compareVersions("0.1.0-alpha.10",
                "0.1.0-alpha.9") > 0);
        assertTrue(MobileLogic.compareVersions("v0.1.0-alpha.9",
                "0.1.0-alpha.9") == 0);
        assertTrue(MobileLogic.compareVersions("0.1.0", "0.1.0-alpha.9") > 0);
        assertTrue(MobileLogic.compareVersions("0.1.0-beta.1",
                "0.1.0-alpha.9") > 0);
        assertTrue(MobileLogic.compareVersions("0.2.0-alpha.1",
                "0.1.0") > 0);
        assertTrue(MobileLogic.compareVersions("0.1.0-alpha.8",
                "0.1.0-alpha.9") < 0);
    }

    @Test
    public void githubReleasesPickNewerApk() {
        String json = "["
                + "{\"tag_name\":\"v0.1.0-alpha.10\",\"name\":\"Alpha 10\","
                + "\"html_url\":\"https://example.invalid/r10\","
                + "\"prerelease\":true,\"draft\":false,\"body\":\"notes\","
                + "\"assets\":[{\"name\":\"scholara-x86_64.apk\","
                + "\"browser_download_url\":\"https://example.invalid/x.apk\","
                + "\"size\":111},"
                + "{\"name\":\"scholara-arm64.apk\","
                + "\"browser_download_url\":\"https://example.invalid/a.apk\","
                + "\"size\":222,\"digest\":\"sha256:abc123\"}]},"
                + "{\"tag_name\":\"v0.1.0-alpha.9\",\"draft\":false,"
                + "\"assets\":[]}]";
        MobileLogic.ReleaseInfo newer =
                MobileLogic.newerRelease(json, "0.1.0-alpha.9");
        assertNotNull(newer);
        assertEquals("0.1.0-alpha.10", newer.version());
        assertEquals("scholara-arm64.apk", newer.apkName);
        assertEquals(222, newer.apkSize);
        assertEquals("sha256:abc123", newer.apkDigest);
        assertNull(MobileLogic.newerRelease(json, "0.1.0-alpha.10"));
    }

    // --------------------------------- audit regression cases (alpha.11)

    @Test
    public void risErWithoutTrailingSpaceBomAndTruncated() {
        String ris = "\uFEFFTY  - JOUR\n"
                + "TI  - Example Paper Alpha\n"
                + "PY  - 2024\n"
                + "ER  -";
        List<Map<String, String>> papers = MobileLogic.parseImport(ris);
        assertEquals(1, papers.size());
        assertEquals("Example Paper Alpha", papers.get(0).get("title"));

        // Truncated last entry (no ER at all) is flushed, not dropped.
        String truncated = "TY  - JOUR\nTI  - Truncated Example\nPY  - 2023\n";
        papers = MobileLogic.parseImport(truncated);
        assertEquals(1, papers.size());
        assertEquals("Truncated Example", papers.get(0).get("title"));

        // A second TY flushes the previous entry.
        String two = "TY  - JOUR\nTI  - First Example\n"
                + "TY  - JOUR\nTI  - Second Example\nER  -\n";
        papers = MobileLogic.parseImport(two);
        assertEquals(2, papers.size());
        assertEquals("First Example", papers.get(0).get("title"));
        assertEquals("Second Example", papers.get(1).get("title"));
    }

    @Test
    public void risKeepsIsbnUrlAndYearRules() {
        String ris = "TY  - BOOK\n"
                + "TI  - Example Book Gamma\n"
                + "TI  - Repeated Title Must Not Win\n"
                + "PY  - 2023\n"
                + "Y1  - no year here\n"
                + "SN  - 978-0-13-468599-1\n"
                + "UR  - https://example.invalid/gamma\n"
                + "AB  - First part.\n"
                + "AB  - Second part.\n"
                + "ER  -\n";
        List<Map<String, String>> papers = MobileLogic.parseImport(ris);
        assertEquals(1, papers.size());
        assertEquals("Example Book Gamma", papers.get(0).get("title"));
        assertEquals("2023", papers.get(0).get("year"));
        assertEquals("9780134685991", papers.get(0).get("isbn"));
        assertEquals("https://example.invalid/gamma", papers.get(0).get("url"));
        assertEquals("First part. Second part.", papers.get(0).get("abstract"));
        assertEquals("book", papers.get(0).get("type"));
    }

    @Test
    public void pmidWithDoiYieldsBothKeys() {
        // A PubMed paper stored with a DOI and the PubMed URL must
        // block re-adding by PMID, by DOI, and by the PubMed URL.
        Set<String> keys = MobileLogic.storedIdentifierKeys(
                "10.0000/example.alpha",
                "https://pubmed.ncbi.nlm.nih.gov/12345678/");
        assertTrue(keys.contains("doi:10.0000/example.alpha"));
        assertTrue(keys.contains("pmid:12345678"));
        assertTrue(keys.containsAll(
                MobileLogic.identifierKeys("PMID", "PMID 00012345678")));
        assertEquals("pmid:12345678",
                MobileLogic.identifierKey("PMID", "00012345678"));
    }

    @Test
    public void isbn10And13AreTheSameBook() {
        assertEquals("9780134685991", MobileLogic.isbn10To13("0-13-468599-7"));
        assertEquals("0134685997", MobileLogic.isbn13To10("978-0-13-468599-1"));
        assertNull(MobileLogic.isbn13To10("9791090636071"));
        assertEquals(MobileLogic.identifierKey("ISBN", "0-13-468599-7"),
                MobileLogic.identifierKey("ISBN", "978-0-13-468599-1"));
        Set<String> stored = MobileLogic.storedIdentifierKeys("",
                "https://openlibrary.org/isbn/0134685997");
        assertTrue(stored.contains("isbn:9780134685991"));
        assertTrue(stored.contains("isbn:0134685997"));
    }

    @Test
    public void identifierNormalisationHoles() {
        // "ISBN " with a space: prefix stripped everywhere.
        assertEquals("ISBN", MobileLogic.identifierKind("ISBN 978-0-13-468599-1"));
        assertEquals("9780134685991", MobileLogic.cleanIsbn(
                "ISBN 978-0-13-468599-1"));
        assertEquals("isbn:9780134685991", MobileLogic.identifierKey(
                "ISBN", "ISBN 978-0-13-468599-1"));
        assertEquals("https://openlibrary.org/isbn/9780134685991",
                MobileLogic.storedDoiAndUrl("ISBN",
                        "ISBN 978-0-13-468599-1")[1]);

        // Query strings / fragments on pasted URLs.
        assertEquals("1706.03762", MobileLogic.normaliseIdentifier(
                "https://arxiv.org/abs/1706.03762?context=cs"));
        assertEquals("12345678", MobileLogic.normaliseIdentifier(
                "https://pubmed.ncbi.nlm.nih.gov/12345678/#abstract"));
        assertEquals("10.0000/example.alpha", MobileLogic.normaliseIdentifier(
                "https://doi.org/10.0000/example.alpha?utm_source=x"));

        // A DOI ending in .pdf keeps its suffix.
        assertEquals("10.1000/xyz.pdf", MobileLogic.normaliseIdentifier(
                "10.1000/xyz.pdf"));
        assertEquals("10.1000/xyz.pdf", MobileLogic.normaliseIdentifier(
                "https://doi.org/10.1000/xyz.pdf"));
        // …but an arXiv PDF link loses it.
        assertEquals("1706.03762", MobileLogic.normaliseIdentifier(
                "https://arxiv.org/pdf/1706.03762.pdf"));

        // Trailing citation punctuation, balanced brackets kept.
        assertEquals("10.1000/xyz", MobileLogic.normaliseIdentifier(
                "(doi:10.1000/xyz)."));
        assertEquals("10.1000/xyz(1)", MobileLogic.normaliseIdentifier(
                "10.1000/xyz(1)"));

        // Prefix spellings people actually paste.
        assertEquals("arXiv ID", MobileLogic.identifierKind("arXiv: 1706.03762"));
        assertEquals("PMID", MobileLogic.identifierKind("PMID 12345678"));
        assertEquals("DOI", MobileLogic.identifierKind(
                "doi.org/10.0000/example.alpha"));
        assertEquals("PMID", MobileLogic.identifierKind(
                "https://pubmed.ncbi.nlm.nih.gov/12345678/"));

        // arXiv month validation, old-style ids kept whole.
        assertNull(MobileLogic.identifierKind("9999.99999"));
        assertNull(MobileLogic.identifierKind("2413.01234"));
        assertEquals("arXiv ID", MobileLogic.identifierKind("hep-th/9901001"));
        assertTrue(MobileLogic.storedIdentifierKeys("",
                "https://arxiv.org/abs/hep-th/9901001")
                .contains("arxiv:hep-th/9901001"));

        // Manual DOI validation helper.
        assertTrue(MobileLogic.isValidDoi("https://doi.org/10.0000/example.alpha"));
        assertFalse(MobileLogic.isValidDoi("hello"));
        assertEquals("", MobileLogic.normaliseDoi("hello"));
        assertEquals("10.0000/example.alpha",
                MobileLogic.normaliseDoi("doi: 10.0000/example.alpha"));
    }

    @Test
    public void themeIsDarkInferenceDuplicateKeysAndBadEscape() {
        String light = MobileLogic.themeToJson(sampleTheme())
                .replace("\"is_dark\":true,", "")
                .replace("#0A1018", "#F7EEE2");
        MobileLogic.ThemeData inferred = MobileLogic.themeFromJson(light);
        assertNotNull(inferred);
        assertFalse(inferred.isDark);

        String darkNoFlag = MobileLogic.themeToJson(sampleTheme())
                .replace("\"is_dark\":true,", "");
        assertTrue(MobileLogic.themeFromJson(darkNoFlag).isDark);

        // Wrong-typed is_dark is inferred, not defaulted to dark.
        String stringFlag = MobileLogic.themeToJson(sampleTheme())
                .replace("\"is_dark\":true", "\"is_dark\":\"false\"")
                .replace("#0A1018", "#F7EEE2");
        assertFalse(MobileLogic.themeFromJson(stringFlag).isDark);

        // Duplicate keys: last wins.
        String duplicate = MobileLogic.themeToJson(sampleTheme())
                .replace("\"name\":\"Test Theme\"",
                        "\"name\":\"First\",\"name\":\"Second\"");
        assertEquals("Second", MobileLogic.themeFromJson(duplicate).name);

        // Roles at the top level (no "colors" wrapper) are accepted.
        String flat = MobileLogic.themeToJson(sampleTheme())
                .replace("\"colors\":{", "").replace("}}", "}");
        MobileLogic.ThemeData flatParsed = MobileLogic.themeFromJson(flat);
        assertNotNull(flatParsed);
        assertEquals("#38BDF8", flatParsed.colors.get("accent"));

        // A bad unicode escape is a clean null, not an exception.
        String badEscape = MobileLogic.themeToJson(sampleTheme())
                .replace("Test Theme", "Bad \\uZZZZ Theme");
        assertNull(MobileLogic.themeFromJson(badEscape));

        // Export escapes control characters in the name.
        MobileLogic.ThemeData named = sampleTheme();
        named.name = "Line\nBreak\u0001";
        String exported = MobileLogic.themeToJson(named);
        assertFalse(exported.contains("\n"));
        assertEquals("Line\nBreak\u0001",
                MobileLogic.themeFromJson(exported).name);
    }

    @Test
    public void bibtexConcatenationQuotedBracesAndEprint() {
        String bib = "@string{suffix = {Alpha}}\n"
                + "@article{example2024,\n"
                + "  title = \"Part \" # suffix,\n"
                + "  author = {Example, Ada},\n"
                + "  year = {2024},\n"
                + "  doi = {https://doi.org/10.0000/example.alpha}\n"
                + "}\n"
                + "@misc{quoted, title = \"a } b\", year = {2023}}\n"
                + "@misc{preprint1, title = {Example Preprint}, "
                + "eprint = {2401.01234}, archivePrefix = {arXiv}, "
                + "year = {2024}}\n"
                + "@book(paren, title = {Parenthesised Example}, "
                + "isbn = {978-0-13-468599-1}, year = {2022})\n";
        List<Map<String, String>> papers = MobileLogic.parseImport(bib);
        assertEquals(4, papers.size());
        assertEquals("Part Alpha", papers.get(0).get("title"));
        assertEquals("2024", papers.get(0).get("year"));
        assertEquals("10.0000/example.alpha", papers.get(0).get("doi"));
        // The quoted brace does not end the entry early (clean strips it).
        assertEquals("a b", papers.get(1).get("title"));
        assertEquals("2023", papers.get(1).get("year"));
        assertEquals("2401.01234", papers.get(2).get("arxiv"));
        assertEquals("10.48550/arXiv.2401.01234", papers.get(2).get("doi"));
        assertEquals("preprint", papers.get(2).get("type"));
        assertEquals("Parenthesised Example", papers.get(3).get("title"));
        assertEquals("9780134685991", papers.get(3).get("isbn"));
    }

    @Test
    public void openAlexUrlKeepsDoiSlash() {
        List<String[]> sources = MobileLogic.metadataSources(
                "DOI", "10.0000/example.alpha");
        assertEquals("https://api.openalex.org/works/"
                        + "https://doi.org/10.0000/example.alpha",
                sources.get(1)[1]);
        assertFalse(sources.get(1)[1].contains("%2F"));
    }

    @Test
    public void arxivErrorEntryRejected() {
        String xml = "<feed><entry>"
                + "<id>http://arxiv.org/api/errors#incorrect_id_format_for_9999.99999</id>"
                + "<title>Error</title>"
                + "<summary>incorrect id format for 9999.99999</summary>"
                + "</entry></feed>";
        assertNull(MobileLogic.parseMetadata(
                "arXiv", xml, "arXiv ID", "2401.01234"));
    }

    @Test
    public void isbnFetchVerifiesTheHit() {
        // First hit is a different book; second is the requested ISBN.
        String ol = "{\"docs\":["
                + "{\"title\":\"Wrong Book\",\"isbn\":[\"9780000000002\"]},"
                + "{\"title\":\"Example Book Gamma\","
                + "\"isbn\":[\"0134685997\"],\"first_publish_year\":2023}]}";
        MobileLogic.FetchedPaper book = MobileLogic.parseMetadata(
                "Open Library", ol, "ISBN", "978-0-13-468599-1");
        assertNotNull(book);
        assertEquals("Example Book Gamma", book.title);

        // No verifiable hit at all: no paper, not the first fuzzy hit.
        String unverifiable = "{\"docs\":[{\"title\":\"Maybe Gamma\"}]}";
        assertNull(MobileLogic.parseMetadata(
                "Open Library", unverifiable, "ISBN", "978-0-13-468599-1"));

        String gb = "{\"items\":[{\"volumeInfo\":{\"title\":\"Wrong\","
                + "\"industryIdentifiers\":[{\"type\":\"ISBN_13\","
                + "\"identifier\":\"9780000000002\"}]}},"
                + "{\"volumeInfo\":{\"title\":\"Example Book Gamma\","
                + "\"industryIdentifiers\":[{\"type\":\"ISBN_10\","
                + "\"identifier\":\"0134685997\"}]}}]}";
        MobileLogic.FetchedPaper gbBook = MobileLogic.parseMetadata(
                "Google Books", gb, "ISBN", "9780134685991");
        assertNotNull(gbBook);
        assertEquals("Example Book Gamma", gbBook.title);
    }

    @Test
    public void noInventedYears() {
        // Crossref record-created date is not a publication year.
        String crossref = "{\"message\":{\"title\":[\"Example\"],"
                + "\"DOI\":\"10.0000/example.alpha\","
                + "\"created\":{\"date-time\":\"2024-01-01T00:00:00Z\"}}}";
        MobileLogic.FetchedPaper paper = MobileLogic.parseMetadata(
                "Crossref", crossref, "DOI", "10.0000/example.alpha");
        assertNotNull(paper);
        assertEquals("", paper.year);

        // PubMed DateCompleted is not a publication year either.
        String pubmed = "<PubmedArticle><DateCompleted><Year>2024</Year>"
                + "</DateCompleted><Article>"
                + "<ArticleTitle>Example findings.</ArticleTitle>"
                + "</Article></PubmedArticle>";
        MobileLogic.FetchedPaper pm = MobileLogic.parseMetadata(
                "PubMed", pubmed, "PMID", "12345678");
        assertNotNull(pm);
        assertEquals("", pm.year);
        assertEquals("12345678", pm.pmid);
    }

    @Test
    public void importDedupeSkipsKnownAndBatchDuplicates() {
        String bib = "@article{a, title={Example Alpha}, "
                + "doi={10.0000/example.alpha}, year={2024}}\n"
                + "@article{b, title={Example Alpha Again}, "
                + "doi={https://doi.org/10.0000/EXAMPLE.ALPHA}, year={2024}}\n"
                + "@article{c, title={Example Beta}, year={2023}}\n"
                + "@article{d, title={Example Beta}, year={2023}}\n";
        List<Map<String, String>> papers = MobileLogic.parseImport(bib);
        java.util.List<Map<String, String>> skipped =
                new java.util.ArrayList<>();
        List<Map<String, String>> kept = MobileLogic.filterDuplicateImports(
                papers, java.util.Collections.<String>emptySet(), skipped);
        assertEquals(2, kept.size());
        assertEquals(2, skipped.size());
    }

    @Test
    public void citationHelpers() {
        assertEquals("", MobileLogic.citationYear(0));
        assertEquals("2024", MobileLogic.citationYear(2024));
        assertEquals("article", MobileLogic.biblatexType("journal_article"));
        assertEquals("inproceedings",
                MobileLogic.biblatexType("conference-paper"));
        assertEquals("online", MobileLogic.biblatexType("preprint"));
        assertEquals("A \\{B\\} \\& C", MobileLogic.escapeBiblatex("A {B} & C"));
    }
}
