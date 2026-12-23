package org.droidvm.lifecycle;

import android.os.Handler;
import android.os.Message;
import android.os.Looper;

/** Distinguishes timed virtual sends from direct front-of-queue insertion. */
public final class ProbeHandler extends Handler implements Runnable {
    private static int sends;
    private static int calls;

    public ProbeHandler() {}

    private ProbeHandler(Handler.Callback callback) {
        super(callback);
    }

    private ProbeHandler(Looper looper, Handler.Callback callback) {
        super(looper, callback);
    }

    public static int explicitCallbacks() {
        Looper loop = Looper.myLooper();
        CallbackApp app = new CallbackApp();
        Handler direct = new Handler(loop, app);
        direct.dispatchMessage(Message.obtain(direct, 2));
        if (calls != 8) return 1;
        Handler child = new ProbeHandler(loop, app);
        child.dispatchMessage(Message.obtain(child, 3));
        if (calls != 883) return 2;
        Handler empty = new ProbeHandler(loop, null);
        empty.dispatchMessage(Message.obtain(empty, 4));
        if (calls != 8834) return 3;
        try {
            new Handler(null, app);
            return 4;
        } catch (NullPointerException expected) {
            return 0;
        }
    }

    static final class CallbackApp extends android.app.Application implements Handler.Callback {
        final Handler handler = new Handler(this);
        @Override public boolean handleMessage(Message message) {
            calls = calls * 10 + 8;
            return message.what == 2;
        }
    }

    public static int callbacks() {
        CallbackApp app = new CallbackApp();
        app.handler.dispatchMessage(Message.obtain(app.handler, 2));
        if (calls != 8) return 1;
        ProbeHandler handler = new ProbeHandler(app);
        handler.dispatchMessage(Message.obtain(handler, 2));
        if (calls != 88) return 2;
        handler.dispatchMessage(Message.obtain(handler, 3));
        if (calls != 8883) return 3;
        handler.dispatchMessage(Message.obtain(handler, handler));
        if (calls != 88831) return 4;
        new ProbeHandler(null).dispatchMessage(Message.obtain(handler, 4));
        return calls == 888314 ? 0 : 5;
    }

    @Override public void run() {
        calls = calls * 10 + 1;
    }

    @Override public boolean sendMessageAtTime(Message message, long when) {
        sends++;
        if (message.what == 99) return false;
        return super.sendMessageAtTime(message, when);
    }

    public static int factories() throws ReflectiveOperationException {
        ProbeHandler handler = new ProbeHandler();
        java.lang.reflect.Field target = Message.class.getDeclaredField("target");
        java.lang.reflect.Field callback = Message.class.getDeclaredField("callback");
        target.setAccessible(true);
        callback.setAccessible(true);
        Message empty = Message.obtain();
        empty.recycle();
        Message simple = Message.obtain(handler, -7);
        if (simple != empty || simple.what != -7 || simple.obj != null
                || target.get(simple) != handler) return 1;
        Message only = Message.obtain(handler);
        if (only.what != 0 || target.get(only) != handler) return 2;
        Message task = Message.obtain(handler, handler);
        if (callback.get(task) != handler || target.get(task) != handler) return 3;
        Message object = Message.obtain(handler, 9, task);
        if (object.what != 9 || object.obj != task) return 4;
        Message args = Message.obtain(handler, 5, -4, 3);
        if (args.what != 5 || args.arg1 != -4 || args.arg2 != 3 || args.obj != null) return 5;
        Message all = Message.obtain(handler, 7, 11, -20, handler);
        Message copy = Message.obtain(all);
        if (copy == all || copy.what != 7 || copy.arg1 != 11 || copy.arg2 != -20
                || copy.obj != handler || target.get(copy) != handler) return 6;
        all.recycle();
        if (copy.arg1 != 11 || copy.obj != handler) return 7;
        Message run = Message.obtain(task);
        if (callback.get(run) != handler || target.get(run) != handler) return 8;
        handler.dispatchMessage(run);
        if (calls != 1) return 9;
        try {
            Message.obtain((Message) null);
            return 10;
        } catch (NullPointerException expected) {
            return 0;
        }
    }

    public static Message schedule() {
        ProbeHandler handler = new ProbeHandler();
        if (handler.sendEmptyMessage(99)) return null;
        if (!handler.post(handler)) return null;
        if (!handler.postDelayed(handler, -1L)) return null;
        if (!handler.postDelayed(handler, "token", 8L)) return null;
        if (!handler.postAtTime(handler, 51L)) return null;
        Message message = Message.obtain();
        message.what = 7;
        if (!handler.sendMessageAtFrontOfQueue(message)) return null;
        if (sends != 5 || calls != 0) return null;
        return message;
    }

    public static int sendAgain() {
        Handler handler = new Handler();
        Message message = Message.obtain();
        if (!handler.sendMessage(message)) return 1;
        try {
            handler.sendMessage(message);
            return 2;
        } catch (IllegalStateException expected) {
            return 0;
        }
    }

    @Override public void handleMessage(Message message) {
        calls = calls * 10 + message.what;
    }

    public static boolean postForDispatch() {
        ProbeHandler handler = new ProbeHandler();
        Message delayed = Message.obtain();
        delayed.what = 4;
        return handler.sendEmptyMessageAtTime(2, 42L)
                && handler.postAtFrontOfQueue(handler)
                && handler.sendEmptyMessageDelayed(3, 1L)
                && handler.sendMessageDelayed(delayed, 2L)
                && handler.postAtTime(handler, "token", 44L)
                && sends == 4 && calls == 0;
    }

    public static int trace() {
        return calls;
    }

    public static int cancel() {
        ProbeHandler first = new ProbeHandler();
        ProbeHandler other = new ProbeHandler();
        if (first.hasMessages(0) || first.hasCallbacks(first)) return 1;
        if (!first.postAtFrontOfQueue(first)
                || !first.postDelayed(first, "later", 5L)
                || !first.post(other)
                || !other.post(first)) return 2;
        if (!first.hasCallbacks(first) || !first.hasMessages(0, "later")) return 3;
        first.removeCallbacks(first, "later");
        if (!first.hasCallbacks(first) || first.hasMessages(0, "later")) return 4;
        first.removeCallbacks(first);
        if (first.hasCallbacks(first) || !first.hasCallbacks(other)) return 5;
        first.removeMessages(0);
        if (first.hasCallbacks(other) || !other.hasCallbacks(first)) return 6;

        Message msg = Message.obtain();
        msg.what = 2;
        msg.obj = first;
        if (!first.sendMessage(msg) || !first.sendEmptyMessage(3)) return 7;
        first.removeMessages(2, other);
        if (!first.hasMessages(2, first) || first.hasMessages(2, other)) return 8;
        first.removeMessages(2, first);
        if (first.hasMessages(2) || Message.obtain() != msg) return 9;
        if (!first.postDelayed(first, "later", 7L)) return 10;
        first.removeCallbacksAndMessages("later");
        if (!first.hasMessages(3) || first.hasCallbacks(first)) return 11;
        other.removeCallbacksAndMessages(null);
        if (other.hasCallbacks(first) || !first.hasMessages(3)) return 12;
        return 0;
    }
}
