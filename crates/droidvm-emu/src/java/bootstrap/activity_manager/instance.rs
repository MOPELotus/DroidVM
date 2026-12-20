//! Android 16 ActivityManager.java:157,229,297–311,1263–1268,4357–4360.
use super::{new_default, Engine, Error, OWNER};
use crate::java::{
    bootstrap::{array_map, binder},
    constructors::{assign, class_value::construct},
    values::Value,
};

const CALLBACK: &str = "android/app/ActivityManager$2";
const STUB: &str = "android/app/IUidFrozenStateChangedCallback$Stub";
const DESCRIPTOR: &str = "android.app.IUidFrozenStateChangedCallback";

impl Engine {
    pub(in crate::java) fn new_activity_manager(&mut self, context: u64) -> Result<u64, Error> {
        let mut holder = None;
        let result = construct(self, &[OWNER], |e, id, _| {
            let put = |e: &mut Engine, name, ty, value| {
                assign(e, id, OWNER, name, ty, Value::Reference(value))
            };
            for field in ["mImportanceListeners", "mFrozenStateChangedCallbacks"] {
                let map = array_map::create(e, 0)?;
                put(e, field, "Landroid/util/ArrayMap;", map)?;
            }
            let callback = construct(
                e,
                &[binder::OWNER, STUB, CALLBACK],
                |e, cb, owner| match owner {
                    binder::OWNER => {
                        assign(
                            e,
                            cb,
                            CALLBACK,
                            "this$0",
                            "Landroid/app/ActivityManager;",
                            Value::Reference(id),
                        )?;
                        holder = Some((cb, binder::init_holder(e, cb, 0)?));
                        Ok(())
                    }
                    STUB => binder::attach_local(e, cb, DESCRIPTOR),
                    _ => Ok(()),
                },
            )?;
            put(
                e,
                "mFrozenStateChangedCallback",
                "Landroid/app/IUidFrozenStateChangedCallback;",
                callback,
            )?;
            let list = new_default(e, OWNER, "Ljava/util/ArrayList;")?;
            put(e, "mAppStartInfoCallbacks", "Ljava/util/ArrayList;", list)?;
            put(e, "mContext", "Landroid/content/Context;", context)
        });
        if result.is_err() {
            if let Some((callback, token)) = holder {
                self.release_local_binder_holder(callback, token)?;
                self.java_instances.discard_unpublished(callback);
            }
        }
        result
    }
}
