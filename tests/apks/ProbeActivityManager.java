package org.droidvm.lifecycle;

import android.app.IActivityManager;
import android.app.IApplicationThread;
import android.content.BroadcastReceiver;
import android.content.ComponentName;
import android.content.Context;
import android.content.IIntentReceiver;
import android.content.Intent;
import android.content.IntentFilter;
import android.os.Binder;
import android.os.IBinder;

public final class ProbeActivityManager implements IActivityManager {
    private final Binder token = new Binder();
    private static Intent expected;
    private static ComponentName next;
    private static int starts;
    private static boolean background;

    private static final class ProbeReceiver extends BroadcastReceiver {
        @Override public void onReceive(Context context, Intent intent) {}
        @Override public String toString() { return "probe receiver"; }
    }

    private static IntentFilter expectedFilter;
    private static IIntentReceiver dispatcher;
    private static String previousId;
    private static int registrations;
    private static Intent sticky;
    private static int expectedFlags;
    private static String expectedPermission;

    @Override public Intent registerReceiverWithFeature(IApplicationThread caller,
            String callerPackage, String callingFeatureId, String receiverId,
            IIntentReceiver receiver, IntentFilter filter, String permission,
            int userId, int flags) {
        if (caller != null && "org.droidvm.lifecycle".equals(callerPackage) &&
                callingFeatureId == null && receiver != null && filter == expectedFilter &&
                permission == expectedPermission && userId == 0 && flags == expectedFlags &&
                receiverId.startsWith("org.droidvm.lifecycle.ProbeActivityManager$ProbeReceiver@")) {
            if (registrations == 0 || (dispatcher == receiver && previousId.equals(receiverId))) {
                registrations++;
            }
            dispatcher = receiver;
            previousId = receiverId;
        }
        return sticky;
    }

    public static int register(Context context, boolean returnSticky) {
        ProbeReceiver receiver = new ProbeReceiver();
        expectedFilter = new IntentFilter();
        sticky = returnSticky ? new Intent() : null;
        if (context.registerReceiver(receiver, expectedFilter) != null) return -1;
        if (context.registerReceiver(receiver, expectedFilter) != null) return -2;
        return registrations;
    }

    public static int growRegistrations(Context context) {
        ProbeReceiver first = new ProbeReceiver();
        expectedFilter = new IntentFilter();
        context.registerReceiver(first, expectedFilter);
        IIntentReceiver initial = dispatcher;
        if (initial == null) return 1;
        for (int i = 0; i < 12; i++) {
            ProbeReceiver receiver = new ProbeReceiver();
            context.registerReceiver(receiver, expectedFilter);
            IIntentReceiver current = dispatcher;
            if (current == initial) return 2;
            context.registerReceiver(receiver, expectedFilter);
            if (current != dispatcher) return 3;
        }
        context.registerReceiver(first, expectedFilter);
        if (dispatcher != initial || registrations != 13) return 4;
        return 0;
    }

    public static int registerOptions(Context context) {
        ProbeReceiver receiver = new ProbeReceiver();
        expectedFilter = new IntentFilter();
        expectedFlags = Context.RECEIVER_NOT_EXPORTED;
        context.registerReceiver(receiver, expectedFilter, expectedFlags);
        if (registrations != 1) return 1;
        expectedFlags = 0;
        expectedPermission = "org.example.permission.PROBE";
        context.registerReceiver(receiver, expectedFilter, expectedPermission, null);
        if (registrations != 2) return 2;
        expectedFlags = Context.RECEIVER_EXPORTED;
        context.registerReceiver(receiver, expectedFilter, expectedPermission, null, expectedFlags);
        if (registrations != 3) return 3;
        android.os.Handler handler = new android.os.Handler(android.os.Looper.getMainLooper());
        ProbeReceiver second = new ProbeReceiver();
        context.registerReceiver(second, expectedFilter, expectedPermission, handler, expectedFlags);
        context.registerReceiver(second, expectedFilter, expectedPermission, handler, expectedFlags);
        return registrations == 4 ? 0 : 4;
    }

    public static int receiverText() {
        Object receiver = new ProbeReceiver();
        if (!"probe receiver".equals(String.valueOf(receiver))) return 1;
        return "probe receiver".equals(receiver.toString()) ? 0 : 2;
    }

