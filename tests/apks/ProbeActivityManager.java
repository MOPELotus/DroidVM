package org.droidvm.lifecycle;

import android.app.IActivityManager;
import android.app.IApplicationThread;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.os.Binder;
import android.os.IBinder;

public final class ProbeActivityManager implements IActivityManager {
    private final Binder token = new Binder();
    private static Intent expected;
    private static ComponentName next;
    private static int starts;

    public static IBinder create() {
        ProbeActivityManager owner = new ProbeActivityManager();
        owner.token.attachInterface(owner, "android.app.IActivityManager");
        return owner.asBinder();
    }

    @Override public IBinder asBinder() { return token; }

    @Override public ComponentName startService(IApplicationThread caller, Intent service,
            String resolvedType, boolean requireForeground, String callingPackage,
            String callingFeatureId, int userId) {
        if (caller != null && service == expected && resolvedType == null &&
                requireForeground && "org.droidvm.lifecycle".equals(callingPackage) &&
                callingFeatureId == null && userId == 0) starts++;
        return next;
    }

    public static void returnPackage(Context context, String name) {
        expected = new Intent(context, ProbeService.class);
        next = new ComponentName(name, "org.example.service.Test");
        context.startForegroundService(expected);
    }

    public static int request(Context context) {
        expected = new Intent(context, ProbeService.class);
        next = null;
        if (context.startForegroundService(expected) != null || starts != 1) return 1;
        next = new ComponentName("org.example.service", "org.example.service.Test");
        if (context.startForegroundService(expected) != next || starts != 2) return 2;
        return 0;
    }
}
