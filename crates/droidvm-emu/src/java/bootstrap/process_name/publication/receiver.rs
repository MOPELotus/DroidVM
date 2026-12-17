//! Android 16 ContextImpl.java:1903–1924 and LoadedApk.java:1608–1635.
//! ActivityThread.java:2985–2987,3202–3210 supply the handler, thread and instrumentation.
//! Only the local, registered case on a published primary application.
use super::{
    array_map, monitor, read, thread, Construction, Engine, Error, APP, BASE, CONTEXT, DATA,
    DATA_T, MAP, PACKAGE, PKG, THREAD, THREAD_T,
};
use crate::java::{
    assignability,
    bootstrap::binder,
    constructors::{assign, class_value::construct, throwable},
    values::Value,
};

const RD: &str = "android/app/LoadedApk$ReceiverDispatcher";
const INNER: &str = "android/app/LoadedApk$ReceiverDispatcher$InnerReceiver";
const STUB: &str = "android/content/IIntentReceiver$Stub";
const STUB_T: &str = "Landroid/content/IIntentReceiver$Stub;";
const BINDER: &str = "android/os/Binder";
const CLIENT: &str = "Landroid/app/IApplicationThread;";
const HANDLER: &str = "Landroid/os/Handler;";
const INSTRUMENTATION: &str = "Landroid/app/Instrumentation;";
const RECEIVER: &str = "Landroid/content/BroadcastReceiver;";
const REF: &str = "java/lang/ref/Reference";
const WEAK: &str = "java/lang/ref/WeakReference";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid primary receiver registration".into())
}

// LoadedApk.java:1699–1711. A registered dispatcher is referenced weakly.
// IIntentReceiver.aidl:29–33 and generate_java_binder.cpp:277–317.
fn inner(
    e: &mut Engine,
    app_thread: u64,
    rd: u64,
    holder: &mut Option<(u64, u64)>,
) -> Result<u64, Error> {
    construct(e, &[BINDER, STUB, INNER], |e, id, class| match class {
        BINDER => {
            *holder = Some((id, binder::init_holder(e, id, 0)?));
            Ok(())
        }
        STUB => binder::attach_local(e, id, "android.content.IIntentReceiver"),
        _ => {
            assign(
                e,
                id,
                INNER,
                "mApplicationThread",
                CLIENT,
                Value::Reference(app_thread),
            )?;
            let weak = construct(e, &[REF, WEAK], |e, weak, c| {
                if c == REF {
                    assign(
                        e,
                        weak,
                        c,
                        "referent",
                        "Ljava/lang/Object;",
                        Value::Reference(rd),
                    )?;
                }
                Ok(())
            })?;
            assign(
                e,
                id,
                INNER,
                "mDispatcher",
                "Ljava/lang/ref/WeakReference;",
                Value::Reference(weak),
            )?;
            assign(
                e,
                id,
                INNER,
                "mStrongRef",
                "Landroid/app/LoadedApk$ReceiverDispatcher;",
                Value::Reference(0),
            )
        }
    })
}

struct Registration {
    context: u64,
    receiver: u64,
    handler: u64,
    instrumentation: u64,
    at: u64,
}

impl Registration {
    // LoadedApk.java:1865–1880. Caller has resolved the default Handler.
    fn create(&self, e: &mut Engine, holder: &mut Option<(u64, u64)>) -> Result<u64, Error> {
        let client = read(
            e,
            self.at,
            THREAD,
            "mAppThread",
            "Landroid/app/ActivityThread$ApplicationThread;",
        )?;
        if client == 0 {
            return Err(invalid());
        }
        construct(e, &[RD], |e, id, _| {
            assign(e, id, RD, "mAppThread", CLIENT, Value::Reference(client))?;
            let binder = inner(e, client, id, holder)?;
            for (key, ty, value) in [
                ("mIIntentReceiver", STUB_T, binder),
                ("mReceiver", RECEIVER, self.receiver),
                ("mContext", BASE, self.context),
                ("mActivityThread", HANDLER, self.handler),
                ("mInstrumentation", INSTRUMENTATION, self.instrumentation),
            ] {
                assign(e, id, RD, key, ty, Value::Reference(value))?;
            }
            assign(e, id, RD, "mRegistered", "Z", Value::Boolean(true))?;
            let location = throwable::construct_native(
                e,
                "android/app/IntentReceiverLeaked",
                throwable::Message::Reference(0),
            )?;
            assign(
                e,
                id,
                RD,
                "mLocation",
                "Landroid/app/IntentReceiverLeaked;",
                Value::Reference(location),
            )
        })
    }

