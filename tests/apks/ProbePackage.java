package org.droidvm.lifecycle;

import android.content.Context;
import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;

public final class ProbePackage {
    public static volatile int mode;
    public static int readMode() { return mode; }

    public static int query(Context context) throws PackageManager.NameNotFoundException {
        PackageManager packages = context.getPackageManager();
        String name = context.getPackageName();
        PackageInfo info = packages.getPackageInfo(name, 0);
        if (!"org.droidvm.lifecycle".equals(info.packageName)) return -1;
        if (!"5.3-preview".equals(info.versionName)) return -2;
        try {
            packages.getPackageInfo("org.droidvm.absent", 0);
            return -3;
        } catch (PackageManager.NameNotFoundException expected) {
            return info.versionCode;
        }
    }
}
