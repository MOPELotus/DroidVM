use super::super::{finish_native_open, open, tests::engine, LOG};
use super::*;
use sha2::{Digest, Sha256};
use std::time::Duration;

fn pending(path: &str, flags: i32) -> (Engine, u64) {
    let mut e = engine(4);
    e.configure_clock(Duration::from_secs(8000), Duration::from_millis(123))
        .unwrap();
    e.configure_java_format_locale("US").unwrap();
    e.configure_database_trace_enabled(false).unwrap();
    let name = e.new_string(path).unwrap();
    let source = e.new_sqlite_configuration(name, flags).unwrap();
    let journal = e.new_string("MEMORY").unwrap();
    assign(
        &mut e,
        source,
        configuration::OWNER,
        "journalMode",
        "Ljava/lang/String;",
        Value::Reference(journal),
    )
    .unwrap();
    assign(
        &mut e,
        source,
        configuration::OWNER,
        "foreignKeyConstraintsEnabled",
        "Z",
        Value::Boolean(true),
    )
    .unwrap();
    let pool = e.new_sqlite_connection_pool(source).unwrap();
    assert!(
        matches!(open(&mut e,pool,source,0,true),Err(Error::JavaLinkingUnavailable(s)) if s=="SQLiteConnection.nativeOpen")
    );
    let id = *e
        .java_instances
        .values
        .iter()
        .find(|(_, v)| v.class == OWNER)
        .unwrap()
        .0;
    (e, id)
}

pub(in crate::java::bootstrap::sqlite_connection) fn opened(
    path: &str,
    flags: i32,
) -> (Engine, u64, u64) {
    let (mut e, id) = pending(path, flags);
    let bytes = std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target/sqlite/libdroidvm_sqlite.so"),
    )
    .unwrap();
    e.install_sqlite_library(&bytes, &Sha256::digest(&bytes).into())
        .unwrap();
    e.mount_writable(b"/db").unwrap();
    if flags & 1 != 0 {
        e.seed_writable_file(path, b"").unwrap();
    }
    let ptr = e
        .open_sqlite_file(path.as_bytes(), flags, -1, -1)
        .unwrap()
        .unwrap();
    let Value::Reference(log) = e.java_instances.values[&id].fields
        [&(OWNER.into(), "mRecentOperations".into(), LOG.into())]
    else {
        panic!()
    };
    finish_native_open(&mut e, id, log, 0, Ok(ptr)).unwrap();
    (e, id, ptr)
}

