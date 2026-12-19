//! IActivityManager.aidl:17,91 and Android 16 system/tools/aidl
//! `generate_java_binder.cpp:326–370,1087–1113`.
use crate::java::{
    assignability,
    bootstrap::binder,
    bytecode::{Register, Returned},
    classes,
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

pub(super) const TYPE: &str = "Landroid/app/IActivityManager;";
const STUB: &str = "android/app/IActivityManager$Stub";

pub(super) fn as_interface(e: &mut Engine, object: u64) -> Result<u64, Error> {
    query(e, object, TYPE, STUB)?.ok_or_else(|| Error::JavaLinkingUnavailable("IActivityManager.Stub.asInterface requires IActivityManager.Stub.Proxy for a non-local interface".into()))
}

// Android 16 generate_java_binder.cpp:326–400. None requests a new
// proxy. A null Binder returns a null interface without a query.
fn query(e: &mut Engine, object: u64, interface: &str, stub: &str) -> Result<Option<u64>, Error> {
    classes::initialize_engine(e, stub, e.current_tid)?;
    if object == 0 {
        return Ok(Some(0));
    }
    let field = MemberReference {
        owner: format!("L{stub};"),
        name: "DESCRIPTOR".into(),
        descriptor: "Ljava/lang/String;".into(),
    };
    let Operand::Reference(descriptor) = fields::read(e, stub, &field, 2)? else {
        return Err(Error::InvalidJavaField(field.name));
    };
    let query = MemberReference {
        owner: "Landroid/os/IBinder;".into(),
        name: "queryLocalInterface".into(),
        descriptor: "(Ljava/lang/String;)Landroid/os/IInterface;".into(),
    };
    let Some(Returned::Reference(owner)) = binder::invoke(
        e,
        stub,
        &query,
        object,
        &[Register::Reference(descriptor)],
        0x72,
    )?
    else {
        return Err(Error::JavaLinkingUnavailable(format!(
            "{}.Stub.asInterface requires the guest IBinder.queryLocalInterface override",
            interface
                .trim_end_matches(';')
                .rsplit('/')
                .next()
                .unwrap_or(interface)
        )));
    };
    if owner != 0 && assignability::reference(e, owner, interface)? {
        return Ok(Some(owner));
    }
    Ok(None)
}

impl Engine {
    pub(in crate::java) fn cached_aidl_interface(
        &mut self,
        binder: u64,
        interface: &str,
        stub: &str,
        proxy: &str,
    ) -> Result<u64, Error> {
        if let Some(owner) = query(self, binder, &format!("L{interface};"), stub)? {
            return Ok(owner);
        }
        classes::initialize_engine(self, proxy, self.current_tid)?;
        construct(self, &[proxy], |e, id, owner| {
            assign(
                e,
                id,
                owner,
                "mRemote",
                "Landroid/os/IBinder;",
                Value::Reference(binder),
            )
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn detached_binder_produces_distinct_proxies_for_the_same_target() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let wrap = |e: &mut Engine, object| {
            e.cached_aidl_interface(
                object,
                "android/content/pm/ILauncherApps",
                "android/content/pm/ILauncherApps$Stub",
                "android/content/pm/ILauncherApps$Stub$Proxy",
            )
            .unwrap()
        };
        assert_eq!(wrap(&mut e, 0), 0);
        let name = e.new_string("android.content.pm.ILauncherApps").unwrap();
        let target = e.new_local_binder(name).unwrap();
        let first = wrap(&mut e, target);
        let second = wrap(&mut e, target);
        assert_ne!(first, second);
        for id in [first, second] {
            let o = &e.java_instances.values[&id];
            assert_eq!(o.class, "android/content/pm/ILauncherApps$Stub$Proxy");
            assert_eq!(
                o.fields[&(
                    o.class.clone(),
                    "mRemote".into(),
                    "Landroid/os/IBinder;".into()
                )],
                Value::Reference(target)
            );
        }
    }
    #[test]
    fn null_is_returned_without_an_interface_query() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        assert_eq!(as_interface(&mut e, 0).unwrap(), 0);
        assert_eq!(
            e.java_methods.classes[STUB].state,
            classes::State::Initialized
        );
    }
}
