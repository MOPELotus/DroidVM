package org.droidvm.lifecycle;

import android.app.Activity;
import android.app.Application;
import android.content.Context;
import android.content.Intent;
import android.content.SharedPreferences;
import android.content.res.Resources;
import android.database.sqlite.SQLiteDatabase;
import android.database.sqlite.SQLiteOpenHelper;
import android.util.TypedValue;
import android.os.Binder;
import android.os.Bundle;
import android.os.IBinder;
import android.os.IInterface;
import android.os.RemoteException;
import java.io.BufferedReader;
import java.io.Closeable;
import java.io.File;
import java.io.FileInputStream;
import java.io.FileNotFoundException;
import java.io.FileReader;
import java.io.IOException;
import java.io.InputStreamReader;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.locks.Lock;
import java.util.concurrent.locks.ReadWriteLock;
import java.util.concurrent.locks.ReentrantReadWriteLock;

public final class ProbeApp extends Application implements Application.ActivityLifecycleCallbacks, IInterface {
    public static boolean failOnCreate;
    private static void failStartup() { throw new IllegalStateException("startup probe"); }
    private static int initialized;
    public static final class LazyTarget {
        static { initialized++; }
    }

    static class BaseProxy extends Application {
        void bind(Context base) { attachBaseContext(base); }
    }

    static final class OverridingProxy extends BaseProxy {
        int calls;
        @Override protected void attachBaseContext(Context base) {
            calls++;
            super.attachBaseContext(base);
        }
        @Override public Context getBaseContext() {
            calls++;
            return super.getBaseContext();
        }
    }

    public static int inheritedBaseContext() {
        BaseProxy base = new BaseProxy();
        BaseProxy proxy = new BaseProxy();
        if (proxy.getBaseContext() != null) return 1;
        proxy.bind(base);
        android.content.ContextWrapper wrapper = proxy;
        if (wrapper.getBaseContext() != base) return 2;
        OverridingProxy child = new OverridingProxy();
        child.bind(base);
        wrapper = child;
        if (wrapper.getBaseContext() != base || child.calls != 2) return 3;
        try {
            child.bind(proxy);
            return 4;
        } catch (IllegalStateException expected) {
            return wrapper.getBaseContext() == base && child.calls == 4 ? 0 : 5;
        }
    }

    static final class QueueApp extends Application {
        final java.util.Queue<Object> queue = new java.util.LinkedList<>();
    }

    public static int linkedQueue() {
        java.util.Queue<Object> queue = new QueueApp().queue;
        if (!(queue instanceof java.util.Deque) || !(queue instanceof List)) return 1;
        if (!(queue instanceof Cloneable) || !(queue instanceof java.io.Serializable)) return 2;
        if (!(queue instanceof java.util.AbstractSequentialList) || queue instanceof java.util.RandomAccess) return 3;
        return queue == new QueueApp().queue ? 4 : 0;
    }

    static class Hashed {
        @Override public int hashCode() { return -42; }
    }
    static class Named extends Hashed {
        @Override public String toString() { return "named"; }
    }
    static final class Inherited extends Named {}

    public static Object sampleObject(int kind) {
        if (kind == 0) return new Object();
        if (kind == 1) return new Hashed();
        return new Inherited();
    }
    public static int objectHash(Object value) { return value.hashCode(); }
    public static String objectText(Object value) { return value.toString(); }
    public static String objectValue(Object value) { return String.valueOf(value); }

    @java.lang.annotation.Inherited
    @java.lang.annotation.Retention(java.lang.annotation.RetentionPolicy.RUNTIME)
    public @interface Factory {
        boolean singleton() default true;
        boolean disabled() default false;
        String[] tags() default {};
    }
    @Factory(singleton = false, tags = {"a", "b"})
    static class Annotated {}
    static final class Inherits extends Annotated {}
    @Factory static final class Defaults extends Annotated {}
    @interface Invisible {}
    @Invisible static final class NoRuntime {}

