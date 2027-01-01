package org.scholara.android;

import android.content.Context;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * The clearly-labelled demo library. It is <em>never</em> seeded on
 * first launch (mobile v3 starts empty); it loads only from the
 * explicit "Load example library (demo)" action in Settings, or the
 * CI screenshot routing. Every record is invented and says so.
 */
public final class ExampleLibrary {

    private ExampleLibrary() {
    }

    /** Insert the demo papers that are not already present; returns count added. */
    public static int load(Context context) {
        LocalDb db = LocalDb.get(context);
        int added = 0;
        for (JSONObject paper : papers()) {
            if (db.item(paper.optString("id")) == null) {
                db.insert(paper);
                added++;
            }
        }
        Store.addCollection(context, "Thesis");
        Store.addCollection(context, "Reading List");
        Store.addSavedSearch(context, "Recent PDFs", "");
        return added;
    }

    private static JSONObject[] papers() {
        return new JSONObject[]{
                paper("example-alpha",
                        "Example Paper Alpha: Getting Started with Scholara",
                        "Example, Ada; Sample, Alan", 2024,
                        "Journal of Example Studies", "10.0000/example.alpha",
                        "A local-first reference manager keeps your library on "
                                + "your own devices first. Papers, notes and "
                                + "highlights stay readable offline; sync is "
                                + "optional. (Fake example record.)",
                        "journal_article", new String[]{"methods", "reading"},
                        new String[]{"Thesis"}, false, "unread", 2),
                paper("example-beta",
                        "Example Paper Beta: Syncing a Library Between Devices",
                        "Placeholder, Grace", 2025,
                        "Proceedings of the Imaginary Systems Conference",
                        "10.0000/example.beta",
                        "An invented walkthrough of folder-based group sync "
                                + "for a local-first library. (Fake example record.)",
                        "conference_paper", new String[]{"reading", "sync"},
                        new String[]{"Thesis", "Reading List"}, true, "reading", 1),
                paper("example-gamma",
                        "Example Book Gamma: A Field Guide to Personal Libraries",
                        "Mockauthor, Edsger", 2023, "Example Press", "",
                        "A made-up book about organising papers: collections, "
                                + "tags and reading queues. (Fake example record.)",
                        "book", new String[]{"methods"}, new String[]{},
                        false, "read", 3),
                paper("example-delta",
                        "Example Paper Delta: Notes on Imaginary Archives",
                        "Mockauthor, Edsger", 2022,
                        "Journal of Example Studies", "10.0000/example.delta",
                        "Invented notes on keeping an imaginary archive "
                                + "readable for decades. (Fake example record.)",
                        "journal_article", new String[]{"reading"}, new String[]{},
                        false, "reading", 2),
        };
    }

    private static JSONObject paper(String id, String title, String creators,
                                    int year, String venue, String doi,
                                    String abstractText, String type,
                                    String[] tags, String[] collections,
                                    boolean favorite, String status, int priority) {
        JSONObject item = new JSONObject();
        try {
            item.put("id", id);
            item.put("title", title);
            item.put("creators", creators);
            item.put("creator_list", Dialogs.parseCreators(creators));
            item.put("year", year);
            item.put("date", String.valueOf(year));
            item.put("container_title", venue);
            item.put("doi", doi);
            item.put("url", "");
            item.put("abstract_text", abstractText);
            item.put("item_type", type);
            item.put("tags", new JSONArray(java.util.Arrays.asList(tags)));
            item.put("collections",
                    new JSONArray(java.util.Arrays.asList(collections)));
            item.put("is_favorite", favorite);
            item.put("reading_status", status);
            item.put("priority", priority);
            item.put("deleted", false);
        } catch (JSONException ignored) {
            // Plain values cannot fail to serialise.
        }
        return item;
    }
}
