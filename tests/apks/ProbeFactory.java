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

    private static String serviceName;

    @Override
    public android.app.Service instantiateService(ClassLoader loader, String name,
            android.content.Intent intent)
            throws InstantiationException, IllegalAccessException, ClassNotFoundException {
        if (intent == null) serviceName = name;
        return super.instantiateService(loader, name, intent);
    }

    public static boolean receivedServiceName(String name) {
        return name == serviceName;
    }

    public static int providers() {
        return providers;
    }

    public static int calls() {
        return calls;
    }
}
