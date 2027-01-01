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
}
