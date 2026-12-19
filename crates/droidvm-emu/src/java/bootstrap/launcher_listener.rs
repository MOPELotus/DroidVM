//! Android 16 `LauncherApps.java`:2038–2176. Construction only, before any
//! `registerCallback` call. The listener belongs to one `LauncherApps` instance.
use super::binder;
use crate::java::{
    constructors::{assign, class_value::construct},
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};

const OUTER: &str = "android/content/pm/LauncherApps";
const STUB: &str = "android/content/pm/IOnAppsChangedListener$Stub";
const LISTENER: &str = "android/content/pm/LauncherApps$1";
const DESCRIPTOR: &str = "android.content.pm.IOnAppsChangedListener";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid LauncherApps listener construction".into())
}

// IOnAppsChangedListener.aidl:27–39, generate_java_binder.cpp:277–317 and
// hiddenapi-greylist:108. This unannotated stub calls Binder() and attaches
// itself under Stub.DESCRIPTOR. Binder.java:716–756 owns the native holder.
pub(in crate::java) fn new(e: &mut Engine, launcher: u64) -> Result<u64, Error> {
    if !e
        .java_instances
        .values
        .get(&launcher)
        .is_some_and(|v| v.class == OUTER && v.construction == Construction::Running(e.current_tid))
    {
        return Err(invalid());
    }
    let mut holder = None;
    let result = construct(
        e,
        &[binder::OWNER, STUB, LISTENER],
        |e, id, owner| match owner {
            binder::OWNER => {
                assign(
                    e,
                    id,
                    LISTENER,
                    "this$0",
                    "Landroid/content/pm/LauncherApps;",
                    Value::Reference(launcher),
                )?;
                holder = Some((id, binder::init_holder(e, id, 0)?));
                Ok(())
            }
            STUB => binder::attach_local(e, id, DESCRIPTOR),
            _ => Ok(()),
        },
    );
    if result.is_err() {
        if let Some((id, token)) = holder {
            e.release_local_binder_holder(id, token)?;
        }
    }
    result
}

// Called only when the outer constructor fails before publication.
pub(in crate::java) fn discard(e: &mut Engine, listener: u64) -> Result<(), Error> {
    let instance = e
        .java_instances
        .values
        .get(&listener)
        .filter(|v| v.class == LISTENER && v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let Some(&Value::Long(token)) =
        instance
            .fields
            .get(&(binder::OWNER.into(), "mObject".into(), "J".into()))
    else {
        return Err(invalid());
    };
    e.release_local_binder_holder(listener, token as u64)?;
    e.java_instances.discard_unpublished(listener);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bytecode::{Register, Returned};
    use droidvm_apk::dex::MemberReference;

    #[test]
    fn callback_attaches_itself_under_the_aidl_descriptor() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let mut listener = 0;
        let outer = construct(&mut e, &[OUTER], |e, id, _| {
            listener = new(e, id)?;
            Ok(())
        })
        .unwrap();
        assert!(new(&mut e, outer).is_err());
        assert_eq!(e.registered_native_bytes(), 500);
        let obj = &e.java_instances.values[&listener];
        assert_eq!(
            obj.fields[&(
                LISTENER.into(),
                "this$0".into(),
                "Landroid/content/pm/LauncherApps;".into()
            )],
            Value::Reference(outer)
        );
        for class in [binder::OWNER, STUB, LISTENER] {
            assert!(obj.constructed_owners.contains(class));
        }
        let descriptor = &e.java_methods.classes[STUB].fields
            [&("DESCRIPTOR".into(), "Ljava/lang/String;".into())];
        assert_eq!(
            &obj.fields[&(
                binder::OWNER.into(),
                "mDescriptor".into(),
                "Ljava/lang/String;".into()
            )],
            descriptor
        );
        let query = MemberReference {
            owner: "Landroid/os/IBinder;".into(),
            name: "queryLocalInterface".into(),
            descriptor: "(Ljava/lang/String;)Landroid/os/IInterface;".into(),
        };
        for (name, expected) in [
            (DESCRIPTOR, listener),
            ("android.content.pm.ILauncherApps", 0),
        ] {
            let text = e.new_string(name).unwrap();
            let value = binder::invoke(
                &mut e,
                OUTER,
                &query,
                listener,
                &[Register::Reference(text)],
                0x72,
            )
            .unwrap();
            assert!(matches!(value, Some(Returned::Reference(id)) if id == expected));
        }
        assert!(discard(&mut e, outer).is_err());
    }

    #[test]
    fn failed_outer_construction_can_drop_its_unpublished_listener() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let mut listener = 0;
        let result = construct(&mut e, &[OUTER], |e, id, _| {
            listener = new(e, id)?;
            Err(invalid())
        });
        assert!(result.is_err());
        assert_eq!(e.registered_native_bytes(), 500);
        discard(&mut e, listener).unwrap();
        assert!(discard(&mut e, listener).is_err());
        assert_eq!(e.registered_native_bytes(), 0);
        assert!(!e.java_instances.values.contains_key(&listener));
    }
}
