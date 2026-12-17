package org.droidvm.lifecycle;

import android.app.Application;
import android.content.Context;

public final class ProbeApp extends Application {
    private String attached;
    private static String published;

    private static int sequence;

    static {
        sequence = 1;
    }

    public ProbeApp() {
        sequence = sequence * 10 + 2;
    }

    public static int sequence() {
        return sequence;
    }

    @Override
    protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        if (base.getApplicationContext() != null) {
            throw new IllegalStateException("published before attachment");
        }
        sequence = sequence * 10 + 3;
        try {
            attached = (String) Class.forName("android.app.ActivityThread")
                    .getDeclaredMethod("currentProcessName").invoke(null);
        } catch (ReflectiveOperationException e) {
            throw new IllegalStateException(e);
        }
    }

    @Override
    public void onCreate() {
        super.onCreate();
        if (getApplicationContext() != this) {
            throw new IllegalStateException("wrong application identity");
        }
        published = attached;
        sequence = sequence * 10 + 4;
    }

    public static String publishedName() {
        return published;
    }
}
