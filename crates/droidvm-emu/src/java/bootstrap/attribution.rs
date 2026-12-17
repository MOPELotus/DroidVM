//! Android 16 ContextImpl.java:3630–3661, AttributionSource.java:97,158–182,624
//! and frameworks/native libs/permission/aidl AttributionSourceState.aidl.
use super::{class_value::store, parcelling};
use crate::java::{
    arrays, classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};
const OWNER: &str = "android/content/AttributionSource";
const STATE: &str = "android/content/AttributionSourceState";
const TY: &str = "Landroid/content/AttributionSourceState;";
const NEXT: &str = "[Landroid/content/AttributionSourceState;";
const STRINGS: &str = "[Ljava/lang/String;";
const BINDER: &str = "Landroid/os/Binder;";
const TOKEN: &str = "Landroid/os/IBinder;";

pub(super) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    if name == OWNER {
        let descriptor = e.intern_utf16_string(
            &"android.content.AttributionSource"
                .encode_utf16()
                .collect::<Vec<_>>(),
        )?;
        let token = e.new_local_binder(descriptor)?;
        store(e, OWNER, "sDefaultToken", BINDER, Operand::Reference(token))?;
    }
    parcelling::creator(e, name)
}

impl Engine {
    /// Construct the unregistered single-source attribution of an application
    /// context using default context parameters and the default device.
    pub fn new_default_attribution_source(&mut self, op_package: u64) -> Result<u64, Error> {
        if !crate::strings::is_string(self, op_package) {
            return Err(Error::InvalidJavaObject(
                "expected operation package".into(),
            ));
        }
        let uid = self
            .application_uid
            .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?;
        let pid = self.process_id;
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let Value::Reference(token) =
            self.java_methods.classes[OWNER].fields[&("sDefaultToken".into(), BINDER.into())]
        else {
            return Err(Error::InvalidJavaField("sDefaultToken".into()));
        };
        let permissions = arrays::allocate(self, OWNER, STRINGS, 0)?;
        construct(self, &[OWNER], |e, id, _| {
            let state = construct(e, &[STATE], |e, obj, _| {
                assign(e, obj, STATE, "pid", "I", Value::Int(-1))?;
                assign(e, obj, STATE, "uid", "I", Value::Int(-1))
            })?;
            assign(
                e,
                id,
                OWNER,
                "mAttributionSourceState",
                TY,
                Value::Reference(state),
            )?;
            for (key, value) in [("uid", uid), ("pid", pid), ("deviceId", 0)] {
                assign(e, state, STATE, key, "I", Value::Int(value as i32))?;
            }
            let next = arrays::allocate(e, OWNER, NEXT, 0)?;
            for (key, ty, value) in [
                ("token", TOKEN, token),
                ("packageName", "Ljava/lang/String;", op_package),
                ("renouncedPermissions", STRINGS, permissions),
                ("next", NEXT, next),
            ] {
                assign(e, state, STATE, key, ty, Value::Reference(value))?;
            }
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_sources_share_one_token_and_have_independent_empty_chains() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let package = e.new_string("example.app").unwrap();
        assert!(e.new_default_attribution_source(package).is_err());
        e.configure_application_uid(1_010_001).unwrap();
        assert!(e.new_default_attribution_source(0).is_err());
        let [first, second] = [(); 2].map(|()| e.new_default_attribution_source(package).unwrap());
        let field = |id, key: &str, ty: &str| {
            let obj = &e.java_instances.values[&id];
            obj.fields[&(obj.class.clone(), key.into(), ty.into())].clone()
        };
        let reference = |id, key, ty| {
            let Value::Reference(v) = field(id, key, ty) else {
                panic!()
            };
            v
        };
        let [a, b] = [first, second].map(|id| reference(id, "mAttributionSourceState", TY));
        assert_ne!(a, b);
        assert_eq!(field(a, "uid", "I"), Value::Int(1_010_001));
        assert_eq!(field(a, "pid", "I"), Value::Int(e.process_id as i32));
        assert_eq!(field(a, "deviceId", "I"), Value::Int(0));
        assert_eq!(reference(a, "packageName", "Ljava/lang/String;"), package);
        let token = reference(a, "token", TOKEN);
        assert_eq!(e.java_instances.values[&token].class, "android/os/Binder");
        assert_eq!(token, reference(b, "token", TOKEN));
        assert_eq!(e.registered_native_bytes(), 500);
        for (key, ty) in [("next", NEXT), ("renouncedPermissions", STRINGS)] {
            let left = reference(a, key, ty);
            assert_ne!(left, reference(b, key, ty));
            assert_eq!(arrays::length(&e, left).unwrap(), 0);
            assert_eq!(arrays::descriptor(&e, left), Some(ty));
        }
    }
}
