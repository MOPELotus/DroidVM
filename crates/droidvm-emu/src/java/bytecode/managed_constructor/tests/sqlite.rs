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
    run_with_context(e, id, 0, name, version, frame)
}
fn run_with_context(
    e: &mut Engine,
    id: u64,
    context: u64,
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
        Register::Reference(context),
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

fn writable(e: &mut Engine, id: u64, range: bool) -> Result<(), Error> {
    use crate::java::bytecode::{
        execute_static,
        tests::{bootstrap_method_source, ordinary},
    };
    let src = bootstrap_method_source(
        if range {
            "Ltest/DbHelper;"
        } else {
            "Landroid/database/sqlite/SQLiteOpenHelper;"
        },
        "getWritableDatabase",
        "Landroid/database/sqlite/SQLiteDatabase;",
        "L",
    );
    let op = if range { 0x0174 } else { 0x106e };
    let mut m = ordinary(
        "(Ltest/DbHelper;)Landroid/database/sqlite/SQLiteDatabase;",
        1,
        1,
        &[op, 0, 0, 0x000c, 0x0011],
    );
    m.code.as_mut().unwrap().outgoing = 1;
    execute_static(
        "java/lang/Object",
        &m,
        Some(&src),
        &[Register::Reference(id)],
        Some(e),
    )?;
    Ok(())
}

#[test]
fn recursive_open_preserves_the_outer_initialization_and_releases_the_monitor() {
    use crate::java::{constructors::assign, monitor};
    let mut e = engine(Some(false));
    let id = allocate(&mut e);
    run(&mut e, id, 0, 5, None).unwrap();
    assign(
        &mut e,
        id,
        OWNER,
        "mIsInitializing",
        "Z",
        Value::Boolean(true),
    )
    .unwrap();
    let Err(Error::UncaughtJavaException { object }) = writable(&mut e, id, false) else {
        panic!("missing recursive open exception")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/IllegalStateException"
    );
    let Value::Reference(message) = field(
        &e,
        object,
        "java/lang/Throwable",
        "detailMessage",
        "Ljava/lang/String;",
    ) else {
        panic!()
    };
    assert_eq!(
        crate::strings::contents(&e, message).unwrap(),
        "getDatabase called recursively"
            .encode_utf16()
            .collect::<Vec<_>>()
            .into()
    );
    assert_eq!(
        field(&e, id, OWNER, "mIsInitializing", "Z"),
        Value::Boolean(true)
    );
    assert!(monitor::unlocked(&e, id).unwrap());
}

#[test]
fn failed_open_does_not_publish_a_database_or_leave_locks_held() {
    use crate::java::monitor;
    let mut e = engine(Some(true));
    crate::java::bootstrap::sqlite_open_helper::open::configure_test(&mut e);
    let name = e.new_string("named.db").unwrap();
    for key in [0, name] {
        let id = allocate(&mut e);
        run(&mut e, id, key, 5, None).unwrap();
        let Value::Reference(lock) = field(&e, id, OWNER, "mLock", "Ljava/lang/Object;") else {
            panic!()
        };
        for range in [true, false] {
            let error = writable(&mut e, id, range).unwrap_err();
            if key == 0 {
                assert!(
                    matches!(error, Error::JavaLinkingUnavailable(ref s) if s.starts_with("SQLiteConnection.")),
                    "{error:?}"
                );
                check_failed_database(&e);
            } else {
                let Error::UncaughtJavaException { object } = error else {
                    panic!("{error:?}")
                };
                assert_eq!(
                    e.java_instances.values[&object].class,
                    "java/lang/NullPointerException"
                );
            }
            assert!(monitor::unlocked(&e, id).unwrap());
            assert!(monitor::unlocked(&e, lock).unwrap());
            assert_eq!(
                field(&e, id, OWNER, "mIsInitializing", "Z"),
                Value::Boolean(false)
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
            assert_eq!(field(&e, id, OWNER, "mNewVersion", "I"), Value::Int(5));
        }
    }
}

#[test]
fn build_snapshots_all_eight_members_and_keeps_reference_identity() {
    use crate::java::{bootstrap::sqlite_open_helper::build, constructors::assign};
    let mut e = engine(Some(true));
    let id = allocate(&mut e);
    run(&mut e, id, 0, 1, None).unwrap();
    let Value::Reference(builder) =
        field(&e, id, OWNER, "mOpenParamsBuilder", &format!("L{BUILDER};"))
    else {
        panic!()
    };
    let mode = e.new_string("WAL").unwrap();
    assign(
        &mut e,
        builder,
        BUILDER,
        "mJournalMode",
        "Ljava/lang/String;",
        Value::Reference(mode),
    )
    .unwrap();
    assign(
        &mut e,
        builder,
        BUILDER,
        "mIdleConnectionTimeout",
        "J",
        Value::Long(9000),
    )
    .unwrap();
    let params = build(&mut e, builder).unwrap();
    let open = "android/database/sqlite/SQLiteDatabase$OpenParams";
    let fields = &e.java_instances.values[&params].fields;
    let members: Vec<_> = fields
        .iter()
        .filter(|((owner, _, _), _)| owner == open)
        .collect();
    assert_eq!(members.len(), 8);
    for ((_, name, ty), value) in members {
        assert_eq!(*value, field(&e, builder, BUILDER, name, ty));
    }
    assign(
        &mut e,
        builder,
        BUILDER,
        "mIdleConnectionTimeout",
        "J",
        Value::Long(0),
    )
    .unwrap();
    assert_eq!(
        field(&e, params, open, "mIdleConnectionTimeout", "J"),
        Value::Long(9000)
    );
    assert_ne!(build(&mut e, builder).unwrap(), params);
}

#[test]
fn invalid_name_throws_after_directory_creation_but_before_build_or_database_init() {
    use crate::java::{bytecode::tests::database_path, classes::State, monitor};
    use crate::syscall::{newfstatat, stat::Node};
    let (mut e, _, _, app) = database_path::fixture(16);
    e.properties = crate::properties::Store::device_fixture();
    e.configure_concurrent_open_helper(true).unwrap();
    e.mount_writable(b"/guest/app").unwrap();
    install(&mut e, CHILD, OWNER, Some(0x10001));
    let id = allocate(&mut e);
    let name = e.new_string("sub/store.db").unwrap();
    run_with_context(&mut e, id, app, name, 1, None).unwrap();
    let Value::Reference(lock) = field(&e, id, OWNER, "mLock", "Ljava/lang/Object;") else {
        panic!()
    };
    for range in [false, true] {
        let Err(Error::UncaughtJavaException { object }) = writable(&mut e, id, range) else {
            panic!("expected invalid name")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalArgumentException"
        );
        assert_eq!(
            newfstatat::node(&e, b"/guest/app/databases").unwrap(),
            Some(Node::Directory { permissions: 0o771 })
        );
        assert_eq!(
            newfstatat::node(&e, b"/guest/app/databases/sub").unwrap(),
            None
        );
        for owner in [
            "android/database/sqlite/SQLiteDatabase",
            "android/database/sqlite/SQLiteDatabase$OpenParams",
        ] {
            assert_eq!(e.java_methods.classes[owner].state, State::Uninitialized);
        }
        assert!(monitor::unlocked(&e, id).unwrap());
        assert!(monitor::unlocked(&e, lock).unwrap());
        assert_eq!(
            field(&e, id, OWNER, "mIsInitializing", "Z"),
            Value::Boolean(false)
        );
    }
}

fn check_failed_database(e: &Engine) {
    use crate::java::monitor;
    const DB: &str = "android/database/sqlite/SQLiteDatabase";
    let Value::Reference(map) = e.java_methods.classes[DB].fields
        [&("sActiveDatabases".into(), "Ljava/util/WeakHashMap;".into())]
    else {
        panic!()
    };
    assert_eq!(
        field(e, map, "java/util/WeakHashMap", "size", "I"),
        Value::Int(0)
    );
    let mut found = false;
    for (&db, object) in &e.java_instances.values {
        if object.class != DB {
            continue;
        }
        found = true;
        let Value::Reference(lock) = field(e, db, DB, "mLock", "Ljava/lang/Object;") else {
            panic!()
        };
        assert!(monitor::unlocked(e, lock).unwrap());
        assert_eq!(
            field(
                e,
                db,
                DB,
                "mConnectionPoolLocked",
                "Landroid/database/sqlite/SQLiteConnectionPool;"
            ),
            Value::Reference(0)
        );
        let Value::Reference(guard) =
            field(e, db, DB, "mCloseGuardLocked", "Ldalvik/system/CloseGuard;")
        else {
            panic!()
        };
        assert_eq!(
            field(
                e,
                guard,
                "dalvik/system/CloseGuard",
                "closerNameOrAllocationInfo",
                "Ljava/lang/Object;"
            ),
            Value::Reference(0)
        );
    }
    assert!(found);
}

mod callback;

#[test]
fn failed_file_open_does_not_reset_permissions_or_publish_a_handle() {
    use crate::java::bytecode::tests::database_path;
    let (mut e, _, _, app) = database_path::fixture(16);
    e.properties = crate::properties::Store::device_fixture();
    e.configure_concurrent_open_helper(true).unwrap();
    e.configure_java_format_locale("US").unwrap();
    e.configure_clock(
        std::time::Duration::from_secs(1_700_000_000),
        std::time::Duration::from_secs(1),
    )
    .unwrap();
    e.configure_android_log("example", Some(4)).unwrap();
    e.configure_database_trace_enabled(false).unwrap();
    e.configure_build_debuggable(false).unwrap();
    e.mount_writable(b"/guest/app").unwrap();
    e.seed_writable_directory("/guest/app/databases").unwrap();
    let path = "/guest/app/databases/named.db";
    e.seed_writable_file(path, b"old").unwrap();
    install(&mut e, CHILD, OWNER, Some(0x10001));
    let id = allocate(&mut e);
    let name = e.new_string("named.db").unwrap();
    run_with_context(&mut e, id, app, name, 1, None).unwrap();
    // This context has no user.language property. The file path resolves,
    // but building the database configuration must fail before chmod.
    let error = writable(&mut e, id, false).unwrap_err();
    assert!(
        matches!(&error,Error::JavaLinkingUnavailable(reason) if reason.contains("default locale")),
        "{error:?}"
    );
    let root = e.writable_root(path.as_bytes()).unwrap();
    assert_eq!(root.file_metadata(path.as_bytes()), Some((3, 0o600)));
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
}
