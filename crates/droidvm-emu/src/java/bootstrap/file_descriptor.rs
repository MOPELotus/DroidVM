//! Android 16 FileDescriptor.java and jdk.internal.access.SharedSecrets.
use super::{class_value::store, unsafe_singleton};
use crate::java::{classes, constructors, fields::Operand, instances};
use crate::{Engine, Error};

const FD: &str = "java/io/FileDescriptor";
const DESC: &str = "Ljava/io/FileDescriptor;";
const SECRETS: &str = "jdk/internal/access/SharedSecrets";
const ACCESS: &str = "Ljdk/internal/access/JavaIOFileDescriptorAccess;";
const LANG: &str = "Ljava/lang/JavaLangAccess;";

fn empty_object(e: &mut Engine, caller: &str, owner: &str) -> Result<u64, Error> {
    let id = instances::allocate(e, caller, &format!("L{owner};"))?;
    constructors::bootstrap(e, id, owner, &[])?;
    Ok(id)
}

pub(super) fn shared_secrets(e: &mut Engine) -> Result<(), Error> {
    let singleton = unsafe_singleton::get(e, SECRETS)?;
    store(
        e,
        SECRETS,
        "unsafe",
        "Ljdk/internal/misc/Unsafe;",
        Operand::Reference(singleton),
    )?;
    let language = empty_object(e, SECRETS, "java/lang/JavaLangAccess")?;
    store(
        e,
        SECRETS,
        "javaLangAccess",
        LANG,
        Operand::Reference(language),
    )
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    for (fd, name) in [(0, "in"), (1, "out"), (2, "err")] {
        let id = instances::allocate(e, FD, DESC)?;
        constructors::standard_descriptor(e, id, fd)?;
        store(e, FD, name, DESC, Operand::Reference(id))?;
    }
    let access = empty_object(e, FD, "java/io/FileDescriptor$1")?;
    classes::initialize_engine(e, SECRETS, e.current_tid)?;
    store(
        e,
        SECRETS,
        "javaIOFileDescriptorAccess",
        ACCESS,
        Operand::Reference(access),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::values::Value;
    #[test]
    fn public_constructor_leaves_the_descriptor_invalid() {
        let mut e = Engine::new().unwrap();
        let id = crate::java::bootstrap::new_default(&mut e, FD, DESC).unwrap();
        let fields = &e.java_instances.values[&id].fields;
        assert_eq!(
            fields[&(FD.into(), "descriptor".into(), "I".into())],
            Value::Int(-1)
        );
        assert_eq!(
            fields[&(FD.into(), "append".into(), "Z".into())],
            Value::Boolean(false)
        );
        assert!(constructors::standard_descriptor(&mut e, id, 0).is_err());
    }
    use crate::java::{classes::State, instances::Construction};
    fn reference(e: &Engine, owner: &str, name: &str, ty: &str) -> u64 {
        let Value::Reference(id) = e.java_methods.classes[owner].fields[&(name.into(), ty.into())]
        else {
            panic!()
        };
        id
    }
    #[test]
    fn standard_descriptors_snapshot_append_flags_and_register_shared_access() {
        let mut e = Engine::new().unwrap();
        assert!(e.descriptors.set_status(1, true, false));
        assert_eq!(e.descriptors.duplicate_to(1, 2, false), Ok(Some(2)));
        classes::initialize_engine(&mut e, FD, 1).unwrap();
        assert!(e.descriptors.set_status(1, false, false));
        classes::initialize_engine(&mut e, FD, 1).unwrap();
        let mut locks = std::collections::HashSet::new();
        for (fd, name) in [(0, "in"), (1, "out"), (2, "err")] {
            let id = reference(&e, FD, name, DESC);
            let object = &e.java_instances.values[&id];
            assert_eq!(object.construction, Construction::Complete);
            let get = |name: &str, ty: &str| &object.fields[&(FD.into(), name.into(), ty.into())];
            assert_eq!(get("ownerId", "J"), &Value::Long(0));
            assert_eq!(get("descriptor", "I"), &Value::Int(fd));
            assert_eq!(get("append", "Z"), &Value::Boolean(fd != 0));
            let &Value::Reference(lock) = get("releaseLock", "Ljava/lang/Object;") else {
                panic!()
            };
            assert!(locks.insert(lock));
            assert_eq!(e.java_instances.values[&lock].class, "java/lang/Object");
        }
        let access = reference(&e, SECRETS, "javaIOFileDescriptorAccess", ACCESS);
        assert_eq!(
            e.java_instances.values[&access].class,
            "java/io/FileDescriptor$1"
        );
        assert_eq!(
            e.java_methods.classes["java/lang/System"].state,
            State::Uninitialized
        );
    }
    #[test]
    fn secrets_alone_do_not_publish_descriptors_and_closed_fd_preserves_native_bit_test() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, SECRETS, 1).unwrap();
        assert_eq!(
            reference(&e, SECRETS, "javaIOFileDescriptorAccess", ACCESS),
            0
        );
        assert_ne!(reference(&e, SECRETS, "javaLangAccess", LANG), 0);
        assert_eq!(
            reference(&e, SECRETS, "unsafe", "Ljdk/internal/misc/Unsafe;"),
            unsafe_singleton::get(&mut e, SECRETS).unwrap()
        );
        assert_eq!(e.java_methods.classes[FD].state, State::Uninitialized);
        assert!(e.descriptors.close(2));
        classes::initialize_engine(&mut e, FD, 1).unwrap();
        let err = reference(&e, FD, "err", DESC);
        assert_eq!(
            e.java_instances.values[&err].fields[&(FD.into(), "append".into(), "Z".into())],
            Value::Boolean(true)
        );
        assert!(e.descriptors.status_flags(2).is_none());
    }
}
