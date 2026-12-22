package ca.rbc.aidenstudio.platform;

import android.content.ContentProvider;
import android.content.ContentResolver;
import android.content.ContentValues;
import android.content.Context;
import android.database.Cursor;
import android.database.MatrixCursor;
import android.net.Uri;
import android.os.ParcelFileDescriptor;
import android.provider.OpenableColumns;
import java.io.File;
import java.io.FileNotFoundException;

/**
 * Lends the system's camera app the one file a capture is written to
 * (AidenActivity.takePhoto): a file in the app's cache, so the picture never joins
 * the user's gallery. The provider is not exported: only the app the capture intent's
 * grant names reaches the file, and only for that capture. It stands where AndroidX's
 * FileProvider would, which the APK does not carry.
 */
public final class AidenCaptureProvider extends ContentProvider {
    // The file's name in the cache directory, and the URI's path.
    private static final String NAME = "capture.jpg";

    /** The capture file's URI, under the authority the manifest gives the provider. */
    static Uri uri(Context context) {
        return new Uri.Builder()
                .scheme(ContentResolver.SCHEME_CONTENT)
                .authority(context.getPackageName() + ".capture")
                .appendPath(NAME)
                .build();
    }

    /** The capture file, which exists only between a capture and its reading. */
    static File file(Context context) {
        return new File(context.getCacheDir(), NAME);
    }

    /** Whether {@code uri} names the capture file, the only one served. */
    private static boolean serves(Uri uri) {
        return ("/" + NAME).equals(uri.getPath());
    }

    @Override
    public boolean onCreate() {
        return true;
    }

    @Override
    public ParcelFileDescriptor openFile(Uri uri, String mode) throws FileNotFoundException {
        if (!serves(uri)) {
            throw new FileNotFoundException("no such capture: " + uri);
        }
        return ParcelFileDescriptor.open(
                file(getContext()), ParcelFileDescriptor.parseMode(mode));
    }

    @Override
    public String getType(Uri uri) {
        return FileMediaCatalog.JPEG;
    }

    /** The file's name and size, what a camera app may ask of the file it writes. */
    @Override
    public Cursor query(Uri uri, String[] projection, String selection,
            String[] selectionArgs, String sortOrder) {
        String[] columns = projection != null
                ? projection : new String[] {OpenableColumns.DISPLAY_NAME, OpenableColumns.SIZE};
        MatrixCursor cursor = new MatrixCursor(columns, 1);
        if (!serves(uri)) {
            return cursor;
        }
        MatrixCursor.RowBuilder row = cursor.newRow();
        for (String column : columns) {
            if (OpenableColumns.DISPLAY_NAME.equals(column)) {
                row.add(NAME);
            } else if (OpenableColumns.SIZE.equals(column)) {
                row.add(file(getContext()).length());
            } else {
                row.add(null);
            }
        }
        return cursor;
    }

    @Override
    public Uri insert(Uri uri, ContentValues values) {
        return null;
    }

    @Override
    public int update(Uri uri, ContentValues values, String selection, String[] selectionArgs) {
        return 0;
    }

    @Override
    public int delete(Uri uri, String selection, String[] selectionArgs) {
        return 0;
    }
}
