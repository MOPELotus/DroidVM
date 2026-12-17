package org.droidvm.lifecycle;

import android.content.ContentProvider;
import android.content.ContentValues;
import android.database.Cursor;
import android.net.Uri;

public final class ProbeProvider extends ContentProvider {
    boolean created;
    int attachments;
    int creations;

    @Override public void attachInfo(android.content.Context context,
            android.content.pm.ProviderInfo info) {
        attachments++;
        super.attachInfo(context, info);
    }

    @Override public boolean onCreate() {
        creations++;
        created = true;
        return getContext() != null;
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
