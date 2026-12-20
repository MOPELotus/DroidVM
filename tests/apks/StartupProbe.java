package org.droidvm.lifecycle;

import android.app.ActivityManager;
import android.app.Application;
import android.content.Context;
import java.lang.reflect.Field;

public final class StartupProbe extends Application {
    private ActivityManager manager;

    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        manager = (ActivityManager) base.getSystemService(Context.ACTIVITY_SERVICE);
        if (manager == null) throw new IllegalStateException("missing activity manager");
    }

    @Override public void onCreate() {
        super.onCreate();
        try {
            Field field = StartupProbe.class.getDeclaredField("manager");
            field.setAccessible(true);
            Object original = field.get(this);
            if (original != getSystemService(Context.ACTIVITY_SERVICE)) {
                throw new IllegalStateException("manager changed after publication");
            }
            field.set(this, null);
            if (manager != null) throw new IllegalStateException("write not visible");
            field.set(this, original);
            if (manager != original) throw new IllegalStateException("restore failed");
        } catch (ReflectiveOperationException failure) {
            throw new IllegalStateException(failure);
        }
    }
}
