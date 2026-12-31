package org.scholara.android;

import android.app.Activity;
import android.os.Bundle;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

/** One paper, read-only: title, creators, venue, DOI/URL and abstract. */
public class DetailActivity extends Activity {

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        TextView text = new TextView(this);
        text.setTextSize(16);
        text.setPadding(32, 32, 32, 32);
        setContentView(text);

        String dbPath = getIntent().getStringExtra("dbPath");
        String itemId = getIntent().getStringExtra("itemId");
        try {
            String json = new Library().nativeGetItem(dbPath, itemId);
            JSONObject item = new JSONObject(json);
            if (item.has("error")) {
                text.setText("Could not load this paper:\n" + item.optString("error"));
                return;
            }
            StringBuilder body = new StringBuilder();
            body.append(item.optString("title"));
            // Item.creators is a JSON array of {given_name, family_name, role}.
            StringBuilder creators = new StringBuilder();
            JSONArray creatorArray = item.optJSONArray("creators");
            for (int i = 0; creatorArray != null && i < creatorArray.length(); i++) {
                JSONObject creator = creatorArray.optJSONObject(i);
                if (creator == null) {
                    continue;
                }
                if (creators.length() > 0) {
                    creators.append("; ");
                }
                creators.append(MainActivity.stringField(creator, "family_name"));
                String given = MainActivity.stringField(creator, "given_name");
                if (!given.isEmpty()) {
                    creators.append(", ").append(given);
                }
            }
            if (creators.length() > 0) {
                body.append("\n\n").append(creators);
            }
            String meta = joinNonEmpty(" · ",
                    MainActivity.stringField(item, "date"),
                    MainActivity.stringField(item, "container_title"));
            if (!meta.isEmpty()) {
                body.append("\n").append(meta);
            }
            String doi = MainActivity.stringField(item, "doi");
            if (!doi.isEmpty()) {
                body.append("\nDOI: ").append(doi);
            }
            String url = MainActivity.stringField(item, "url");
            if (!url.isEmpty()) {
                body.append("\n").append(url);
            }
            String abstractText = MainActivity.stringField(item, "abstract_text");
            if (!abstractText.isEmpty()) {
                body.append("\n\n").append(abstractText);
            }
            text.setText(body.toString());
        } catch (Exception e) {
            text.setText("Could not load this paper:\n" + e);
        }
    }

    private static String joinNonEmpty(String sep, String... parts) {
        StringBuilder out = new StringBuilder();
        for (String part : parts) {
            if (part != null && !part.isEmpty()) {
                if (out.length() > 0) {
                    out.append(sep);
                }
                out.append(part);
            }
        }
        return out.toString();
    }
}