    private static Boolean singleton(Class<?> type) {
        Factory f = type.isAnnotationPresent(Factory.class) ? type.getAnnotation(Factory.class) : null;
        return Boolean.valueOf(f == null || f.singleton());
    }

    public static int annotationQueries() {
        Class<?> missing = NoRuntime.class;
        if (missing.isAnnotationPresent(Factory.class) || missing.getAnnotation(Factory.class) != null) return 1;
        if (missing.isAnnotationPresent(Invisible.class)) return 2;
        if (!Annotated.class.isAnnotationPresent(Factory.class)) return 3;
        Factory explicit = Annotated.class.getAnnotation(Factory.class);
        if (explicit == null || explicit.singleton()) return 4;
        if (!Inherits.class.isAnnotationPresent(Factory.class)
                || Inherits.class.getAnnotation(Factory.class).singleton()) return 5;
        if (!Defaults.class.getAnnotation(Factory.class).singleton()) return 6;
        if (explicit.disabled() || singleton(Annotated.class).booleanValue()
                || !singleton(missing).booleanValue() || !singleton(Defaults.class).booleanValue()) return 9;
        try {
            missing.isAnnotationPresent(null);
            return 7;
        } catch (NullPointerException expected) {}
        try {
            missing.getAnnotation(null);
            return 8;
        } catch (NullPointerException expected) {}
        return 0;
    }

    public static int builderEdits() {
        StringBuilder name = new StringBuilder(ProbeApp.class.getName());
        name.append("Impl");
        int start = name.lastIndexOf(".") + 1;
        if (name.deleteCharAt(start) != name || name.insert(start, "impl.") != name) return 1;
        if (!"org.droidvm.lifecycle.impl.robeAppImpl".equals(name.toString())) return 2;
        if (name.lastIndexOf("absent") != -1 || name.lastIndexOf("") != name.length()) return 3;
        try {
            name.deleteCharAt(name.length());
            return 4;
        } catch (StringIndexOutOfBoundsException expected) {}
        try {
            name.insert(-1, "bad");
            return 5;
        } catch (StringIndexOutOfBoundsException expected) {}
        try {
            name.lastIndexOf(null);
            return 6;
        } catch (NullPointerException expected) {}
        if (name.insert(name.length(), (String) null) != name) return 7;
        return "org.droidvm.lifecycle.impl.robeAppImplnull".equals(name.toString()) ? 0 : 8;
    }

    public static int mirrorKeys() {
        ConcurrentHashMap<Class<?>, String> map = new ConcurrentHashMap<>();
        if (map.get(ProbeApp.class) != null) return 1;
        if (map.put(ProbeApp.class, "app") != null) return 2;
        if (map.put(int.class, "int") != null) return 3;
        if (map.put(String[].class, "array") != null) return 4;
        if (map.put(ProbeApp.class, "updated") != "app") return 5;
        if (map.get(ProbeApp.class) != "updated" || map.get(int.class) != "int"
                || map.get(String[].class) != "array" || map.get(Integer.class) != null) return 6;
        return 0;
    }

    public static int copyArrays() {
        int[] numbers = {1, 2, 3, 4};
        System.arraycopy(numbers, 0, numbers, 1, 3);
        if (numbers[1] != 1 || numbers[2] != 2 || numbers[3] != 3) return 1;
        System.arraycopy(numbers, 1, numbers, 0, 3);
        if (numbers[0] != 1 || numbers[1] != 2 || numbers[2] != 3) return 2;

        Object[] objects = {"one", "two", numbers};
        String[] target = {"old", "old", "old"};
        try {
            System.arraycopy(objects, 0, target, 0, 3);
            return 3;
        } catch (ArrayStoreException expected) {
            if (target[0] != objects[0] || target[1] != objects[1] || target[2] != "old") return 4;
        }
        System.arraycopy(objects, 0, objects, 1, 2);
        if (objects[1] != target[0] || objects[2] != target[1]) return 5;
        try {
            System.arraycopy(null, 0, numbers, 0, 0);
            return 6;
        } catch (NullPointerException expected) {}
        try {
            System.arraycopy(numbers, 1, numbers, 0, Integer.MAX_VALUE);
            return 7;
        } catch (IndexOutOfBoundsException expected) {}
        try {
            System.arraycopy(numbers, 0, new float[0], 0, 0);
            return 8;
        } catch (ArrayStoreException expected) {}
        return 0;
    }

