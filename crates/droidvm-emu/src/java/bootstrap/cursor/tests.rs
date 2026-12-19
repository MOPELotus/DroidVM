use super::*;
use crate::java::{assignability, classes, constructors::throwable, instances};
use crate::strings;
use std::collections::HashSet;

const WINDOWED: &str = "android/database/AbstractWindowedCursor";
const SQLITE: &str = "android/database/sqlite/SQLiteCursor";

fn field<'a>(e: &'a Engine, id: u64, owner: &str, name: &str, ty: &str) -> &'a Value {
    &e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())]
}
fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> u64 {
    let Value::Reference(value) = *field(e, id, owner, name, ty) else {
        panic!("expected {owner}.{name}")
    };
    assert_ne!(value, 0);
    value
}

#[test]
fn cursor_initializes_default_interface_and_preserves_query_driver_hierarchy() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    for class in [
        "android/database/Cursor",
        "android/database/CrossProcessCursor",
        BASE,
        WINDOWED,
        OBSERVABLE,
        "android/database/sqlite/SQLiteCursorDriver",
    ] {
        assert!(instances::allocate(&mut e, class, &format!("L{class};")).is_err());
    }
    let cursor = instances::allocate(&mut e, SQLITE, &format!("L{SQLITE};")).unwrap();
    for ty in [
        "Landroid/database/Cursor;",
        "Landroid/database/CrossProcessCursor;",
        "Ljava/io/Closeable;",
    ] {
        assert!(assignability::reference(&mut e, cursor, ty).unwrap());
    }
    let interface = &e.java_methods.classes["android/database/Cursor"];
    assert_eq!(interface.state, classes::State::Initialized);
    for (n, kind) in ["NULL", "INTEGER", "FLOAT", "STRING", "BLOB"]
        .into_iter()
        .enumerate()
    {
        assert_eq!(
            interface.fields[&(format!("FIELD_TYPE_{kind}"), "I".into())],
            Value::Int(n as i32)
        );
    }
    assert_eq!(
        e.java_methods.classes[SQLITE].fields[&("NO_COUNT".into(), "I".into())],
        Value::Int(-1)
    );
    for (class, target) in [
        ("SQLiteDirectCursorDriver", "SQLiteCursorDriver"),
        ("SQLiteQuery", "SQLiteProgram"),
    ] {
        let ty = format!("Landroid/database/sqlite/{class};");
        let object = instances::allocate(&mut e, SQLITE, &ty).unwrap();
        assert!(assignability::reference(
            &mut e,
            object,
            &format!("Landroid/database/sqlite/{target};")
        )
        .unwrap());
    }
}

#[test]
fn parent_construction_shares_only_empty_extras_and_opens_a_guard_per_cursor() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let mut fresh = HashSet::new();
    for _ in 0..2 {
        // Exercise the parent body without publishing a complete SQLiteCursor.
        let id = instances::allocate(&mut e, SQLITE, &format!("L{SQLITE};")).unwrap();
        initialize_abstract(&mut e, id).unwrap();
        assert!(e.java_instances.values[&id].finalizer.is_some());
        assert_eq!(field(&e, id, BASE, "mPos", "I"), &Value::Int(-1));
        assert_eq!(field(&e, id, BASE, "mClosed", "Z"), &Value::Boolean(false));
        assert_eq!(
            field(
                &e,
                id,
                WINDOWED,
                "mWindow",
                "Landroid/database/CursorWindow;"
            ),
            &Value::Reference(0)
        );
        assert_eq!(
            field(&e, id, BASE, "mExtras", BUNDLE),
            &e.java_methods.classes["android/os/Bundle"].fields[&("EMPTY".into(), BUNDLE.into())]
        );
        assert!(fresh.insert(reference(&e, id, BASE, "mSelfObserverLock", OBJECT)));
        for name in ["DataSetObservable", "ContentObservable"] {
            let class = format!("android/database/{name}");
            let observable = reference(&e, id, BASE, &format!("m{name}"), &format!("L{class};"));
            assert_eq!(e.java_instances.values[&observable].class, class);
            assert!(fresh.insert(observable));
            let list = reference(&e, observable, OBSERVABLE, "mObservers", LIST);
            assert!(fresh.insert(list));
            assert_eq!(
                field(&e, list, "java/util/ArrayList", "size", "I"),
                &Value::Int(0)
            );
        }
        let guard = reference(&e, id, BASE, "mCloseGuard", GUARD);
        assert!(fresh.insert(guard));
        let error = reference(
            &e,
            guard,
            "dalvik/system/CloseGuard",
            "closerNameOrAllocationInfo",
            OBJECT,
        );
        let message = throwable::message(&mut e, error).unwrap();
        assert_eq!(
            strings::contents(&e, message).unwrap().as_ref(),
            "Explicit termination method 'AbstractCursor.close' not called"
                .encode_utf16()
                .collect::<Vec<_>>()
        );
    }
}
