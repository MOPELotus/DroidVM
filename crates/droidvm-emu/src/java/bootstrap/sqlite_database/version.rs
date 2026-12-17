//! Android 16 SQLiteDatabase.java:1365–1375,1493–1500,2153–2155,2215–2251.
//! DatabaseUtils.java:1027–1043. Only the two unbound `user_version` statements.
use super::{acquire_reference, release_reference, Engine, Error, OWNER};
use crate::java::bootstrap::sqlite_statement as statement;
use droidvm_apk::dex::Method;

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    [("getVersion", "()I"), ("setVersion", "(I)V")]
        .into_iter()
        .filter(move |_| class == OWNER)
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 1,
            code: None,
        })
}

pub(in crate::java) fn get(e: &mut Engine, db: u64) -> Result<i32, Error> {
    let sql = e.intern_utf16_string(&"PRAGMA user_version;".encode_utf16().collect::<Vec<_>>())?;
    // compileStatement releases the database before longForQuery executes.
    acquire_reference(e, db)?;
    let compiled = statement::new(e, db, sql);
    release_reference(e, db)?;
    let stmt = compiled?;
    let result = statement::simple_query_for_long(e, stmt);
    statement::close(e, stmt)?;
    result.map(|v| v as i32)
}

pub(in crate::java) fn set(e: &mut Engine, db: u64, version: i32) -> Result<(), Error> {
    let sql = e.new_string(&format!("PRAGMA user_version = {version}"))?;
    // executeSql keeps the database reference through statement.close().
    acquire_reference(e, db)?;
    let result = (|| {
        if e.sqlite_statement_type(sql)? != 7 {
            return Err(Error::InvalidJavaMethod("expected a version PRAGMA".into()));
        }
        let stmt = statement::new(e, db, sql)?;
        let result = statement::execute_update_delete(e, stmt);
        statement::close(e, stmt)?;
        result.map(|_| ())
    })();
    release_reference(e, db)?;
    result
}