    public String contextText() { return String.valueOf(super.getBaseContext()); }
    public int contextHash() { return super.getBaseContext().hashCode(); }

    public static int explicitClassLookup(Context context) throws ClassNotFoundException {
        ClassLoader loader = context.getClassLoader();
        String name = "org.droidvm.lifecycle.ProbeApp$LazyTarget";
        Class<?> loaded = Class.forName(name, false, loader);
        if (initialized != 0 || loaded.getClassLoader() != loader) return 1;
        Class.forName("[Lorg.droidvm.lifecycle.ProbeApp$LazyTarget;", true, loader);
        if (initialized != 0) return 2;
        try {
            Class.forName(name, true, null);
            return 3;
        } catch (ClassNotFoundException expected) {
            if (initialized != 0) return 4;
        }
        if (Class.forName("java.lang.String", false, null) != String.class) return 5;
        try {
            Class.forName("absent.example.Missing", false, loader);
            return 6;
        } catch (ClassNotFoundException expected) {
            if (!"absent.example.Missing".equals(expected.getMessage())) return 7;
        }
        if (Class.forName(name, true, loader) != loaded || initialized != 1) return 8;
        if (Class.forName(name) != loaded || initialized != 1) return 9;
        return 0;
    }

    public static ClassLoader contextLoader(Context context) throws ClassNotFoundException {
        ClassLoader loader = context.getClassLoader();
        if (loader != ProbeApp.class.getClassLoader()) return null;
        if (loader.loadClass("org.droidvm.lifecycle.ProbeApp") != ProbeApp.class) return null;
        return loader;
    }

    public int observedProcesses(boolean missing) {
        android.app.ActivityManager manager =
            (android.app.ActivityManager) getSystemService(Context.ACTIVITY_SERVICE);
        int count = 0;
        for (android.app.ActivityManager.RunningAppProcessInfo row : manager.getRunningAppProcesses()) {
            if (missing) return row.importanceReasonCode;
            if (count == 0) {
                if (!"org.droidvm.lifecycle".equals(row.processName) || row.pid != 42
                        || row.uid != 10000 || row.importance != 100) return -1;
            } else if (!"org.droidvm.lifecycle:worker".equals(row.processName)
                    || row.pid != 43 || row.uid != 10000 || row.importance != 300) return -2;
            row.pid = 0;
            count++;
        }
        return count;
    }

    public int cachedActivityManager() {
        Object first = getSystemService(Context.ACTIVITY_SERVICE);
        if (!(first instanceof android.app.ActivityManager)) return 1;
        return first == getSystemService(Context.ACTIVITY_SERVICE) ? 0 : 2;
    }

    private static final class ProbeFrame implements android.view.Choreographer.FrameCallback {
        int calls;
        @Override public void doFrame(long time) { calls++; }
    }

    public static void loadProbeLibrary() {
        System.loadLibrary("probe.v1");
    }

    public static int loadProbeLibraryCatching() {
        try {
            System.loadLibrary("probe.v1");
            return 0;
        } catch (UnsatisfiedLinkError expected) {
            return 1;
        }
    }

    public static int postFrames() {
        android.view.Choreographer c = android.view.Choreographer.getInstance();
        if (c != android.view.Choreographer.getInstance()) return -1;
        ProbeFrame cb = new ProbeFrame();
        try {
            c.postFrameCallback(null);
            return -2;
        } catch (IllegalArgumentException expected) {
            c.postFrameCallbackDelayed(cb, 17L);
            c.postFrameCallback(cb);
            c.postFrameCallback(cb);
        }
        return cb.calls;
    }