#[test]
fn missing_native_handle_cannot_configure_a_connection() {
    let (mut e, id) = pending(":memory:", 0);
    assert!(matches!(
        configure(&mut e, id),
        Err(Error::InvalidJavaObject(_))
    ));
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn read_only_skips_page_size_and_clears_truncation() {
    let (mut e, id, ptr) = opened("/db/read.db", 1);
    let config = Connection::read(&e, id).unwrap().config;
    assign(
        &mut e,
        config,
        configuration::OWNER,
        "shouldTruncateWalFile",
        "Z",
        Value::Boolean(true),
    )
    .unwrap();
    configure(&mut e, id).unwrap();
    assert_eq!(
        configuration::field(&e, config, "shouldTruncateWalFile", "Z").unwrap(),
        Value::Boolean(false)
    );
    e.close_sqlite_file(ptr).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn disk_queries_page_size_before_foreign_keys() {
    let (mut e, id, ptr) = opened("/db/write.db", 0x1000_0000);
    assert!(
        matches!(configure(&mut e,id),Err(Error::MissingFilesystemStatistics(path)) if path=="/data")
    );
    let sql = literal(&mut e, "PRAGMA foreign_keys").unwrap();
    assert_eq!(statement::execute_for_long(&mut e, id, sql).unwrap(), 0);
    e.close_sqlite_file(ptr).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn memory_sets_foreign_keys_without_reading_filesystem_statistics() {
    let (mut e, id, ptr) = opened(":memory:", 0);
    configure(&mut e, id).unwrap();
    let sql = literal(&mut e, "PRAGMA foreign_keys").unwrap();
    assert_eq!(statement::execute_for_long(&mut e, id, sql).unwrap(), 1);
    e.close_sqlite_file(ptr).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn memory_reconfigures_journal_to_off() {
    let (mut e, id, ptr) = opened(":memory:", 0);
    let db = Connection::read(&e, id).unwrap();
    let mode = e.new_string("off").unwrap();
    assign(
        &mut e,
        db.config,
        configuration::OWNER,
        "journalMode",
        "Ljava/lang/String;",
        Value::Reference(mode),
    )
    .unwrap();
    configure(&mut e, id).unwrap();
    let query = literal(&mut e, "PRAGMA journal_mode").unwrap();
    let id = statement::execute_for_string(&mut e, id, query).unwrap();
    assert!(crate::strings::contents(&e, id)
        .unwrap()
        .iter()
        .copied()
        .eq("off".encode_utf16()));
    e.close_sqlite_file(ptr).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn disk_changes_numeric_and_text_settings_using_their_actual_return_kinds() {
    let (mut e, id, ptr) = opened("/db/limits.db", 0x1000_0000);
    let db = Connection::read(&e, id).unwrap();
    let sync = e.new_string("OFF").unwrap();
    assign(
        &mut e,
        db.config,
        configuration::OWNER,
        "syncMode",
        "Ljava/lang/String;",
        Value::Reference(sync),
    )
    .unwrap();
    db.numeric(&mut e, "PRAGMA page_size", 8192, false).unwrap();
    db.journal(&mut e).unwrap();
    db.sync(&mut e).unwrap();
    db.numeric(&mut e, "PRAGMA journal_size_limit", 524_288, true)
        .unwrap();
    for (name, expected) in [
        ("PRAGMA page_size", 8192),
        ("PRAGMA synchronous", 0),
        ("PRAGMA journal_size_limit", 524_288),
    ] {
        let query = literal(&mut e, name).unwrap();
        assert_eq!(
            statement::execute_for_long(&mut e, id, query).unwrap(),
            expected
        );
    }
    e.close_sqlite_file(ptr).unwrap();
}

#[test]
#[ignore = "requires tests/sqlite/build.sh and Android 36 resources.arsc"]
fn disk_applies_framework_defaults_and_guest_page_size_before_locale() {
    let (mut e, id, ptr) = opened("/db/full.db", 0x1000_0000);
    e.java_methods.archive = crate::java::dex_file::sample_engine().java_methods.archive;
    e.mount_apk_snapshot("/guest/base.apk").unwrap();
    e.mount_read_only(b"/lib", []).unwrap();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
        .unwrap();
    e.bind_apk_class_loader(loader, dex).unwrap();
    let file = std::env::var_os("DROIDVM_TEST_SDK36_ARSC").unwrap_or_else(|| {
        concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../target/android36-public-resources.arsc"
        )
        .into()
    });
    e.install_framework_resources(loader, &std::fs::read(file).unwrap())
        .unwrap();
    e.configure_filesystem_statistics(
        "/data",
        crate::FilesystemStatistics {
            magic: 0xef53,
            block_size: 65_536,
            blocks: 1_000_000,
            free_blocks: 500_000,
            available_blocks: 400_000,
            files: 64_000,
            free_files: 60_000,
            name_length: 255,
            fragment_size: 8192,
            flags: 0,
        },
    )
    .unwrap();
    configure(&mut e, id).unwrap();
    let query = literal(&mut e, "PRAGMA journal_mode").unwrap();
    let journal = statement::execute_for_string(&mut e, id, query).unwrap();
    assert!(crate::strings::contents(&e, journal)
        .unwrap()
        .iter()
        .copied()
        .eq("memory".encode_utf16()));
    for (sql, expected) in [
        ("PRAGMA page_size", 8192),
        ("PRAGMA foreign_keys", 1),
        ("PRAGMA synchronous", 2),
        ("PRAGMA journal_size_limit", 524_288),
        ("PRAGMA wal_autocheckpoint", 100),
    ] {
        let query = literal(&mut e, sql).unwrap();
        assert_eq!(
            statement::execute_for_long(&mut e, id, query).unwrap(),
            expected,
            "{sql}"
        );
    }
    e.close_sqlite_file(ptr).unwrap();
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn ordinary_close_evicts_all_idle_statements_and_records_one_close() {
    use crate::java::constructors::lru_cache::OWNER as LRU;
    let (mut e, conn, _) = opened(":memory:", 0x1000_0000);
    for sql in ["SELECT 1", "SELECT 2"] {
        let sql = e.new_string(sql).unwrap();
        statement::execute_for_long(&mut e, conn, sql).unwrap();
    }
    let reference = |name: &str, ty: &str| {
        let Value::Reference(id) =
            e.java_instances.values[&conn].fields[&(OWNER.into(), name.into(), ty.into())]
        else {
            panic!()
        };
        id
    };
    let cache = reference("mPreparedStatementCache", super::super::CACHE);
    let log = reference("mRecentOperations", LOG);
    let guard = statement::guard(&e, conn).unwrap();
    for _ in 0..2 {
        super::super::close(&mut e, conn).unwrap();
        assert_eq!(statement::db(&e, conn).unwrap(), 0);
        for (id, owner, name, ty, result) in [
            (cache, LRU, "size", "I", Value::Int(0)),
            (cache, LRU, "evictionCount", "I", Value::Int(2)),
            (
                log,
                "android/database/sqlite/SQLiteConnection$OperationLog",
                "mIndex",
                "I",
                Value::Int(3),
            ),
            (
                guard,
                "dalvik/system/CloseGuard",
                "closerNameOrAllocationInfo",
                "Ljava/lang/Object;",
                Value::Reference(0),
            ),
        ] {
            assert_eq!(
                e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())],
                result
            );
        }
    }
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn only_vm_abort_of_an_unpublished_connection_reclaims_unreleased_statements() {
    let (mut e, conn, db) = opened(":memory:", 0x1000_0000);
    let stmt = e
        .sqlite_prepare(db, &"SELECT 17".encode_utf16().collect::<Vec<_>>())
        .unwrap();
    assert!(
        matches!(super::super::close(&mut e,conn),Err(Error::Elf(message)) if message.contains("returned 5"))
    );
    assert_eq!(statement::db(&e, conn).unwrap(), db);
    assert_eq!(e.sqlite_long(db, stmt.ptr).unwrap(), 17);
    super::super::abort_open(&mut e, conn, db).unwrap();
    assert_eq!(statement::db(&e, conn).unwrap(), 0);
}
