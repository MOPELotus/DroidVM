//! Android 16 ActivityThread.java:309–601,3183–3185, before attach.
use super::OWNER;
use crate::java::{
    bootstrap::{array_map, binder, handler, new_default},
    constructors::{assign, class_value::construct},
    values::Value,
};
use crate::{Engine, Error};
const CLIENT: &str = "android/app/ClientTransactionHandler";
const BINDER: &str = "android/os/Binder";
const APP: &str = "android/app/ActivityThread$ApplicationThread";
const STUB: &str = "android/app/IApplicationThread$Stub";
const HANDLER: &str = "android/os/Handler";
const H: &str = "android/app/ActivityThread$H";
const LIST: &str = "Ljava/util/ArrayList;";
const OBJ: &str = "Ljava/lang/Object;";
const AT: &str = "Landroid/app/ActivityThread;";

fn outer(e: &mut Engine, id: u64, class: &str, thread: u64) -> Result<(), Error> {
    assign(e, id, class, "this$0", AT, Value::Reference(thread))
}

fn application_thread(
    e: &mut Engine,
    thread: u64,
    holder: &mut Option<(u64, u64)>,
) -> Result<u64, Error> {
    construct(e, &[BINDER, STUB, APP], |e, id, class| {
        match class {
            BINDER => {
                let token = binder::init_holder(e, id, 0)?;
                *holder = Some((id, token));
                Ok(())
            }
            STUB => {
                // IApplicationThread.aidl has no permission annotations. The generated
                // Stub calls attachInterface(this, DESCRIPTOR) after Binder().
                let name = e.intern_utf16_string(
                    &"android.app.IApplicationThread"
                        .encode_utf16()
                        .collect::<Vec<_>>(),
                )?;
                assign(
                    e,
                    id,
                    BINDER,
                    "mOwner",
                    "Landroid/os/IInterface;",
                    Value::Reference(id),
                )?;
                assign(
                    e,
                    id,
                    BINDER,
                    "mDescriptor",
                    "Ljava/lang/String;",
                    Value::Reference(name),
                )
            }
            _ => outer(e, id, class, thread),
        }
    })
}
fn controller(e: &mut Engine) -> Result<u64, Error> {
    construct(
        e,
        &["android/app/ConfigurationChangedListenerController"],
        |e, id, class| {
            let lock = new_default(e, class, OBJ)?;
            assign(e, id, class, "mLock", OBJ, Value::Reference(lock))?;
            let list = new_default(e, class, LIST)?;
            assign(
                e,
                id,
                class,
                "mListenerContainers",
                "Ljava/util/List;",
                Value::Reference(list),
            )
        },
    )
}

