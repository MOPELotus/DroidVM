package org.droidvm.lifecycle;

import android.os.Handler;
import android.os.Message;

/** Distinguishes timed virtual sends from direct front-of-queue insertion. */
public final class ProbeHandler extends Handler implements Runnable {
    private static int sends;
    private static int calls;

    @Override public void run() {
        calls++;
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
}
