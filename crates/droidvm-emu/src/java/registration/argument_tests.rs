//! Android 16 ART `runtime/jni/jni_internal.cc` lines 373–386, 2560–2611.
use crate::java::{instances::Construction, values::Value};
use crate::{jni, strings, Engine, Error, RegisterARM64, RegistrationFailure};

fn register(e: &mut Engine, class: u64, table: u64, count: u64) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, class)?;
    e.uc.reg_write(RegisterARM64::X2, table)?;
    e.uc.reg_write(RegisterARM64::X3, count)?;
    e.set_ret(0xdead_beef)?;
    jni::call(e, jni::REGISTER_NATIVES)?;
    e.reg(0)
}

#[test]
fn zero_jint_count_ignores_upper_bits_and_never_reads_the_table() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    let cursor = e.objects.next;
    for table in [0, u64::MAX] {
        for count in [0, 0xffff_ffff_0000_0000] {
            assert_eq!(register(&mut e, class, table, count).unwrap(), 0);
        }
    }
    assert_eq!(e.objects.next, cursor);
    assert_eq!(e.registry.0, Vec::new());
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn negative_jint_count_null_class_or_missing_required_table_abort_the_guest() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    for (owner, table, count) in [
        (class, u64::MAX, 0x8000_0000),
        (class, u64::MAX, 0x0000_0001_ffff_ffff),
        (0, 0, 0),
        (0, u64::MAX, 1),
        (class, 0, 0xffff_ffff_0000_0001),
    ] {
        assert!(matches!(
            register(&mut e, owner, table, count),
            Err(Error::GuestAbort(_))
        ));
        assert_eq!(jni::pending(&e), None);
        assert_eq!(e.registry.0, Vec::new());
    }
}

#[test]
fn non_class_references_and_unreadable_tables_report_vm_errors() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    let string = e.new_string("java/lang/String").unwrap();
    let raw = e.new_object(0).unwrap();
    for (owner, table, count) in [
        (string, 0, 0),
        (raw, 0, 0),
        (class, 1, 1),
        (class, u64::MAX - 7, 1),
    ] {
        let error = register(&mut e, owner, table, count).unwrap_err();
        assert!(!matches!(
            error,
            Error::GuestAbort(_) | Error::UnsupportedJni(_)
        ));
        assert_eq!(jni::pending(&e), None);
        assert_eq!(e.registry.0, Vec::new());
    }
}

#[test]
fn null_members_return_jni_err_and_keep_the_corresponding_no_such_method_error() {
    let mut e = Engine::new().unwrap();
    let class = e.intern_class("java/lang/String").unwrap();
    let table = e.alloc_data(24, 8).unwrap();
    let name = e.alloc_data(16, 8).unwrap();
    e.write(name, b"toCharArray\0").unwrap();
    let sig = e.alloc_data(8, 8).unwrap();
    e.write(sig, b"()[C\0").unwrap();
    // The first null field takes precedence over later nulls. None of these
    // entries reaches method resolution, and no function pointer is bound.
    for (method, signature, kind, failure) in [
        (0, 0, "method name", RegistrationFailure::NullName),
        (0, sig, "method name", RegistrationFailure::NullName),
        (
            name,
            0,
            "method signature",
            RegistrationFailure::NullSignature,
        ),
        (
            name,
            sig,
            "native function",
            RegistrationFailure::NullFunction,
        ),
    ] {
        e.write_u64(table, method).unwrap();
        e.write_u64(table + 8, signature).unwrap();
        e.write_u64(table + 16, 0).unwrap();
        assert_eq!(
            register(&mut e, class, table, 0x8000_0000_0000_0001).unwrap(),
            u64::from(u32::MAX)
        );
        let exception = jni::pending(&e).unwrap();
        assert_eq!(e.pending_registration_failure(), Some(failure));
        let instance = &e.java_instances.values[&exception];
        assert_eq!(instance.class, "java/lang/NoSuchMethodError");
        assert_eq!(instance.construction, Construction::Complete);
        let key = (
            "java/lang/Throwable".into(),
            "detailMessage".into(),
            "Ljava/lang/String;".into(),
        );
        let Value::Reference(message) = instance.fields[&key] else {
            panic!("Throwable.detailMessage must be a reference");
        };
        let text = strings::contents(&e, message).unwrap();
        assert_eq!(
            String::from_utf16(&text).unwrap(),
            format!("{kind} is null at index 0")
        );
        jni::call(&mut e, 15).unwrap();
        assert_eq!(e.reg(0).unwrap(), exception);
        assert_eq!(jni::pending(&e), Some(exception));
        assert_eq!(e.registry.0, Vec::new());
        jni::call(&mut e, 17).unwrap();
        assert_eq!(jni::pending(&e), None);
        assert_eq!(e.pending_registration_failure(), None);
    }
}

#[test]
fn ordinary_no_such_method_error_has_no_registration_failure() {
    let mut e = Engine::new().unwrap();
    let exception =
        crate::java::constructors::throwable::no_such_method(&mut e, "missing").unwrap();
    jni::raise(&mut e, exception).unwrap();
    assert_eq!(e.pending_registration_failure(), None);
    assert_eq!(jni::pending(&e), Some(exception));
}
