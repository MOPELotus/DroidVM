package android.app;

import android.content.ComponentName;
import android.content.IIntentReceiver;
import android.content.Intent;
import android.content.IntentFilter;

// Compile-only Android 16 IActivityManager.aidl:179–181,214–216. The VM supplies the
// runtime interface. D8 receives this header only on its class path.
public interface IActivityManager extends android.os.IInterface {
    Intent registerReceiverWithFeature(IApplicationThread caller, String callerPackage,
            String callingFeatureId, String receiverId, IIntentReceiver receiver,
            IntentFilter filter, String requiredPermission, int userId, int flags)
            throws android.os.RemoteException;

    ComponentName startService(IApplicationThread caller, Intent service,
            String resolvedType, boolean requireForeground, String callingPackage,
            String callingFeatureId, int userId) throws android.os.RemoteException;
}
