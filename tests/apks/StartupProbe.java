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

    public static int algorithms() throws Exception {
        byte[] digest = java.security.MessageDigest.getInstance("SHA-256").digest(new byte[0]);
        if (digest.length != 32 || digest[0] != (byte) 0xe3) return 1;
        byte[] key = new byte[16];
        javax.crypto.Mac mac = javax.crypto.Mac.getInstance("HmacSHA256");
        mac.init(new javax.crypto.spec.SecretKeySpec(key, "HmacSHA256"));
        byte[] tag = mac.doFinal(new byte[0]);
        if (tag.length != 32 || tag[0] != (byte) 0xb6) return 2;
        javax.crypto.Cipher cipher = javax.crypto.Cipher.getInstance("AES/GCM/NoPadding");
        cipher.init(javax.crypto.Cipher.ENCRYPT_MODE, new javax.crypto.spec.SecretKeySpec(key, "AES"),
                    new javax.crypto.spec.GCMParameterSpec(128, new byte[12]));
        byte[] sealed = cipher.doFinal(new byte[0]);
        if (sealed.length != 16 || sealed[0] != 0x58) return 3;
        java.security.KeyStore store = java.security.KeyStore.getInstance("AndroidKeyStore");
        store.load(null, null);
        if (!store.containsAlias("probe") || store.size() != 1) return 4;
        if (java.security.Signature.getInstance("Ed25519") == null) return 5;
        return 0;
    }

    static final class Local {
        public Local() {}
    }

    public static abstract class Parent {
        private Object value;
        public Parent() {}
        public Parent(String value) {}
    }

    public static final class Child extends Parent {
        public final int number;
        public final Context context;
        public Child() { number = 0; context = null; }
        public Child(Application app, int n, boolean flag, long a, long b, android.content.Intent intent) {
            this(app, n);
        }
        public Child(Context context, int number) {
            this.number = number;
            this.context = context;
        }
        private Child(int number) { this(); }
        protected Child(Context base) { this(); }
    }

    public static final class Throws {
        public Throws() { throw new IllegalStateException("direct"); }
    }
    public static final class NoDefault {
        public NoDefault(Application app) {}
    }
    public static final class Private {
        private Private() {}
    }

    private static void mirrorText(Class<?> type, String expected, boolean isInterface) {
        Object object = type;
        if (type.isInterface() != isInterface || !expected.equals(type.toString())
                || !expected.equals(object.toString()) || !expected.equals(String.valueOf(object))
                || !expected.equals(new StringBuilder().append(object).toString()))
            throw new IllegalStateException("wrong class mirror text");
    }

    private void reflectedAttach() throws ReflectiveOperationException {
        try {
            Application.class.getMethod("attach", Context.class);
            throw new IllegalStateException("public attach");
        } catch (NoSuchMethodException expected) {}
        java.lang.reflect.Method attach = Application.class.getDeclaredMethod("attach", Context.class);
        StartupProbe delegate = new StartupProbe();
        Context context = super.getBaseContext();
        try {
            attach.invoke(delegate, context);
            throw new IllegalStateException("unchecked attach");
        } catch (IllegalAccessException expected) {}
        attach.setAccessible(true);
        Field loaded = Application.class.getDeclaredField("mLoadedApk");
        loaded.setAccessible(true);
        Field base = android.content.ContextWrapper.class.getDeclaredField("mBase");
        base.setAccessible(true);
        if (loaded.get(delegate) != null || base.get(delegate) != null)
            throw new IllegalStateException("early attach write");
        if (attach.invoke(delegate, context) != null || delegate.manager != manager
                || base.get(delegate) != context || loaded.get(delegate) != loaded.get(this)
                || loaded.get(delegate) == null)
            throw new IllegalStateException("incomplete reflected attach");
        try {
            attach.invoke(delegate, this);
            throw new IllegalStateException("repeated attach");
        } catch (java.lang.reflect.InvocationTargetException expected) {
            if (!(expected.getCause() instanceof IllegalStateException)) throw expected;
        }
        StartupProbe wrapped = new StartupProbe();
        attach.invoke(wrapped, this);
        if (base.get(delegate) != context || base.get(wrapped) != this || loaded.get(wrapped) != loaded.get(this))
            throw new IllegalStateException("wrapped context binding");
    }

    private static void reflectionExceptions() throws ReflectiveOperationException {
        String reason = "member missing from " + Child.class;
        try {
            throw new NoSuchMethodException(reason);
        } catch (NoSuchMethodException expected) {
            if (expected.getMessage() != reason) throw expected;
        }
        try {
            throw new NoSuchFieldException(reason);
        } catch (NoSuchFieldException expected) {
            if (expected.getMessage() != reason) throw expected;
        }
        if (new NoSuchMethodException().getMessage() != null
                || new NoSuchFieldException().getMessage() != null)
            throw new IllegalStateException("unexpected exception message");
    }

    private static void rootLookup() throws ReflectiveOperationException {
        int misses = 0;
        for (Class<?> c = Child.class; c != null; c = c.getSuperclass()) {
            try {
                c.getDeclaredMethod("absentFromHierarchy");
                throw new IllegalStateException("unexpected method");
            } catch (NoSuchMethodException expected) {
                misses++;
            }
        }
        if (misses != 3) throw new IllegalStateException("incomplete superclass walk");
        java.lang.reflect.Method method = Object.class.getDeclaredMethod("toString");
        method.setAccessible(true);
        if (!method.isAccessible() || Object.class.getDeclaredMethod("toString").isAccessible())
            throw new IllegalStateException("shared method access");
        Child.class.getMethod("getClass");
        Object.class.getDeclaredMethod("wait", long.class, int.class);
        Object.class.getDeclaredMethod("clone");
        try {
            Object.class.getMethod("clone");
            throw new IllegalStateException("protected method exposed");
        } catch (NoSuchMethodException expected) {}
        try {
            Object.class.getDeclaredConstructor(String.class);
            throw new IllegalStateException("unexpected root constructor");
        } catch (NoSuchMethodException expected) {}
        if (Object.class.getConstructor().newInstance().getClass() != Object.class)
            throw new IllegalStateException("wrong root instance");
    }

    private void directConstruction() throws ReflectiveOperationException {
        Object value = Class.forName("org.droidvm.lifecycle.StartupProbe$Child", true, getClassLoader()).newInstance();
        if (!(value instanceof Child)) throw new IllegalStateException("class instance");
        NoDefault.class.getConstructor(Application.class).newInstance(this);
        for (Class<?> type : new Class<?>[]{NoDefault.class, Parent.class, int.class, Child[].class}) {
            try {
                type.newInstance();
                throw new IllegalStateException("invalid class instance");
            } catch (InstantiationException expected) {}
        }
        try {
            Private.class.newInstance();
            throw new IllegalStateException("private access");
        } catch (IllegalAccessException expected) {}
        try {
            Throws.class.newInstance();
            throw new IllegalStateException("missing constructor failure");
        } catch (IllegalStateException expected) {
            if (!"direct".equals(expected.getMessage())) throw expected;
        }
    }

    private void publicConstructors() throws ReflectiveOperationException {
        if (Local.class.getConstructor().newInstance() == null)
            throw new IllegalStateException("same package access");
        java.lang.reflect.Constructor<?> other =
                Class.forName("org.droidvm.library.Hidden").getDeclaredConstructor();
        try {
            other.newInstance();
            throw new IllegalStateException("cross-package access");
        } catch (IllegalAccessException expected) {
            if (!("constructor invocation rejected: org/droidvm/library/Hidden flags=0x0010 <init>()V accessible=false "
                    + "(class inaccessible to org/droidvm/lifecycle/StartupProbe)").equals(expected.getMessage()))
                throw new IllegalStateException("missing constructor diagnostic");
        }
        other.setAccessible(true);
        if (other.newInstance() == null) throw new IllegalStateException("access override");
        java.lang.reflect.Constructor<Parent> parent = Parent.class.getConstructor();
        parent.setAccessible(true);
        try {
            parent.newInstance();
            throw new IllegalStateException("abstract class constructed");
        } catch (InstantiationException expected) {
            if (!("constructor invocation rejected: org/droidvm/lifecycle/StartupProbe$Parent "
                    + "flags=0x0401 <init>()V accessible=true (abstract class or interface)").equals(expected.getMessage()))
                throw new IllegalStateException("missing override diagnostic");
        }
        Class<Child> type = Child.class;
        if (type.getConstructors().length != 3 || type.getDeclaredConstructors().length != 5)
            throw new IllegalStateException("constructor visibility");
        type.getConstructor(Application.class, Integer.TYPE, Boolean.TYPE, Long.TYPE, Long.TYPE, android.content.Intent.class);
        try {
            type.getConstructor(Application.class, Integer.class, Boolean.TYPE, Long.TYPE, Long.TYPE, android.content.Intent.class);
            throw new IllegalStateException("boxed type matched primitive");
        } catch (NoSuchMethodException expected) {}
        for (Class<?> arg : new Class<?>[]{String.class, int.class, Context.class}) {
            try {
                type.getConstructor(arg);
                throw new IllegalStateException("inherited or nonpublic constructor");
            } catch (NoSuchMethodException expected) {}
        }
        java.lang.reflect.Constructor<Child> hidden = type.getDeclaredConstructor(int.class);
        try {
            hidden.newInstance(Integer.valueOf(42));
            throw new IllegalStateException("private constructor access");
        } catch (IllegalAccessException expected) {}
        hidden.setAccessible(true);
        if (hidden.newInstance(Integer.valueOf(42)) == null)
            throw new IllegalStateException("private constructor override");
        hidden.setAccessible(false);
        try {
            hidden.newInstance(Integer.valueOf(42));
            throw new IllegalStateException("stale override");
        } catch (IllegalAccessException expected) {}
        type.getDeclaredConstructor(Context.class);
        java.lang.reflect.Constructor<Child> first = type.getConstructor();
        first.setAccessible(true);
        if (type.getConstructor().isAccessible() || type.getConstructors()[0].isAccessible())
            throw new IllegalStateException("shared constructor access");
        if (!(first.newInstance() instanceof Child))
            throw new IllegalStateException("wrong constructed class");
        java.lang.reflect.Constructor<Child> ctor = type.getConstructor(Context.class, int.class);
        ctor.setAccessible(true);
        Child child = ctor.newInstance(this, Integer.valueOf(37));
        if (child.context != this || child.number != 37)
            throw new IllegalStateException("constructor arguments");
        Class<?> base = child.getClass().getSuperclass();
        if (base != Parent.class || base.getSuperclass() != Object.class
                || Object.class.getSuperclass() != null || Runnable.class.getSuperclass() != null
                || int.class.getSuperclass() != null || void.class.getSuperclass() != null
                || Child[][].class.getSuperclass() != Object.class)
            throw new IllegalStateException("wrong superclass");
        Field value = base.getDeclaredField("value");
        value.setAccessible(true);
        value.set(child, this);
        if (value.get(child) != this) throw new IllegalStateException("parent field");
    }

    @Override public void onCreate() {
        super.onCreate();
        try {
            mirrorText(Child.class, "class org.droidvm.lifecycle.StartupProbe$Child", false);
            mirrorText(String.class, "class java.lang.String", false);
            mirrorText(Runnable.class, "interface java.lang.Runnable", true);
            mirrorText(int.class, "int", false);
            mirrorText(void.class, "void", false);
            mirrorText(int[].class, "class [I", false);
            mirrorText(Runnable[][].class, "class [[Ljava.lang.Runnable;", false);
            reflectionExceptions();
            reflectedAttach();
            rootLookup();
            directConstruction();
            publicConstructors();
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
