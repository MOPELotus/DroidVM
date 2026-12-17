package org.droidvm.lifecycle;

import android.app.AppComponentFactory;
import android.content.pm.ApplicationInfo;

public final class ProbeFactory extends AppComponentFactory {
    private static int calls;

    @Override
    public ClassLoader instantiateClassLoader(ClassLoader loader, ApplicationInfo info) {
        calls++;
        return super.instantiateClassLoader(loader, info);
    }

    public static int calls() {
        return calls;
    }
}
