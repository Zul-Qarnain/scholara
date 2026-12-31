package org.scholara.android;

import android.app.Activity;
import android.content.Intent;
import android.os.Bundle;
import android.view.View;
import android.widget.ArrayAdapter;
import android.widget.EditText;
import android.widget.LinearLayout;
import android.widget.ListView;
import android.widget.TextView;

import org.json.JSONArray;
import org.json.JSONObject;

import java.io.File;
import java.io.FileOutputStream;
import java.io.InputStream;
import java.util.ArrayList;

/**
 * Library list screen. On first launch the bundled seed library (fake
 * example papers, generated in CI by the Rust `seed_db` example) is copied
 * from assets to internal storage; from then on the Rust core reads it
 * read-only on every query. There is no editing and no sync in this alpha
 * build — see README "Android app" for exactly what it can/cannot do.
 */
public class MainActivity extends Activity {

    private final Library library = new Library();
    private String dbPath;
    private EditText searchBox;
    private ListView listView;
    private final ArrayList<String> ids = new ArrayList<>();

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);

        LinearLayout root = new LinearLayout(this);
        root.setOrientation(LinearLayout.VERTICAL);

        searchBox = new EditText(this);
        searchBox.setHint("Search title (then tap Search)");
        root.addView(searchBox);

        TextView searchButton = new TextView(this);
        searchButton.setText("Search");
        searchButton.setTextSize(18);
        searchButton.setPadding(24, 24, 24, 24);
        searchButton.setOnClickListener(v -> refresh(searchBox.getText().toString().trim()));
        root.addView(searchButton);

        TextView note = new TextView(this);
        note.setText("Read-only alpha. Shows the bundled example library.");
        root.addView(note);

        listView = new ListView(this);
        root.addView(listView, new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, 0, 1f));
        listView.setOnItemClickListener((parent, view, position, id) -> {
            Intent intent = new Intent(this, DetailActivity.class);
            intent.putExtra("dbPath", dbPath);
            intent.putExtra("itemId", ids.get(position));
            startActivity(intent);
        });

        setContentView(root);
        dbPath = ensureSeedDatabase();
        refresh("");
    }

    private void refresh(String query) {
        ArrayList<String> lines = new ArrayList<>();
        ids.clear();
        try {
            String json = library.nativeListItems(dbPath, "", 50, query);
            JSONObject page = new JSONObject(json);
            if (page.has("error")) {
                lines.add("Could not read the library:\n" + page.optString("error"));
            } else {
                JSONArray items = page.optJSONArray("items");
                for (int i = 0; items != null && i < items.length(); i++) {
                    JSONObject item = items.getJSONObject(i);
                    ids.add(item.optString("id"));
                    StringBuilder line = new StringBuilder(item.optString("title"));
                    String creators = item.optString("creators");
                    if (!creators.isEmpty()) {
                        line.append("\n").append(creators);
                    }
                    if (!item.isNull("year")) {
                        line.append(" · ").append(item.optInt("year"));
                    }
                    String venue = item.optString("container_title");
                    if (!venue.isEmpty()) {
                        line.append("\n").append(venue);
                    }
                    lines.add(line.toString());
                }
                if (lines.isEmpty()) {
                    lines.add("No papers found.");
                }
            }
        } catch (Exception e) {
            lines.add("Could not read the library:\n" + e);
        }
        listView.setAdapter(new ArrayAdapter<>(this,
                android.R.layout.simple_list_item_1, lines));
    }

    /** Copy `assets/seed/library.sqlite` to internal storage on first launch. */
    private String ensureSeedDatabase() {
        File db = new File(getFilesDir(), "library.sqlite");
        if (!db.exists()) {
            try (InputStream in = getAssets().open("seed/library.sqlite");
                 FileOutputStream out = new FileOutputStream(db)) {
                byte[] buffer = new byte[8192];
                int read;
                while ((read = in.read(buffer)) > 0) {
                    out.write(buffer, 0, read);
                }
            } catch (Exception e) {
                // nativeListItems will surface the missing file as an error.
            }
        }
        return db.getAbsolutePath();
    }

    static String stringField(JSONObject obj, String name) {
        return obj.isNull(name) ? "" : obj.optString(name);
    }
}
