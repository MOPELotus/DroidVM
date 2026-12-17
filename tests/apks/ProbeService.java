package org.droidvm.lifecycle;

import android.app.Service;
import android.content.Intent;
import android.os.IBinder;

/** These components are queried through PackageManager and never started. */
public class ProbeService extends Service {
    @Override public IBinder onBind(Intent intent) {
        throw new UnsupportedOperationException();
    }

    public static final class Disabled extends ProbeService {}
}