const FIELDS: &[(&str, &str)] = &[
    ("mDdmSyncStageUpdater", "Landroid/os/DdmSyncStageUpdater;"),
    ("mNetworkPolicyLock", "Ljava/lang/Object;"),
    (
        "mAppThread",
        "Landroid/app/ActivityThread$ApplicationThread;",
    ),
    ("mLooper", "Landroid/os/Looper;"),
    ("mH", "Landroid/app/ActivityThread$H;"),
    ("mExecutor", "Ljava/util/concurrent/Executor;"),
    ("mActivities", "Landroid/util/ArrayMap;"),
    ("mPendingOverrideConfigs", "Landroid/util/ArrayMap;"),
    ("mPendingAppInfoUpdates", "Landroid/util/ArrayMap;"),
    ("mActivitiesToBeDestroyed", "Ljava/util/Map;"),
    ("mNewActivities", "Ljava/util/ArrayList;"),
    (
        "mNumLaunchingActivities",
        "Ljava/util/concurrent/atomic/AtomicInteger;",
    ),
    ("mLastAssistStructures", "Ljava/util/ArrayList;"),
    (
        "mConfigurationChangedListenerController",
        "Landroid/app/ConfigurationChangedListenerController;",
    ),
    ("mServicesData", "Landroid/util/ArrayMap;"),
    ("mServices", "Landroid/util/ArrayMap;"),
    ("mAllApplications", "Ljava/util/ArrayList;"),
    ("mBackupAgentsByUser", "Landroid/util/SparseArray;"),
    ("mPackages", "Landroid/util/ArrayMap;"),
    ("mResourcePackages", "Landroid/util/ArrayMap;"),
    ("mRelaunchingActivities", "Ljava/util/ArrayList;"),
    (
        "mTransactionExecutor",
        "Landroid/app/servertransaction/TransactionExecutor;",
    ),
    ("mProviderMap", "Landroid/util/ArrayMap;"),
    ("mProviderRefCountMap", "Landroid/util/ArrayMap;"),
    ("mLocalProviders", "Landroid/util/ArrayMap;"),
    ("mLocalProvidersByName", "Landroid/util/ArrayMap;"),
    ("mGetProviderKeys", "Landroid/util/ArrayMap;"),
    ("mOnPauseListeners", "Landroid/util/ArrayMap;"),
    ("mGcIdler", "Landroid/app/ActivityThread$GcIdler;"),
    ("mPurgeIdler", "Landroid/app/ActivityThread$PurgeIdler;"),
    ("mCoreSettingsLock", "Ljava/lang/Object;"),
    ("mResourcesManager", "Landroid/app/ResourcesManager;"),
];
fn collaborators(
    e: &mut Engine,
    thread: u64,
    looper: u64,
    holder: &mut Option<(u64, u64)>,
) -> Result<(), Error> {
    let mut handler_id = 0;
    for &(key, ty) in FIELDS {
        let value = match key {
            "mDdmSyncStageUpdater" => {
                construct(e, &["android/os/DdmSyncStageUpdater"], |_, _, _| Ok(()))?
            }
            "mAppThread" => application_thread(e, thread, holder)?,
            "mLooper" => looper,
            "mH" => {
                handler_id = construct(e, &[HANDLER, H], |e, id, class| {
                    if class == HANDLER {
                        handler::init_handler(e, id, looper, false)
                    } else {
                        outer(e, id, H, thread)
                    }
                })?;
                handler_id
            }
            "mExecutor" => construct(e, &["android/os/HandlerExecutor"], |e, id, class| {
                if handler_id == 0 {
                    return Err(Error::InvalidJavaObject(
                        "null HandlerExecutor handler".into(),
                    ));
                }
                assign(
                    e,
                    id,
                    class,
                    "mHandler",
                    "Landroid/os/Handler;",
                    Value::Reference(handler_id),
                )
            })?,
            "mActivitiesToBeDestroyed" => e.new_synchronized_array_map()?,
            "mConfigurationChangedListenerController" => controller(e)?,
            "mTransactionExecutor" => e.new_transaction_executor(thread)?,
            "mGcIdler" | "mPurgeIdler" => construct(e, &[&ty[1..ty.len() - 1]], |e, id, class| {
                outer(e, id, class, thread)
            })?,
            "mResourcesManager" => e.resources_manager()?,
            _ if ty == "Landroid/util/ArrayMap;" => array_map::create(e, 0)?,
            _ => new_default(e, OWNER, ty)?,
        };
        assign(e, thread, OWNER, key, ty, Value::Reference(value))?;
        if key == "mNetworkPolicyLock" {
            for name in ["mBinderCallbackLast", "mNetworkBlockSeq"] {
                assign(e, thread, OWNER, name, "J", Value::Long(-1))?;
            }
        }
        if key == "mNumLaunchingActivities" {
            assign(e, thread, OWNER, "mLastProcessState", "I", Value::Int(-1))?;
        }
    }
    Ok(())
}

