package org.droidvm.lifecycle;

import android.app.AppComponentFactory;
import android.content.ContentProvider;
import android.content.pm.ApplicationInfo;

public final class ProbeFactory extends AppComponentFactory {
    private static int calls;

    @Override
    public ClassLoader instantiateClassLoader(ClassLoader loader, ApplicationInfo info) {
        calls++;
        return super.instantiateClassLoader(loader, info);
    }

    private static int providers;

    @Override
    public ContentProvider instantiateProvider(ClassLoader loader, String name)
            throws InstantiationException, IllegalAccessException, ClassNotFoundException {
        providers++;
        return super.instantiateProvider(loader, name);
    }

    public static int providers() {
        return providers;
    }

    public static int calls() {
        return calls;
    }
}
