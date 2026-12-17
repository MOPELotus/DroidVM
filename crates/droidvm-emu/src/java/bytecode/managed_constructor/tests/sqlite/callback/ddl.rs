//! Exercise unbound execSQL via the helper callback's own DEX reference table.
use super::*;
use crate::java::{
    bootstrap::{sqlite_database::exec_sql, sqlite_session},
    source::Source,
};

const SQL: [&str; 3] = [
    "CREATE TABLE widgets(id INTEGER PRIMARY KEY, name TEXT)",
    "/* schema */ CREATE UNIQUE INDEX by_name ON widgets(name)",
    "INSERT INTO widgets VALUES (42, 'ink')",
];

fn source() -> Source {
    let mut bytes = crate::java::tests::minimal_dex();
    // One external method at index zero with a single String argument.
    bytes[96..104].fill(0);
    let mut pointers = Vec::new();
    for s in [DB, "Ljava/lang/String;", "V", "execSQL", "VL"]
        .into_iter()
        .chain(SQL)
    {
        assert!(s.is_ascii() && s.len() < 128);
        pointers.push(bytes.len() as u32);
        bytes.push(s.len() as u8);
        bytes.extend_from_slice(s.as_bytes());
        bytes.push(0);
    }
    while bytes.len() % 4 != 0 {
        bytes.push(0);
    }
    let offset = bytes.len() as u32;
    bytes[56..60].copy_from_slice(&(pointers.len() as u32).to_le_bytes());
    bytes[60..64].copy_from_slice(&offset.to_le_bytes());
    for p in pointers {
        bytes.extend_from_slice(&p.to_le_bytes());
    }
    let offset = bytes.len() as u32;
    bytes[140..144].copy_from_slice(&4u32.to_le_bytes());
    bytes[148..152].copy_from_slice(&offset.to_le_bytes());
    bytes.extend_from_slice(&[1, 0, 0, 0, 1, 0]);
    let len = bytes.len() as u32;
    bytes[32..36].copy_from_slice(&len.to_le_bytes());
    Source::from_bytes("create.dex".into(), bytes).unwrap()
}

fn install_schema(e: &mut Engine) {
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    class.source = Some(Arc::new(source()));
    let methods = &mut Arc::make_mut(&mut class.definition).methods;
    for name in ["onConfigure", "onCreate"] {
        let mut code = Vec::new();
        if name == "onCreate" {
            for i in 0..3 {
                // const-string v0, #i+5; invoke-virtual {v1, v0}, execSQL(String).
                code.extend([0x001a, i + 5, 0x206e, 0, 0x0001]);
            }
        }
        code.push(0x000e);
        let method = methods.iter_mut().find(|m| m.name == name).unwrap();
        method.code = ordinary(CALLBACK, 2, 2, &code).code;
        method.code.as_mut().unwrap().outgoing = 2;
    }
}

fn seq(e: &Engine, id: u64) -> Value {
    field(
        e,
        id,
        &e.java_instances.values[&id].class,
        "mDatabaseSeqNum",
        "J",
    )
}
fn get(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
    let Value::Reference(id) = field(e, id, &e.java_instances.values[&id].class, name, ty) else {
        panic!()
    };
    id
}
fn scalar(e: &mut Engine, db: u64, sql: &str) -> i64 {
    let id = e.new_string(sql).unwrap();
    sqlite_session::execute_for_long(e, db, id, true).unwrap()
}
#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn dex_exec_sql_uses_the_create_transaction_and_invalidates_acquired_caches() {
    let (mut e, id) = setup("");
    install_schema(&mut e);
    writable(&mut e, id, false).unwrap();
    let db = cached(&e, id);
    assert_eq!(version::get(&mut e, db).unwrap(), 12);
    assert_eq!(
        scalar(
            &mut e,
            db,
            "SELECT id FROM widgets INDEXED BY by_name WHERE name='ink'"
        ),
        42
    );
    let pool = get(
        &e,
        db,
        "mConnectionPoolLocked",
        "Landroid/database/sqlite/SQLiteConnectionPool;",
    );
    let conn = get(
        &e,
        pool,
        "mAvailablePrimaryConnection",
        "Landroid/database/sqlite/SQLiteConnection;",
    );
    let cache = get(
        &e,
        conn,
        "mPreparedStatementCache",
        "Landroid/database/sqlite/SQLiteConnection$PreparedStatementCache;",
    );
    for id in [pool, cache] {
        assert_eq!(seq(&e, id), Value::Long(3));
    }
    sqlite_session::begin_transaction(&mut e, db).unwrap();
    let sql = e.new_string("DROP TABLE widgets").unwrap();
    exec_sql(&mut e, db, sql).unwrap();
    sqlite_session::end_transaction(&mut e, db).unwrap();
    assert_eq!(
        scalar(
            &mut e,
            db,
            "SELECT id FROM widgets INDEXED BY by_name WHERE name='ink'"
        ),
        42
    );
    let sql = e.new_string("DROP INDEX by_name").unwrap();
    exec_sql(&mut e, db, sql).unwrap();
    // Outside a transaction, the primary was returned before invalidation.
    assert_eq!(seq(&e, pool), Value::Long(5));
    assert_eq!(seq(&e, cache), Value::Long(4));
    assert!(matches!(
        exec_sql(&mut e, db, 0),
        Err(Error::UncaughtJavaException { .. })
    ));
    close(&mut e, db).unwrap();
}
