package org.droidvm.lifecycle;

import android.os.Handler;
import android.os.Message;

/** Distinguishes timed virtual sends from direct front-of-queue insertion. */
public final class ProbeHandler extends Handler implements Runnable {
    private static int sends;
    private static int calls;

    @Override public void run() {
        calls = calls * 10 + 1;
    }

    @Override public boolean sendMessageAtTime(Message message, long when) {
        sends++;
        if (message.what == 99) return false;
        return super.sendMessageAtTime(message, when);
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
