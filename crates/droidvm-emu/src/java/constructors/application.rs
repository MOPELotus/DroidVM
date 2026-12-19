//! Android 16 Application.java:58–68,233–235, ContextWrapper.java:78–97
//! and ComponentCallbacksController.java:40–57. Attachment is a later step.
use super::{assign, invalid, Value};
use crate::java::{assignability, bootstrap::new_default};
use crate::{Engine, Error};

use crate::java::bootstrap::{configuration, display_adjustments};
const WINDOW: &str = "android/app/WindowConfiguration";
const RECT: &str = "android/graphics/Rect";
const RECT_TYPE: &str = "Landroid/graphics/Rect;";
const MEMORY: &str = "android/app/ActivityManager$MemoryInfo";
const PROCESS: &str = "android/app/ActivityManager$RunningAppProcessInfo";
const SERVICE: &str = "android/content/pm/ServiceInfo";
const PROVIDER: &str = "android/content/pm/ProviderInfo";
const COMPONENT: &str = "android/content/pm/ComponentInfo";
const INFO: &str = "android/content/pm/ApplicationInfo";
pub(super) const ITEM: &str = "android/content/pm/PackageItemInfo";
pub(super) const CONTEXT: &str = "android/content/Context";
pub(super) const APP: &str = "android/app/Application";
pub(super) const APP_SERVICE: &str = "android/app/Service";
pub(super) const WRAPPER: &str = "android/content/ContextWrapper";
pub(super) const WRAPPER_CTOR: &str = "(Landroid/content/Context;)V";
pub(super) const CONTROLLER: &str = "android/content/ComponentCallbacksController";
const OBJ: &str = "Ljava/lang/Object;";
const BASE: &str = "Landroid/content/Context;";
const LIST: &str = "Ljava/util/ArrayList;";
const CALLBACKS: &str = "Landroid/content/ComponentCallbacksController;";

pub(super) fn handles(owner: &str) -> bool {
    matches!(
        owner,
        APP | APP_SERVICE
            | WRAPPER
            | CONTEXT
            | CONTROLLER
            | ITEM
            | PROVIDER
            | SERVICE
            | MEMORY
            | PROCESS
            | COMPONENT
            | INFO
            | WINDOW
            | RECT
            | configuration::OWNER
            | display_adjustments::OWNER
    )
}

pub(super) fn initialize(
    e: &mut Engine,
    id: u64,
    owner: &str,
    arg: Option<Value>,
) -> Result<(), Error> {
    let create = |e: &mut Engine, name: &str, ty: &str| {
        let value = new_default(e, owner, ty)?;
        assign(e, id, owner, name, ty, Value::Reference(value))
    };
    match (owner, arg) {
        // PackageItemInfo.java:188–190, UserHandle.java:82.
        (ITEM, None) => assign(e, id, owner, "showUserIcon", "I", Value::Int(-10_000)),
        (INFO, None) => initialize_info(e, id),
        (display_adjustments::OWNER, None) => display_adjustments::construct_default(e, id),
        (configuration::OWNER, None) => configuration::unset(e, id),
        // ActivityManager.java:4115–4121. The process state at lines 787–788
        // comes from android/app/ProcessStateEnum.aidl:48.
        (PROCESS, None) => {
            for (name, value) in [
                ("importance", 100),
                ("importanceReasonCode", 0),
                ("processState", 6),
            ] {
                assign(e, id, owner, name, "I", Value::Int(value))?;
            }
            assign(e, id, owner, "isFocused", "Z", Value::Boolean(false))?;
            assign(e, id, owner, "lastActivityTime", "J", Value::Long(0))
        }
        // ComponentInfo.java:91–109, ProviderInfo.java:35–123.
        (COMPONENT, None) => assign(e, id, owner, "enabled", "Z", Value::Boolean(true)),
        // ServiceInfo.java:640–643 explicitly initializes the foreground type to zero.
        // ActivityManager.java:3438–3439 leaves the Java defaults intact.
        (CONTEXT | RECT | PROVIDER | SERVICE | MEMORY, None) => Ok(()),
        // WindowConfiguration.java:67–100,213–215,442–456. Both new
        // rectangles are empty and all undefined modes are zero.
        (WINDOW, None) => {
            create(e, "mBounds", RECT_TYPE)?;
            create(e, "mMaxBounds", RECT_TYPE)?;
            for field in ["mDisplayRotation", "mRotation"] {
                assign(e, id, WINDOW, field, "I", Value::Int(-1))?;
            }
            Ok(())
        }
        (WRAPPER, Some(Value::Reference(base))) => {
            if !assignability::reference(e, base, BASE)? {
                return Err(invalid("ContextWrapper requires a Context"));
            }
            create(e, "mLock", OBJ)?;
            assign(e, id, owner, "mBase", BASE, Value::Reference(base))
        }
        (CONTROLLER, None) => create(e, "mLock", OBJ),
        // Service.java:354–356,1035–1055. Other fields keep Java defaults.
        (APP_SERVICE, None) => create(e, "mForegroundServiceTraceTitleLock", OBJ),
        (APP, None) => {
            create(e, "mActivityLifecycleCallbacks", LIST)?;
            assign(e, id, owner, "mAssistCallbacks", LIST, Value::Reference(0))?;
            create(e, "mCallbacksController", CALLBACKS)
        }
        _ => Err(invalid("invalid Android application constructor arguments")),
    }
}

