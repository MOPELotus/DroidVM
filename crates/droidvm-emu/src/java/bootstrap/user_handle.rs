//! Android 16 UserHandle.java:47–174,327–349 and Process.java:901–903.
use super::{
    class_value::{new_default, store},
    parcelling,
};
use crate::java::{
    arrays, classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};
const USER: &str = "android/os/UserHandle";
const TY: &str = "Landroid/os/UserHandle;";
const ARRAY: &str = "[Landroid/os/UserHandle;";
const SPARSE: &str = "Landroid/util/SparseArray;";

fn handle(e: &mut Engine, number: i32) -> Result<u64, Error> {
    construct(e, &[USER], |e, id, _| {
        assign(e, id, USER, "mHandle", "I", Value::Int(number))
    })
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    for (key, n) in [
        ("ALL", -1),
        ("CURRENT", -2),
        ("CURRENT_OR_SELF", -3),
        ("NULL", -10000),
        ("OWNER", 0),
        ("SYSTEM", 0),
    ] {
        let value = handle(e, n)?;
        store(e, USER, key, TY, Operand::Reference(value))?;
    }
    let cache = arrays::allocate(e, USER, ARRAY, 8)?;
    store(
        e,
        USER,
        "CACHED_USER_HANDLES",
        ARRAY,
        Operand::Reference(cache),
    )?;
    // SparseArray() delegates to SparseArray(0) on this Android release.
    let extra = new_default(e, USER, SPARSE)?;
    store(
        e,
        USER,
        "sExtraUserHandleCache",
        SPARSE,
        Operand::Reference(extra),
    )?;
    for i in 0..8 {
        let value = handle(e, 10 + i)?;
        arrays::put_reference(e, cache, i, value)?;
    }
    parcelling::creator(e, USER)
}

fn reference(e: &Engine, name: &str, ty: &str) -> Result<u64, Error> {
    match e.java_methods.classes[USER]
        .fields
        .get(&(name.into(), ty.into()))
    {
        Some(Value::Reference(id)) if *id != 0 => Ok(*id),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

impl Engine {
    /// Resolve `Process.myUserHandle` for the Android system user and the
    /// preallocated secondary users, without consulting the host UID.
    pub fn application_user_handle(&mut self) -> Result<u64, Error> {
        let user = self
            .application_user_id()
            .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?;
        classes::initialize_engine(self, USER, self.current_tid)?;
        match user {
            0 => reference(self, "SYSTEM", TY),
            10..=17 => arrays::get_reference(
                self,
                reference(self, "CACHED_USER_HANDLES", ARRAY)?,
                user - 10,
            ),
            _ => Err(Error::JavaLinkingUnavailable(
                "UserHandle extra cache unavailable".into(),
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn system_and_secondary_users_share_only_the_correct_cached_reference() {
        for user in [0, 10, 17] {
            let mut e = Engine::new().unwrap();
            assert!(e.application_user_handle().is_err());
            e.configure_application_uid(user * 100_000 + 10_000)
                .unwrap();
            let id = e.application_user_handle().unwrap();
            assert_eq!(e.application_user_handle().unwrap(), id);
            assert_ne!(
                reference(&e, "OWNER", TY).unwrap(),
                reference(&e, "SYSTEM", TY).unwrap()
            );
            assert_eq!(id == reference(&e, "SYSTEM", TY).unwrap(), user == 0);
            assert_eq!(
                e.java_instances.values[&id].fields[&(USER.into(), "mHandle".into(), "I".into())],
                Value::Int(user as i32)
            );
            let extra = reference(&e, "sExtraUserHandleCache", SPARSE).unwrap();
            assert_eq!(
                e.java_instances.values[&extra].fields[&(
                    "android/util/SparseArray".into(),
                    "mSize".into(),
                    "I".into()
                )],
                Value::Int(0)
            );
        }
        for user in [1, 9, 18] {
            let mut e = Engine::new().unwrap();
            e.configure_application_uid(user * 100_000 + 10_000)
                .unwrap();
            assert!(matches!(
                e.application_user_handle(),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
    }
}
