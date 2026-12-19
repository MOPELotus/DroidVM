package org.droidvm.lifecycle;

import android.app.Service;
import android.content.Intent;
import android.os.IBinder;

/** Construction is observable independently of service attachment. */
public class ProbeService extends Service {
    private static int instances;

    public ProbeService() {
        instances++;
    }

    public static int constructed() {
        return instances;
    }

    public static ProbeService create() {
        return new ProbeService();
    }

    @Override public IBinder onBind(Intent intent) {
        throw new UnsupportedOperationException();
    }

    public static final class Disabled extends ProbeService {}
}