// ApplicationInfo.java:1265–1745,2044–2046. Zero and null defaults were
// assigned by allocation. The timestamp is taken after parent construction.
fn initialize_info(e: &mut Engine, id: u64) -> Result<(), Error> {
    for field in ["enabled", "allowCrossUidActivitySwitchFromBelow"] {
        assign(e, id, INFO, field, "Z", Value::Boolean(true))?;
    }
    for field in [
        "installLocation",
        "category",
        "gwpAsanMode",
        "memtagMode",
        "nativeHeapZeroInitialized",
        "mHiddenApiPolicy",
    ] {
        assign(e, id, INFO, field, "I", Value::Int(-1))?;
    }
    stamp(e, id)
}

pub(super) fn stamp(e: &mut Engine, id: u64) -> Result<(), Error> {
    use crate::java::{classes, system_clock};
    classes::initialize_engine(e, system_clock::OWNER, e.current_tid)?;
    let method = system_clock::definitions(system_clock::OWNER)
        .find(|m| m.name == "uptimeMillis")
        .ok_or_else(|| invalid("missing uptimeMillis declaration"))?;
    let timestamp = system_clock::invoke(e, system_clock::OWNER, &method)?;
    assign(
        e,
        id,
        INFO,
        "createTimestamp",
        "J",
        Value::Long(timestamp as i64),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{constructors, instances};
    use droidvm_apk::dex::MemberReference;
    fn get(e: &Engine, id: u64, c: &str, n: &str, t: &str) -> u64 {
        let Value::Reference(value) =
            e.java_instances.values[&id].fields[&(c.into(), n.into(), t.into())]
        else {
            panic!()
        };
        value
    }
    #[test]
    fn window_defaults_have_distinct_empty_bounds_and_undefined_rotations() {
        let mut e = Engine::new().unwrap();
        let id = new_default(&mut e, WINDOW, "Landroid/app/WindowConfiguration;").unwrap();
        let fields = &e.java_instances.values[&id].fields;
        let get = |name: &str, ty: &str| fields[&(WINDOW.into(), name.into(), ty.into())].clone();
        assert_eq!(get("mAppBounds", RECT_TYPE), Value::Reference(0));
        assert_ne!(get("mBounds", RECT_TYPE), get("mMaxBounds", RECT_TYPE));
        for name in ["mBounds", "mMaxBounds"] {
            let Value::Reference(r) = get(name, RECT_TYPE) else {
                panic!()
            };
            let rect = &e.java_instances.values[&r];
            assert_eq!(rect.construction, instances::Construction::Complete);
            for coord in ["top", "left", "bottom", "right"] {
                assert_eq!(
                    rect.fields[&(RECT.into(), coord.into(), "I".into())],
                    Value::Int(0)
                );
            }
        }
        for field in ["mRotation", "mDisplayRotation"] {
            assert_eq!(get(field, "I"), Value::Int(-1));
        }
        for owner in [RECT, WINDOW] {
            let Value::Reference(c) = e.java_methods.classes[owner].fields
                [&("CREATOR".into(), "Landroid/os/Parcelable$Creator;".into())]
            else {
                panic!()
            };
            assert_eq!(e.java_instances.values[&c].class, format!("{owner}$1"));
        }
    }
    #[test]
    fn application_info_inherits_the_user_badge_and_uses_uptime_for_creation() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_clock(
            std::time::Duration::ZERO,
            std::time::Duration::from_millis(54_321),
        )
        .unwrap();
        let id = new_default(&mut e, INFO, "Landroid/content/pm/ApplicationInfo;").unwrap();
        let obj = &e.java_instances.values[&id];
        assert_eq!(obj.construction, instances::Construction::Complete);
        for owner in [INFO, ITEM, "java/lang/Object"] {
            assert!(obj.constructed_owners.contains(owner));
        }
        let field = |owner: &str, name: &str, ty: &str| {
            obj.fields[&(owner.into(), name.into(), ty.into())].clone()
        };
        assert_eq!(field(ITEM, "showUserIcon", "I"), Value::Int(-10_000));
        for name in ["enabled", "allowCrossUidActivitySwitchFromBelow"] {
            assert_eq!(field(INFO, name, "Z"), Value::Boolean(true));
        }
        for name in [
            "installLocation",
            "category",
            "gwpAsanMode",
            "memtagMode",
            "nativeHeapZeroInitialized",
            "mHiddenApiPolicy",
        ] {
            assert_eq!(field(INFO, name, "I"), Value::Int(-1));
        }
        assert_eq!(field(INFO, "mPageSizeAppCompatFlags", "I"), Value::Int(0));
        assert_eq!(
            field(
                INFO,
                "requestRawExternalStorageAccess",
                "Ljava/lang/Boolean;"
            ),
            Value::Reference(0)
        );
        let Value::Long(created) = field(INFO, "createTimestamp", "J") else {
            panic!()
        };
        assert_eq!(created, 54_321);
    }

    #[test]
    fn unattached_application_constructs_only_its_eager_callback_state() {
        let mut e = Engine::new().unwrap();
        let mut seen = std::collections::HashSet::new();
        for _ in 0..2 {
            let id = new_default(&mut e, APP, "Landroid/app/Application;").unwrap();
            let app = &e.java_instances.values[&id];
            for owner in [APP, WRAPPER, CONTEXT, "java/lang/Object"] {
                assert!(app.constructed_owners.contains(owner));
            }
            let list = get(&e, id, APP, "mActivityLifecycleCallbacks", LIST);
            let controller = get(&e, id, APP, "mCallbacksController", CALLBACKS);
            for child in [
                list,
                controller,
                get(&e, id, WRAPPER, "mLock", OBJ),
                get(&e, controller, CONTROLLER, "mLock", OBJ),
            ] {
                assert!(seen.insert(child));
                assert_eq!(
                    e.java_instances.values[&child].construction,
                    instances::Construction::Complete
                );
            }
            assert_eq!(get(&e, id, APP, "mAssistCallbacks", LIST), 0);
            assert_eq!(get(&e, id, APP, "mLoadedApk", "Landroid/app/LoadedApk;"), 0);
            assert_eq!(get(&e, id, WRAPPER, "mBase", BASE), 0);
            assert_eq!(
                get(
                    &e,
                    controller,
                    CONTROLLER,
                    "mComponentCallbacks",
                    "Ljava/util/List;"
                ),
                0
            );
        }
    }
    #[test]
    fn wrapper_accepts_only_a_context_or_null() {
        let mut e = Engine::new().unwrap();
        let app = new_default(&mut e, APP, "Landroid/app/Application;").unwrap();
        let bad = e.new_string("not a context").unwrap();
        let ctor = MemberReference {
            owner: format!("L{WRAPPER};"),
            name: "<init>".into(),
            descriptor: WRAPPER_CTOR.into(),
        };
        for base in [app, 0, bad] {
            let id = instances::allocate(&mut e, WRAPPER, &ctor.owner).unwrap();
            let result =
                constructors::invoke_argument(&mut e, &ctor, id, Some(Value::Reference(base)));
            if base == bad {
                assert!(result.is_err());
                assert_eq!(get(&e, id, WRAPPER, "mLock", OBJ), 0);
            } else {
                assert!(result.unwrap());
                assert_eq!(get(&e, id, WRAPPER, "mBase", BASE), base);
            }
        }
    }
}

#[cfg(test)]
mod process_info;