    public static int lockState() {
        ReentrantReadWriteLock concrete = new ReentrantReadWriteLock();
        ReadWriteLock both = concrete;
        Lock writer = both.writeLock();
        Lock reader = both.readLock();
        if (writer != concrete.writeLock() || reader != concrete.readLock()) return 1;
        writer.lock();
        reader.lock();
        writer.unlock();
        if (writer.tryLock()) return 2;
        reader.unlock();
        try {
            reader.unlock();
            return 3;
        } catch (IllegalMonitorStateException expected) {
            if (!writer.tryLock()) return 4;
            writer.unlock();
            return 5;
        }
    }

    private static final class ProbeDatabase extends SQLiteOpenHelper {
        ProbeDatabase(Context context, int version) {
            super(context, "probe.db", null, version);
        }

        @Override public void onCreate(SQLiteDatabase db) {
            throw new IllegalStateException("unexpected database creation");
        }

        @Override public void onUpgrade(SQLiteDatabase db, int from, int to) {
            throw new IllegalStateException("unexpected database upgrade");
        }
    }

    public int databaseHelpers() {
        try {
            new ProbeDatabase(this, 0);
            return 1;
        } catch (IllegalArgumentException expected) {
            if (!"Version must be >= 1, was 0".equals(((Throwable) expected).getMessage())) {
                return 2;
            }
        }
        ProbeDatabase first = new ProbeDatabase(this, 1);
        return first == new ProbeDatabase(this, 2) ? 3 : 0;
    }

    public String databasePath() {
        File db = getDatabasePath("probe.db");
        if (db.exists()) throw new IllegalStateException("unexpected database file");
        return db.getPath();
    }

    public static int paintState() {
        android.text.TextPaint first = new android.text.TextPaint();
        android.graphics.Paint second = new android.text.TextPaint(0);
        first.setTextSize(10.0f);
        first.setTextSize(-1.0f);
        return (int) first.getTextSize() * 1000 + (int) second.getTextSize() * 10
                + (int) first.density + first.underlineColor;
    }

