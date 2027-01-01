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
}