impl Engine {
    /// Construct an unattached `ActivityThread` on the caller's prepared loop.
    /// Publication and communication with the activity manager are separate.
    pub fn new_detached_activity_thread(&mut self) -> Result<u64, Error> {
        let looper = self.my_looper()?;
        if looper == 0 {
            return Err(Error::InvalidJavaObject(
                "ActivityThread requires a prepared Looper".into(),
            ));
        }
        let mut holder = None;
        let result = construct(self, &[CLIENT, OWNER], |e, thread, class| {
            if class == OWNER {
                collaborators(e, thread, looper, &mut holder)?;
            }
            Ok(())
        });
        if result.is_err() {
            if let Some((id, token)) = holder {
                self.release_local_binder_holder(id, token)?;
            }
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jni, QueueBuild};
    fn reference(e: &Engine, id: u64, key: &str) -> u64 {
        let Some(Value::Reference(value)) = e.java_instances.values[&id]
            .fields
            .iter()
            .find_map(|((_, name, _), v)| (name == key).then_some(v))
        else {
            panic!("{key}")
        };
        assert_ne!(*value, 0, "{key}");
        *value
    }
    #[test]
    fn failed_construction_releases_the_application_binder() {
        let mut e = Engine::new().unwrap();
        jni::start_main(&mut e).unwrap();
        e.configure_queue_mode(
            QueueBuild::Combined {
                force_legacy: Some(true),
                force_concurrent: None,
                robolectric_present: None,
            },
            None,
        )
        .unwrap();
        e.configure_debug_store_enabled(false).unwrap();
        e.configure_hardware_timeout(None).unwrap();
        let looper = e.prepare_main_looper().unwrap();
        let class = "android/os/HandlerExecutor";
        let saved = e.java_methods.classes.remove(class).unwrap();
        assert!(e.new_detached_activity_thread().is_err());
        assert_eq!(e.registered_native_bytes(), 0);
        assert_eq!(e.main_looper().unwrap(), looper);
        e.java_methods.classes.insert(class.into(), saved);
        let thread = e.new_detached_activity_thread().unwrap();
        assert_eq!(reference(&e, thread, "mLooper"), looper);
        assert_eq!(e.registered_native_bytes(), 500);
    }
    #[test]
    fn detached_graph_uses_callers_loop_and_never_registers_with_ams() {
        let mut e = Engine::new().unwrap();
        jni::start_main(&mut e).unwrap();
        e.configure_queue_mode(
            QueueBuild::Combined {
                force_legacy: Some(true),
                force_concurrent: None,
                robolectric_present: None,
            },
            None,
        )
        .unwrap();
        e.configure_debug_store_enabled(false).unwrap();
        e.configure_hardware_timeout(None).unwrap();
        assert!(e.new_detached_activity_thread().is_err());
        assert_eq!(e.registered_native_bytes(), 0);
        let looper = e.prepare_main_looper().unwrap();
        let thread = e.new_detached_activity_thread().unwrap();
        for &(field, _) in FIELDS {
            reference(&e, thread, field);
        }
        assert_eq!(reference(&e, thread, "mLooper"), looper);
        let handler = reference(&e, thread, "mH");
        let app = reference(&e, thread, "mAppThread");
        assert_eq!(reference(&e, app, "mOwner"), app);
        let name = reference(&e, app, "mDescriptor");
        assert!(crate::strings::contents(&e, name)
            .unwrap()
            .iter()
            .copied()
            .eq("android.app.IApplicationThread".encode_utf16()));
        for key in ["mH", "mAppThread", "mGcIdler", "mPurgeIdler"] {
            assert_eq!(reference(&e, reference(&e, thread, key), "this$0"), thread);
        }
        assert_eq!(reference(&e, handler, "mLooper"), looper);
        assert_eq!(
            reference(&e, handler, "mQueue"),
            reference(&e, looper, "mQueue")
        );
        assert_eq!(
            reference(&e, reference(&e, thread, "mExecutor"), "mHandler"),
            handler
        );
        assert_eq!(
            reference(
                &e,
                reference(&e, thread, "mTransactionExecutor"),
                "mTransactionHandler"
            ),
            thread
        );
        assert_eq!(
            reference(&e, thread, "mResourcesManager"),
            e.resources_manager().unwrap()
        );
        assert_eq!(e.registered_native_bytes(), 500);
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&("sCurrentActivityThread".into(), AT.into())],
            Value::Reference(0)
        );
        assert_eq!(
            e.java_methods.classes[OWNER].fields
                [&("sMainThreadHandler".into(), "Landroid/os/Handler;".into())],
            Value::Reference(0)
        );
    }
}
