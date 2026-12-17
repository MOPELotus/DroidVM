use super::*;
use crate::java::{
    bootstrap::{
        concurrent_map::tests::fixture,
        sqlite_open_helper::{CTOR, OWNER},
    },
    values::Value,
};

const CHILD: &str = "test/DbHelper";
const BUILDER: &str = "android/database/sqlite/SQLiteDatabase$OpenParams$Builder";

fn engine(enabled: Option<bool>) -> Engine {
    let mut e = fixture();
    crate::jni::start_main(&mut e).unwrap();
    if let Some(flag) = enabled {
        e.configure_concurrent_open_helper(flag).unwrap();
    }
    install(&mut e, CHILD, OWNER, Some(0x10001));
    e
}
fn allocate(e: &mut Engine) -> u64 {
    instances::allocate(e, CHILD, "Ltest/DbHelper;").unwrap()
}
fn run(
    e: &mut Engine,
    id: u64,
    name: u64,
    version: i32,
    frame: Option<&Frame<'_>>,
) -> Result<(), Error> {
    let target = MemberReference {
        owner: format!("L{OWNER};"),
        name: "<init>".into(),
        descriptor: CTOR.into(),
    };
    let args = [
        Register::Reference(id),
        Register::Word(0),
        Register::Reference(name),
        Register::Word(0),
        Register::Word(version as u32),
    ];
    assert!(prepare(e, frame, &target, &args)?.is_none());
    Ok(())
}
fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Value {
    e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())].clone()
}
fn lock(e: &mut Engine, name: u64) -> u64 {
    let id = allocate(e);
    run(e, id, name, 1, None).unwrap();
    let Value::Reference(lock) = field(e, id, OWNER, "mLock", "Ljava/lang/Object;") else {
        panic!()
    };
    assert_ne!(lock, 0);
    lock
}

#[test]
fn sqlite_helper_creates_parameters_without_opening_the_database() {
    let mut e = engine(Some(true));
    let id = allocate(&mut e);
    let name = e.new_string("test.db").unwrap();
    run(&mut e, id, name, 7, None).unwrap();
    let instance = &e.java_instances.values[&id];
    assert_eq!(instance.construction, Construction::Complete);
    assert!(instance.constructed_owners.contains(OWNER));
    assert!(instance.constructed_owners.contains("java/lang/Object"));
    assert_eq!(
        field(&e, id, OWNER, "mName", "Ljava/lang/String;"),
        Value::Reference(name)
    );
    assert_eq!(field(&e, id, OWNER, "mNewVersion", "I"), Value::Int(7));
    assert_eq!(
        field(&e, id, OWNER, "mMinimumSupportedVersion", "I"),
        Value::Int(0)
    );
    assert_eq!(
        field(
            &e,
            id,
            OWNER,
            "mDatabase",
            "Landroid/database/sqlite/SQLiteDatabase;"
        ),
        Value::Reference(0)
    );
    assert_eq!(
        field(&e, id, OWNER, "mIsInitializing", "Z"),
        Value::Boolean(false)
    );
    let Value::Reference(builder) =
        field(&e, id, OWNER, "mOpenParamsBuilder", &format!("L{BUILDER};"))
    else {
        panic!()
    };
    for key in ["mLookasideSlotSize", "mLookasideSlotCount"] {
        assert_eq!(field(&e, builder, BUILDER, key, "I"), Value::Int(-1));
    }
    assert_eq!(
        field(&e, builder, BUILDER, "mIdleConnectionTimeout", "J"),
        Value::Long(-1)
    );
    assert_eq!(
        field(&e, builder, BUILDER, "mOpenFlags", "I"),
        Value::Int(0x1000_0000)
    );
    assert!(run(&mut e, id, name, 7, None).is_err());
}
#[test]
fn sqlite_helper_lock_selection_depends_on_flag_and_name_contents() {
    for enabled in [true, false] {
        let mut e = engine(Some(enabled));
        let a = e.new_string("a.db").unwrap();
        let equal = e.new_string("a.db").unwrap();
        let b = e.new_string("b.db").unwrap();
        let first = lock(&mut e, a);
        assert_eq!(lock(&mut e, equal) == first, enabled);
        assert_ne!(lock(&mut e, b), first);
        assert_ne!(lock(&mut e, 0), lock(&mut e, 0));
        assert!(e.configure_concurrent_open_helper(!enabled).is_err());
    }
}
#[test]
fn sqlite_helper_surviving_constructor_completes_the_subclass_only_on_return() {
    let mut e = engine(Some(false));
    let id = allocate(&mut e);
    let mut child = target();
    child.owner = format!("L{CHILD};");
    let frame = prepare(&mut e, None, &child, &[Register::Reference(id)])
        .unwrap()
        .unwrap();
    frame.begin_constructor(&mut e);
    run(&mut e, id, 0, 1, Some(&frame)).unwrap();
    assert_eq!(
        e.java_instances.values[&id].construction,
        Construction::Running(e.current_tid)
    );
    frame.finish_constructor(&mut e).unwrap();
    assert!(e.java_instances.values[&id]
        .constructed_owners
        .contains(CHILD));
    assert_eq!(
        e.java_instances.values[&id].construction,
        Construction::Complete
    );
}
#[test]
fn sqlite_helper_rejects_invalid_versions_before_consulting_the_flag() {
    let mut e = engine(None);
    let id = allocate(&mut e);
    let Err(Error::UncaughtJavaException { object }) = run(&mut e, id, 0, -4, None) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/IllegalArgumentException"
    );
    assert_eq!(
        e.java_instances.values[&id].construction,
        Construction::Failed
    );
    let next = allocate(&mut e);
    assert!(matches!(
        run(&mut e, next, 0, 1, None),
        Err(Error::DeviceProfile(_))
    ));
}
