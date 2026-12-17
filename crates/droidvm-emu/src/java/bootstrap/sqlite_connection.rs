//! Android 16 SQLiteConnection.java:105–110,200–211.
use super::shapes::set_array;
use crate::{Engine, Error};

const OWNER: &str = "android/database/sqlite/SQLiteConnection";
const STRINGS: &str = "[Ljava/lang/String;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    set_array(e, OWNER, "EMPTY_STRING_ARRAY", STRINGS, 0)?;
    set_array(e, OWNER, "EMPTY_BYTE_ARRAY", "[B", 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, assignability, instances, values::Value};

    #[test]
    fn allocations_register_separate_finalizers_and_reuse_empty_arrays() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let allocate =
            |e: &mut Engine| instances::allocate(e, OWNER, &format!("L{OWNER};")).unwrap();
        let a = allocate(&mut e);
        let arrays = |e: &Engine| {
            let get = |name: &str, ty: &str| {
                let Value::Reference(id) =
                    e.java_methods.classes[OWNER].fields[&(name.into(), ty.into())]
                else {
                    panic!()
                };
                assert_eq!(arrays::descriptor(e, id), Some(ty));
                assert_eq!(arrays::length(e, id).unwrap(), 0);
                id
            };
            (
                get("EMPTY_STRING_ARRAY", STRINGS),
                get("EMPTY_BYTE_ARRAY", "[B"),
            )
        };
        let original = arrays(&e);
        let b = allocate(&mut e);
        assert_eq!(original, arrays(&e));
        let finalizer = |id| e.java_instances.values[&id].finalizer.unwrap();
        assert_ne!(finalizer(a), finalizer(b));
        assert!(assignability::reference(
            &mut e,
            a,
            "Landroid/os/CancellationSignal$OnCancelListener;"
        )
        .unwrap());
    }
}
