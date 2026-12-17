package android.app;

import android.content.ComponentName;
import android.content.Intent;

// Compile-only Android 16 IActivityManager.aidl:214–216. The VM supplies the
// runtime interface. D8 receives this header only on its class path.
public interface IActivityManager extends android.os.IInterface {
    ComponentName startService(IApplicationThread caller, Intent service,
            String resolvedType, boolean requireForeground, String callingPackage,
            String callingFeatureId, int userId) throws android.os.RemoteException;
}
