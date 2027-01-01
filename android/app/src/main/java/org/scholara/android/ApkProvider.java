package org.scholara.android;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;

import java.io.File;
import java.io.FileNotFoundException;

/**
 * Serves the downloaded update APK from app cache to Android's
 * installer (a file:// URI is rejected on modern Android, and the
 * app carries no AndroidX FileProvider). Read-only, not exported;
 * the install intent grants the installer temporary read access to
 * the one URI. Only plain file names inside cache/updates resolve.
 */
public class ApkProvider extends ContentProvider {

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode)
            throws FileNotFoundException {
        if (!"r".equals(mode) || getContext() == null) {
            throw new FileNotFoundException("read-only");
        }
        String name = uri.getLastPathSegment();
        if (name == null || name.contains("/") || name.contains("..")
                || !name.endsWith(".apk")) {
            throw new FileNotFoundException("not an update APK");
        }
        try {
            File dir = new File(getContext().getCacheDir(), "updates")
                    .getCanonicalFile();
            File file = new File(dir, name).getCanonicalFile();
            if (!dir.equals(file.getParentFile())) {
                throw new FileNotFoundException("not an update APK");
            }
            if (!file.isFile()) {
                throw new FileNotFoundException(name);
            }
            return ParcelFileDescriptor.open(file,
                    ParcelFileDescriptor.MODE_READ_ONLY);
        } catch (FileNotFoundException e) {
            throw e;
        } catch (java.io.IOException e) {
            FileNotFoundException notFound = new FileNotFoundException(
                    "invalid update path");
            notFound.initCause(e);
            throw notFound;
        }
    }

    @Override
    public String getType(Uri uri) {
        return "application/vnd.android.package-archive";
    }

    @Override
    public Cursor query(Uri uri, String[] projection, String selection,
                        String[] selectionArgs, String sortOrder) {
        return null;
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        return null;
    }

    @Override
    public int delete(Uri uri, String selection, String[] selectionArgs) {
        return 0;
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection,
                      String[] selectionArgs) {
        return 0;
    }
}
