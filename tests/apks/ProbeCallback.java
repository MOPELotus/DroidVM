package org.droidvm.lifecycle;

// Neither callback type has an implementation in this APK.
public abstract class ProbeCallback {
    public interface Listener {
        int answer();
        int missing();
    }

    public abstract int answer();
    public abstract int missing();

    @Override public int hashCode() { return 73; }
    @Override public boolean equals(Object other) { return other == this; }
    @Override public String toString() { return "callback"; }

    public static native int callAbstract(ProbeCallback target, boolean missing);
    public static native int callInterface(Listener target, boolean missing);
    public static native int overrides(ProbeCallback target);
}