    private int comparisons;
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
        if (failOnCreate) failStartup();
        if (getApplicationContext() != this) {
            throw new IllegalStateException("wrong application identity");
        }
        registerActivityLifecycleCallbacks(this);
        registerActivityLifecycleCallbacks(this);
        unregisterActivityLifecycleCallbacks(this);
        unregisterActivityLifecycleCallbacks(this);
        unregisterActivityLifecycleCallbacks(this);
        if (comparisons != 2) {
            throw new IllegalStateException("callback removal count");
        }
        String[] source = new String[] {attached};
        List<String> view = Arrays.asList(source);
        Object[] snapshot = view.toArray();
        source[0] = null;
        ArrayList<String> copy = new ArrayList<>();
        Class<?> expected = getApplicationInfo().targetSdkVersion < 35 ? String[].class : Object[].class;
        if (!copy.addAll(view) || copy.toArray()[0] != null
                || snapshot[0] != attached || snapshot.getClass() != expected) {
            throw new IllegalStateException("array view or snapshot");
        }
        published = attached;
        sequence = sequence * 10 + 4;
    }

    @Override
    public boolean equals(Object other) {
        comparisons++;
        return this == other;
    }

    @Override public void onActivityCreated(Activity activity, Bundle state) {}
    @Override public void onActivityStarted(Activity activity) {}
    @Override public void onActivityResumed(Activity activity) {}
    @Override public void onActivityPaused(Activity activity) {}
    @Override public void onActivityStopped(Activity activity) {}
    @Override public void onActivitySaveInstanceState(Activity activity, Bundle state) {}
    @Override public void onActivityDestroyed(Activity activity) {}

    public boolean attachProbe() {
        ProbeProvider provider = new ProbeProvider();
        provider.attachInfo(this, null);
        provider.attachInfo(null, null);
        return provider.getContext() == this && provider.creations == 1
                && provider.attachments == 2 && provider.created;
    }

    public String canonicalCache() throws IOException {
        Context context = this;
        File cache = context.getCacheDir();
        File copy = new File(cache, "pending/../reports").getCanonicalFile();
        if (cache != getCacheDir() || cache == copy
                || !copy.getCanonicalPath().equals(copy.getPath())) {
            throw new IllegalStateException("cache identity");
        }
        return copy.getPath();
    }

    public long saveLong() {
        SharedPreferences prefs = getSharedPreferences("wide", MODE_PRIVATE);
        SharedPreferences.Editor editor = prefs.edit().putLong("key", Long.MIN_VALUE);
        if (prefs.getLong("key", Long.MAX_VALUE) != Long.MAX_VALUE || !editor.commit()) {
            throw new IllegalStateException("long publication");
        }
        return prefs.getLong("key", 0);
    }

    public int primaryColor() {
        Resources.Theme theme = getTheme();
        TypedValue value = new TypedValue();
        int key = android.R.attr.colorPrimary;
        if (theme != getTheme() || !theme.resolveAttribute(key, value, false)
                || value.type != TypedValue.TYPE_REFERENCE) {
            throw new IllegalStateException("theme reference");
        }
        value.string = "stale";
        if (!theme.resolveAttribute(key, value, true) || value.string != null
                || value.type < TypedValue.TYPE_FIRST_COLOR_INT
                || value.type > TypedValue.TYPE_LAST_COLOR_INT) {
            throw new IllegalStateException("theme color");
        }
        return value.data;
    }

    private Binder localBinder;

    @Override
    public IBinder asBinder() {
        if (localBinder == null) {
            localBinder = new Binder();
            localBinder.attachInterface(this, "org.droidvm.lifecycle.Local");
        }
        return localBinder;
    }

    public int validateBinder() throws RemoteException {
        String name = "org.droidvm.lifecycle.Local";
        Binder token = new Binder(name);
        if (!token.pingBinder() || !token.isBinderAlive()) return 1;
        if (token.getInterfaceDescriptor() != name || token.queryLocalInterface(name) != null) return 2;
        IBinder service = asBinder();
        if (!service.pingBinder() || !service.isBinderAlive()) return 3;
        if (service.getInterfaceDescriptor() != name || service.queryLocalInterface(name) != this) return 4;
        if (service.queryLocalInterface("other") != null || service.queryLocalInterface(null) != null) return 5;
        token.attachInterface(this, name);
        if (token.queryLocalInterface(name) != this) return 6;
        token.attachInterface(null, null);
        if (token.queryLocalInterface(name) != null || token.getInterfaceDescriptor() != null) return 7;
        return 0;
    }

    public int validateServices() {
        try {
            startForegroundService(null);
            return 1;
        } catch (NullPointerException expected) {
            // The null argument fails before validation can inspect a component.
        }
        try {
            startForegroundService(new Intent());
            return 2;
        } catch (IllegalArgumentException expected) {
            if (!"Service Intent must be explicit: Intent {  }".equals(
                    ((Throwable) expected).getMessage())) return 3;
        }
        try {
            startForegroundService(new Intent("org.droidvm.lifecycle.START"));
            return 4;
        } catch (IllegalArgumentException expected) {
            String message = "Service Intent must be explicit: Intent { act=org.droidvm.lifecycle.START }";
            return message.equals(((Throwable) expected).getMessage()) ? 0 : 5;
        }
    }

    public int xmlStatus(int resource) {
        try {
            int id = resource == -1 ? android.R.integer.config_shortAnimTime : resource;
            getResources().getXml(id).close();
            return 1;
        } catch (Resources.NotFoundException missing) {
            String message = missing.getMessage();
            if (message != missing.getLocalizedMessage()) return 6;
            if (message == null || message.isEmpty()) return 5;
            Throwable cause = missing.getCause();
            if (cause == null) return 2;
            return cause instanceof java.io.FileNotFoundException ? 3 : 4;
        }
    }

    public static int resourceCookie(TypedValue value, int resource) {
        if (value.type != TypedValue.TYPE_STRING || value.resourceId != resource
                || value.string == null) {
            return -1;
        }
        return value.assetCookie;
    }

    @SuppressWarnings("deprecation")
    public String preferenceLabel(int resource) {
        android.preference.PreferenceManager.setDefaultValues(this, resource, false);
        return android.preference.PreferenceManager.getDefaultSharedPreferences(this)
                .getString("caption", null);
    }

    public String readAppString(int id) {
        return getString(id);
    }

    public boolean detachedProvider() {
        ProbeProvider provider = new ProbeProvider();
        return provider.getContext() == null && !provider.created;
    }

    public int stagePreferences() {
        SharedPreferences prefs = getSharedPreferences("probe", MODE_PRIVATE);
        SharedPreferences.Editor first = prefs.edit();
        SharedPreferences.Editor second = prefs.edit();
        if (first == second || first.putBoolean("enabled", true)
                .putString("name", attached).remove("missing").clear() != first) {
            return 1;
        }
        if (prefs.getBoolean("enabled", false) || prefs.getString("name", null) != null) {
            return 2;
        }
        return 0;
    }

    public int commitPreferences() {
        SharedPreferences prefs = getSharedPreferences("probe", MODE_PRIVATE);
        if (!prefs.edit().putBoolean("enabled", true).putString("name", attached).commit()) {
            return 1;
        }
        if (!prefs.getBoolean("enabled", false) || prefs.getString("name", null) != attached) {
            return 2;
        }
        if (!prefs.edit().remove("enabled").commit()) {
            return 3;
        }
        return prefs.getBoolean("enabled", false) ? 4 : 0;
    }

    public boolean applyPreferences() {
        SharedPreferences prefs = getSharedPreferences("delayed", MODE_PRIVATE);
        prefs.edit().putBoolean("visible", true).apply();
        return prefs.getBoolean("visible", false);
    }

    static final class Sequence implements CharSequence {
        public int length() { return 1; }
        public char charAt(int i) { return 'x'; }
        public CharSequence subSequence(int start, int end) { return "x"; }
        public String toString() { return "z"; }
    }

    public static int stringBufferArguments() {
        StringBuffer buffer = new StringBuffer("a");
        if (!"ba".contains(buffer) || !"a".contentEquals(buffer)) return 1;
        if (buffer.append("😀") != buffer || buffer.length() != 3) return 2;
        if (!"ba😀".contains(buffer) || "a".contains(buffer)) return 3;
        CharSequence sequence = buffer;
        if (!"a😀".contentEquals(sequence) || !"a😀".equals(buffer.toString())) return 4;
        if (!"abc".contains(new StringBuffer())) return 5;
        return 0;
    }

    public static int stringOperations() {
        String text = "a😀ba😀b";
        if (!text.contains("😀") || text.contains("bb") || !text.contains("")) return 1;
        StringBuilder builder = new StringBuilder("😀b");
        if (!text.contains(builder) || !"😀b".contentEquals(builder)) return 2;
        Sequence seq = new Sequence();
        if (!"z".contains(seq) || !"x".contentEquals(seq) || "z".contentEquals(seq)) return 3;
        if (text.indexOf("😀b") != 1 || text.indexOf("😀b", 2) != 5) return 4;
        if (text.indexOf(0x1f600) != 1 || text.indexOf(0x1f600, 2) != 5) return 5;
        if (text.lastIndexOf(0x1f600) != 5 || text.lastIndexOf(0x1f600, 4) != 1) return 6;
        if (text.lastIndexOf("😀b") != 5 || text.lastIndexOf("😀b", 1) != 1) return 7;
        if (text.indexOf("", 99) != 8 || text.lastIndexOf("", -1) != -1) return 8;
        if (text.indexOf(0x110000) != -1 || text.indexOf(0xde00) != 2) return 9;
        if ("A".compareTo("Z") != -25 || "Aa".compareToIgnoreCase("aD") != -3) return 10;
        if (!"İıΣ".equalsIgnoreCase("iiς") || "ß".equalsIgnoreCase("SS")) return 11;
        if (text.equalsIgnoreCase(null) || text.concat("") != text) return 12;
        if (text.concat("!").intern() != "a😀ba😀b!") return 13;
        if (!"null".equals(String.valueOf((Object) null))) return 14;
        try {
            text.contains(null);
            return 15;
        } catch (NullPointerException expected) {
            return 0;
        }
    }

    public static int processCommandLine() throws IOException {
        File present = new File("/proc/1/cmdline");
        if (!present.exists() || new File("/proc/27/cmdline").exists()) return 1;
        FileInputStream input = new FileInputStream(present);
        byte[] bytes = new byte[4096];
        int n = input.read(bytes, 0, bytes.length);
        if (n != 5 || bytes[0] != 65 || bytes[1] != 0 || bytes[2] != -1
                || bytes[3] != 66 || bytes[4] != 0) return 2;
        if (input.read(bytes, n, bytes.length - n) != -1) return 3;
        input.close();
        return 0;
    }

    public static int fileReaders() throws IOException {
        FileReader file = new FileReader("/guest/text");
        if (file.getClass() != FileReader.class) return 1;
        char[] one = new char[1];
        if (file.read(new char[0]) != 0) return 2;
        if (file.read(one) != 1 || one[0] != 0xd83d) return 3;
        java.io.Reader reader = file;
        if (reader.read(one) != 1 || one[0] != 0xde00) return 4;
        char[] rest = new char[8];
        if (file.read(rest) != 2 || rest[0] != '文' || rest[1] != 10) return 5;
        if (file.read(one) != -1) return 6;
        file.close();
        file.close();
        try {
            file.read(one);
            return 7;
        } catch (IOException expected) {}
        BufferedReader lines = new BufferedReader(new FileReader(new File("/guest/text")));
        if (!"😀文".equals(lines.readLine()) || lines.readLine() != null) return 8;
        lines.close();
        try {
            new FileReader("/guest/missing");
            return 9;
        } catch (FileNotFoundException expected) {}
        try {
            new FileReader(new File("/guest/missing"));
            return 10;
        } catch (FileNotFoundException expected) {
            return 0;
        }
    }

    public static String readGuestLines() throws IOException {
        BufferedReader reader = new BufferedReader(
                new InputStreamReader(new FileInputStream("/guest/text")));
        String first = reader.readLine();
        if (!"".equals(reader.readLine()) || !"done".equals(reader.readLine())
                || reader.readLine() != null) {
            throw new IllegalStateException("unexpected line boundaries");
        }
        Closeable source = reader;
        source.close();
        reader.close();
        try {
            reader.readLine();
            throw new IllegalStateException("read after close");
        } catch (IOException expected) {
            return first;
        }
    }

    public static String publishedName() {
        return published;
    }

    public static int intentExtras() {
        android.content.Intent intent = new android.content.Intent();
        long wide = -4294967301L;
        if (intent.getExtras() != null || intent.getIntExtra("i", -7) != -7
                || intent.getLongExtra("w", wide) != wide) return 1;
        String[] names = new String[]{"A", "B"};
        byte[] bytes = new byte[]{-1, 2};
        if (intent.putExtra("i", 2).putExtra("w", wide).putExtra("b", true)
                .putExtra("s", "text").putExtra("bytes", bytes).putExtra("names", names)
                .putExtra("i", 42) != intent) return 2;
        if (intent.getIntExtra("i", -1) != 42 || intent.getLongExtra("w", 0) != wide
                || !intent.getBooleanExtra("b", false) || !"text".equals(intent.getStringExtra("s"))
                || intent.getByteArrayExtra("bytes") != bytes
                || intent.getStringArrayExtra("names") != names) return 3;
        android.os.Bundle copy = intent.getExtras();
        if (copy.getByteArray("bytes") != bytes || copy.getStringArray("names") != names
                || !copy.getBoolean("b") || copy.getLong("w") != wide) return 4;
        copy.putInt("i", 3);
        copy.putString("s", null);
        if (copy.getInt("i") != 3 || copy.getString("s") != null
                || intent.getIntExtra("i", 0) != 42 || intent.getStringExtra("s") == null) return 5;
        android.os.Bundle fresh = new android.os.Bundle();
        fresh.putByteArray("bytes", bytes);
        fresh.putStringArray("names", names);
        fresh.putLong("w", wide);
        fresh.putBoolean("b", true);
        fresh.putString(null, "null-key");
        if (!fresh.getBoolean("b", false) || fresh.getLong("w", 0) != wide
                || fresh.getByteArray("bytes") != bytes || fresh.getStringArray("names") != names
                || !"null-key".equals(fresh.getString(null))) return 6;
        int[] ints = new int[2];
        long[] longs = new long[1];
        boolean[] flags = new boolean[3];
        intent.putExtra("ints", ints).putExtra("longs", longs).putExtra("flags", flags);
        if (intent.getIntArrayExtra("ints") != ints || intent.getLongArrayExtra("longs") != longs
                || intent.getBooleanArrayExtra("flags") != flags) return 7;
        intent.putExtra("s", (String) null);
        if (intent.getStringExtra("s") != null || intent.getExtras().getString("s") != null) return 8;
        if (intent.getIntExtra("w", -4) != -4 || intent.getLongExtra("i", wide) != wide) return 9;
        return 0;
    }

    @SuppressWarnings("unchecked")
    public int reflectedContextFields() throws ReflectiveOperationException {
        Context base = super.getBaseContext();
        Class<?> type = base.getClass();
        java.lang.reflect.Field outer = type.getDeclaredField("mOuterContext");
        outer.setAccessible(true);
        if (outer.get(base) != this) return 1;
        outer.set(base, base);
        if (outer.get(base) != base) return 2;
        outer.set(base, this);
        java.lang.reflect.Field main = type.getDeclaredField("mMainThread");
        main.setAccessible(true);
        Object thread = main.get(base);
        java.lang.reflect.Field app = thread.getClass().getDeclaredField("mInitialApplication");
        app.setAccessible(true);
        if (app.get(thread) != this) return 3;
        java.lang.reflect.Field apps = thread.getClass().getDeclaredField("mAllApplications");
        apps.setAccessible(true);
        List<Application> all = (List<Application>) apps.get(thread);
        if (all.size() != 1) return 4;
        all.clear();
        if (!all.isEmpty() || !all.add(this) || all.size() != 1) return 7;
        java.lang.reflect.Field pkg = type.getDeclaredField("mPackageInfo");
        pkg.setAccessible(true);
        Object loaded = pkg.get(base);
        java.lang.reflect.Field linked = loaded.getClass().getDeclaredField("mActivityThread");
        linked.setAccessible(true);
        if (linked.get(loaded) != thread) return 8;
        try {
            type.getDeclaredField("mAttributionSource");
            return 5;
        } catch (NoSuchFieldException blocked) {
            try {
                type.getDeclaredField("mCacheDir");
                return 6;
            } catch (NoSuchFieldException targetRestricted) {
                return 0;
            }
        }
    }

    public int reflectedPrivateFields() throws ReflectiveOperationException {
        java.lang.reflect.Field text = ProbeApp.class.getDeclaredField("attached");
        if (text.isAccessible()) return -1;
        text.setAccessible(true);
        if (!text.isAccessible() || text.get(this) != attached) return -2;
        String previous = attached;
        text.set(this, null);
        if (attached != null) return -3;
        text.set(this, previous);
        if (attached != previous) return -4;
        text.setAccessible(false);
        if (text.isAccessible()) return -5;

        java.lang.reflect.Field number = ProbeApp.class.getDeclaredField("comparisons");
        number.setAccessible(true);
        number.set(this, Integer.valueOf(37));
        if (comparisons != 37) return -6;
        comparisons = 42;
        return ((Integer) number.get(this)).intValue();
    }
}
