//! Android 16 SQLiteConnection.java:381–412, File.java:884–892,976–984.
//! The size check only consults the modeled guest mounts.
use super::{configuration, literal, modes, statement, Connection, Engine, Error, Value, OWNER};
use crate::{
    java::{assignability, file, instances},
    strings,
    syscall::{newfstatat, stat::Node},
};

fn reaches_threshold(e: &mut Engine, path: u64, threshold: i64) -> Result<bool, Error> {
    if threshold == 0 {
        return Ok(false);
    }
    let mut name = strings::contents(e, path)?.to_vec();
    name.extend("-wal".encode_utf16());
    let text = e.new_utf16_string(&name)?;
    let id = instances::allocate(e, OWNER, "Ljava/io/File;")?;
    file::initialize(e, id, text)?;
    if !file::access::check(e, id, "isFile")? {
        return Ok(false);
    }
    let bytes = strings::encode_art_utf8(&strings::contents(e, file::path(e, id)?)?);
    let Some(Node::Regular { size, .. }) = newfstatat::node(e, &bytes)? else {
        return Err(Error::InvalidJavaObject(
            "missing WAL file after isFile".into(),
        ));
    };
    Ok(size as i64 >= threshold)
}

impl Connection {
    pub(super) fn checkpoint(&self, e: &mut Engine) -> Result<(), Error> {
        match configuration::field(e, self.config, "shouldTruncateWalFile", "Z")? {
            Value::Boolean(false) => return Ok(()),
            Value::Boolean(true) => (),
            _ => return Err(Error::InvalidJavaField("shouldTruncateWalFile".into())),
        }
        let threshold = e.sqlite_wal_truncate_size()?;
        if threshold == 0 {
            return Ok(());
        }
        let path = super::super::text(e, self.config, "path")?;
        if !reaches_threshold(e, path, threshold)? {
            return Ok(());
        }
        let sql = literal(e, "PRAGMA wal_checkpoint(TRUNCATE)")?;
        match statement::execute_for_string(e, self.id, sql) {
            Ok(_) => self.clear_truncation(e),
            Err(Error::UncaughtJavaException { object })
                if assignability::reference(
                    e,
                    object,
                    "Landroid/database/sqlite/SQLiteException;",
                )? =>
            {
                let message = literal(e, "Failed to truncate the -wal file")?;
                modes::warn(e, message, Some(object))
            }
            Err(error) => Err(error),
        }
    }
}

#[test]
fn checkpoint_requires_a_regular_guest_file_at_the_exact_limit() {
    let mut e = Engine::new().unwrap();
    let path = e.new_string("/db//active").unwrap();
    assert!(!reaches_threshold(&mut e, path, 0).unwrap());
    e.configure_java_file_properties("/guest", None, None, None)
        .unwrap();
    assert!(reaches_threshold(&mut e, path, 1).is_err());
    e.mount_writable(b"/db").unwrap();
    assert!(!reaches_threshold(&mut e, path, 1).unwrap());
    e.seed_writable_file("/db/active-wal", b"1234").unwrap();
    for (threshold, expected) in [(-1, true), (0, false), (3, true), (4, true), (5, false)] {
        assert_eq!(
            reaches_threshold(&mut e, path, threshold).unwrap(),
            expected
        );
    }
    e.seed_writable_directory("/db/other-wal").unwrap();
    let dir = e.new_string("/db/other").unwrap();
    assert!(!reaches_threshold(&mut e, dir, -1).unwrap());
}
