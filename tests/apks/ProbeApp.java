package org.droidvm.lifecycle;

import android.app.Application;
import android.content.Context;

public final class ProbeApp extends Application {
    private String attached;
    private static String published;

    @Override
    protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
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
        published = attached;
    }

    public static String publishedName() {
        return published;
    }
}