    fn register(
        &self,
        e: &mut Engine,
        maps: u64,
        holder: &mut Option<(u64, u64)>,
    ) -> Result<u64, Error> {
        array_map::check_identity_key(e, self.context)?;
        array_map::check_identity_key(e, self.receiver)?;
        let mut fresh = None;
        let map = array_map::identity_entry(e, maps, self.context, "android/util/ArrayMap", |e| {
            // Android constructs the dispatcher before publishing the nested map.
            fresh = Some(self.create(e, holder)?);
            array_map::create(e, 0)
        })?;
        let rd = array_map::identity_entry(e, map, self.receiver, RD, |e| match fresh {
            Some(id) => Ok(id),
            None => self.create(e, holder),
        })?;
        // From this point the map owns the dispatcher and its local Binder.
        *holder = None;
        if read(e, rd, RD, "mReceiver", RECEIVER)? != self.receiver
            || read(e, rd, RD, "mContext", BASE)? != self.context
        {
            return Err(invalid());
        }
        if read(e, rd, RD, "mActivityThread", HANDLER)? != self.handler {
            // LoadedApk.java:1889–1894 builds its message via virtual toString.
            return Err(Error::JavaLinkingUnavailable(
                "ReceiverDispatcher.validate differing handler".into(),
            ));
        }
        let binder = read(e, rd, RD, "mIIntentReceiver", STUB_T)?;
        if !e
            .java_instances
            .values
            .get(&binder)
            .is_some_and(|o| o.class == INNER && o.construction == Construction::Complete)
        {
            return Err(invalid());
        }
        assign(e, rd, RD, "mForgotten", "Z", Value::Boolean(false))?;
        Ok(binder)
    }
}

impl Engine {
    /// Register a non-null receiver locally and return its `IIntentReceiver`.
    /// This performs no AMS transaction or sticky broadcast query.
    pub fn primary_receiver_dispatcher(
        &mut self,
        context_impl: u64,
        receiver: u64,
        handler: u64,
    ) -> Result<u64, Error> {
        if crate::jni::pending(self).is_some() {
            return Err(Error::JniContext(
                "receiver registration with a pending exception".into(),
            ));
        }
        let at = thread(self)?;
        if at == 0 || read(self, context_impl, CONTEXT, "mMainThread", THREAD_T)? != at {
            return Err(invalid());
        }
        let pkg = read(self, context_impl, CONTEXT, "mPackageInfo", PKG)?;
        let data = read(self, at, THREAD, "mBoundApplication", DATA_T)?;
        let context = read(self, context_impl, CONTEXT, "mOuterContext", BASE)?;
        if pkg == 0
            || data == 0
            || context == 0
            || read(self, data, DATA, "info", PKG)? != pkg
            || read(self, pkg, PACKAGE, "mActivityThread", THREAD_T)? != at
            || read(self, pkg, PACKAGE, "mApplication", APP)? != context
            || read(self, at, THREAD, "mInitialApplication", APP)? != context
        {
            return Err(invalid());
        }
        let handler = if handler == 0 {
            read(self, at, THREAD, "mH", "Landroid/app/ActivityThread$H;")?
        } else {
            handler
        };
        let instrumentation = read(self, at, THREAD, "mInstrumentation", INSTRUMENTATION)?;
        for (id, ty) in [
            (receiver, RECEIVER),
            (handler, HANDLER),
            (instrumentation, INSTRUMENTATION),
        ] {
            if !self
                .java_instances
                .values
                .get(&id)
                .is_some_and(|o| o.construction == Construction::Complete)
                || !assignability::reference(self, id, ty)?
            {
                return Err(invalid());
            }
        }
        let registration = Registration {
            context,
            receiver,
            handler,
            instrumentation,
            at,
        };
        let maps = read(self, pkg, PACKAGE, "mReceivers", MAP)?;
        monitor::synchronized(self, maps, |e| {
            let mut holder = None;
            let result = registration.register(e, maps, &mut holder);
            if let Some((id, token)) = holder {
                e.release_local_binder_holder(id, token)?;
            }
            result
        })
    }
}
