package org.droidvm.lifecycle;

/** A Java worker observed across explicit host scheduling boundaries. */
public final class ProbeThread implements Runnable {
    private static Thread parent;
    private static Thread worker;
    private static Thread observed;
    private static int calls;
    private static boolean aliveDuringRun;

    @Override public void run() {
        calls++;
        observed = Thread.currentThread();
        aliveDuringRun = worker.isAlive();
    }

    private static boolean rejectsRestart() {
        try {
            worker.start();
            return false;
        } catch (IllegalThreadStateException expected) {
            return true;
        }
    }

    public static int startWorker() {
        parent = Thread.currentThread();
        worker = new Thread(new ProbeThread());
        if (parent == worker || worker.isAlive()) return 1;
        worker.start();
        if (Thread.currentThread() != parent || calls != 0) return 2;
        if (!worker.isAlive()) return 3;
        if (!rejectsRestart()) return 4;
        return 0;
    }

    public static int checkExit() {
        if (Thread.currentThread() != parent) return 1;
        if (observed != worker || calls != 1) return 2;
        if (!aliveDuringRun || worker.isAlive()) return 3;
        if (!rejectsRestart()) return 4;
        return 0;
    }
}
