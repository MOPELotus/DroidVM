package org.droidvm.lifecycle;

import android.app.ActivityManager;
import android.app.Application;
import android.content.Context;
import java.lang.reflect.Field;

public final class StartupProbe extends Application {
    private ActivityManager manager;
    private static int attempts = 7;

    public StartupProbe() {}
    private StartupProbe(int unused) {}

    @Override protected void attachBaseContext(Context base) {
        super.attachBaseContext(base);
        manager = (ActivityManager) base.getSystemService(Context.ACTIVITY_SERVICE);
        if (manager == null) throw new IllegalStateException("missing activity manager");
    }

    public static int dates() throws Exception {
        java.text.SimpleDateFormat fmt = new java.text.SimpleDateFormat("yyyy-MM-dd HH:mm:ss");
        fmt.setTimeZone(java.util.TimeZone.getTimeZone("America/New_York"));
        String text = fmt.format(new java.util.Date(0L));
        if (!"1969-12-31 19:00:00".equals(text)) return 1;
        if (fmt.parse(text).getTime() != 0L) return 2;
        java.util.Calendar calendar = java.util.Calendar.getInstance();
        calendar.setTimeInMillis(0L);
        if (calendar.get(java.util.Calendar.YEAR) != 1970) return 3;
        if (!"January".equals(fmt.getDateFormatSymbols().getMonths()[0])) return 4;
        if (!"12,345".equals(java.text.NumberFormat.getIntegerInstance().format(12345L))) return 5;
        return 0;
    }

    @Override public void onCreate() {
        super.onCreate();
        try {
            Field[] fields = StartupProbe.class.getDeclaredFields();
            if (fields.length != 2 || StartupProbe.class.getDeclaredConstructors().length != 2) {
                throw new IllegalStateException("unexpected declared members");
            }
            Field field = StartupProbe.class.getDeclaredField("manager");
            field.setAccessible(true);
            if (fields[0].isAccessible()) throw new IllegalStateException("shared access flag");
            Field counter = StartupProbe.class.getDeclaredField("attempts");
            counter.setAccessible(true);
            if (((Integer) counter.get(null)).intValue() != 7) throw new IllegalStateException("static read");
            counter.set(this, Integer.valueOf(19));
            if (attempts != 19) throw new IllegalStateException("static write");
            attempts = 7;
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
