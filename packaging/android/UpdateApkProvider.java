package org.springhill.clannadremake;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.FileNotFoundException;
import java.io.IOException;

// Expose only one verified, staged APK through a temporary system read grant.
public final class UpdateApkProvider extends ContentProvider {
    static final String TYPE = "application/vnd.android.package-archive";
    static final String AUTHORITY = "org.springhill.clannadremake.update";
    @Override public boolean onCreate() { return true; }
    @Override public String getType(Uri uri) { return TYPE; }

    static File resolve(Context context, Uri uri) throws IOException {
        if (!AUTHORITY.equals(uri.getAuthority()) || uri.getPathSegments().size() != 2)
            throw new FileNotFoundException();
        String version = uri.getPathSegments().get(0);
        String name = uri.getPathSegments().get(1);
        if (!version.matches("[0-9]+\\.[0-9]+\\.[0-9]+") || !name.matches("[a-zA-Z0-9._-]+\\.apk"))
            throw new FileNotFoundException();
        // /data/user/0 is a symlink to /data/data on many devices. Resolve both
        // sides before the containment check so the app's own staged APK stays valid.
        File root = new File(context.getFilesDir(), "downloads/staged-game/" + version)
                .getCanonicalFile();
        File file = new File(root, name).getCanonicalFile();
        if (!root.equals(file.getParentFile()) || !file.isFile())
            throw new FileNotFoundException();
        return file;
    }

    @Override public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!"r".equals(mode)) throw new FileNotFoundException();
        try {
            return ParcelFileDescriptor.open(resolve(getContext(), uri), ParcelFileDescriptor.MODE_READ_ONLY);
        } catch (IOException error) { throw new FileNotFoundException(); }
    }
    @Override public Cursor query(Uri uri, String[] columns, String where, String[] args, String order) {
        try {
            File file = resolve(getContext(), uri);
            if (columns == null) columns = new String[]{OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
            MatrixCursor result = new MatrixCursor(columns);
            MatrixCursor.RowBuilder row = result.newRow();
            for (String key : columns) {
                if (OpenableColumns.DISPLAY_NAME.equals(key)) row.add(file.getName());
                else if (OpenableColumns.SIZE.equals(key)) row.add(file.length());
                else row.add(null);
            }
            return result;
        } catch (IOException error) { return null; }
    }
    @Override public Uri insert(Uri uri, ContentValues values) { throw new UnsupportedOperationException(); }
    @Override public int update(Uri uri, ContentValues values, String q, String[] args) { throw new UnsupportedOperationException(); }
    @Override public int delete(Uri uri, String q, String[] args) { throw new UnsupportedOperationException(); }
}
