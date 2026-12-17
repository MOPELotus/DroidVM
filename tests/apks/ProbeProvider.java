package org.droidvm.lifecycle;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.net.Uri;

public class ProbeProvider extends ContentProvider {
    private static ProbeProvider last;
    boolean created;
    int attachments;
    int creations;

    @Override public void attachInfo(android.content.Context context,
            android.content.pm.ProviderInfo info) {
        attachments++;
        super.attachInfo(context, info);
    }

    @Override public boolean onCreate() {
        last = this;
        creations++;
        created = true;
        return getContext() != null;
    }

    public static boolean observed() {
        return last != null && last.getContext() instanceof ProbeApp && last.attachments == 1
                && last.creations == 1 && ProbeApp.publishedName() == null;
    }

    @Override public Cursor query(Uri uri, String[] projection, String selection,
            String[] args, String order) {
        throw new UnsupportedOperationException();
    }

    @Override public String getType(Uri uri) {
        throw new UnsupportedOperationException();
    }

    @Override public Uri insert(Uri uri, ContentValues values) {
        throw new UnsupportedOperationException();
    }

    @Override public int delete(Uri uri, String selection, String[] args) {
        throw new UnsupportedOperationException();
    }

    @Override public int update(Uri uri, ContentValues values, String selection, String[] args) {
        throw new UnsupportedOperationException();
    }
}