    public static int rejectChangedHandler(Context context) {
        ProbeReceiver receiver = new ProbeReceiver();
        expectedFilter = new IntentFilter();
        context.registerReceiver(receiver, expectedFilter);
        android.os.Handler handler = new android.os.Handler(android.os.Looper.getMainLooper());
        try {
            context.registerReceiver(receiver, expectedFilter, null, handler);
            return 1;
        } catch (IllegalStateException mismatch) {
            String text = ((Throwable) mismatch).getMessage();
            if (!text.startsWith("Receiver probe receiver registered with differing handler (was "
                    + "Handler (android.app.ActivityThread$H) {")) return 2;
        }
        context.registerReceiver(receiver, expectedFilter);
        return registrations == 2 ? 0 : 3;
    }

    public static void clearOwner(IBinder binder) {
        ((Binder) binder).attachInterface(null, "android.app.IActivityManager");
    }

    public static Intent registerLocal(Context context, String action) {
        IntentFilter filter = new IntentFilter();
        filter.addAction(action);
        Intent result = context.registerReceiver(new ProbeReceiver(), filter);
        filter.addAction(Intent.ACTION_LOCALE_CHANGED);
        return result;
    }

    public static int schemes(Context context, String equivalent) {
        IntentFilter filter = new IntentFilter();
        if (filter.hasDataScheme("package") || filter.countDataSchemes() != 0) return 1;
        try {
            filter.getDataScheme(0);
            return 2;
        } catch (NullPointerException expected) {}
        try {
            filter.addDataScheme(null);
            return 3;
        } catch (NullPointerException expected) {}
        try {
            filter.getDataScheme(0);
            return 4;
        } catch (IndexOutOfBoundsException expected) {}
        filter.addAction(Intent.ACTION_PACKAGE_CHANGED);
        filter.addDataScheme(equivalent);
        filter.addDataScheme("package");
        filter.addDataScheme("Package");
        if (!filter.hasDataScheme("package") || filter.hasDataScheme(null)) return 5;
        if (filter.countDataSchemes() != 2 || filter.getDataScheme(0) != "package"
                || filter.getDataScheme(1) != "Package") return 6;
        if (filter.hasDataScheme("PACKAGE") || filter.countActions() != 1) return 7;
        expectedFilter = filter;
        context.registerReceiver(new ProbeReceiver(), filter);
        return registrations == 1 ? 0 : 8;
    }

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
                requireForeground != background && "org.droidvm.lifecycle".equals(callingPackage) &&
                callingFeatureId == null && userId == 0) starts++;
        return next;
    }

    public static int returnPackage(Context context, String name) {
        expected = new Intent(context, ProbeService.class);
        next = new ComponentName(name, "org.example.service.Test");
        final String intent = "Intent { xflg=0x4 cmp=org.droidvm.lifecycle/.ProbeService }";
        try {
            context.startForegroundService(expected);
            return "org.droidvm.lifecycle".equals(name) ? 0 : 1;
        } catch (SecurityException denial) {
            String message = ((Throwable) denial).getMessage();
            if ("!".equals(name)) {
                return ("Not allowed to start service " + intent
                        + " without permission org.example.service.Test").equals(message) ? 0 : 2;
            }
            if ("!!".equals(name)) {
                return ("Unable to start service " + intent
                        + ": org.example.service.Test").equals(message) ? 0 : 3;
            }
            return 4;
        } catch (android.app.ForegroundServiceStartNotAllowedException denial) {
            if (!"?".equals(name)) return 5;
            return ("Not allowed to start service " + intent
                    + ": org.example.service.Test").equals(((Throwable) denial).getMessage()) ? 0 : 6;
        }
    }

    public static boolean deniedByAppOps(Context context) {
        try {
            context.startForegroundService(new Intent(context, ProbeService.class));
            return false;
        } catch (SecurityException denial) {
            String message = "Unable to start service Intent { xflg=0x4"
                    + " cmp=org.droidvm.lifecycle/.ProbeService }: foreground not allowed as per app op";
            return message.equals(((Throwable) denial).getMessage());
        }
    }

    public static int startBackground(Context context) {
        background = true;
        expected = new Intent(context, ProbeService.class);
        next = new ComponentName("org.droidvm.lifecycle", "org.droidvm.lifecycle.ProbeService");
        if (context.startService(expected) != next || starts != 1) return 1;
        next = new ComponentName("?", "restricted");
        try {
            context.startService(expected);
            return 2;
        } catch (android.app.BackgroundServiceStartNotAllowedException denied) {
            String expectedMessage = "Not allowed to start service Intent { xflg=0x4"
                    + " cmp=org.droidvm.lifecycle/.ProbeService }: restricted";
            if (!expectedMessage.equals(((Throwable) denied).getMessage())) return 3;
        }
        return starts == 2 ? 0 : 4;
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
