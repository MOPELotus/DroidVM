//! Android 16 SQLiteConnection.java:280–286,321–375. Run only after
//! nativeOpen has returned and the open operation has finished.
mod modes;
mod wal;
use super::{assign, configuration, statement, Engine, Error, Value, CONFIG, OWNER};
use crate::java::instances::Construction;

pub(super) struct Connection {
    pub(super) ptr: u64,
    id: u64,
    pub(super) config: u64,
    pub(super) read_only: bool,
}

impl Connection {
    pub(super) fn read(e: &Engine, id: u64) -> Result<Self, Error> {
        let invalid = || Error::InvalidJavaObject("expected an opened SQLiteConnection".into());
        let instance = e
            .java_instances
            .values
            .get(&id)
            .filter(|obj| obj.class == OWNER && obj.construction == Construction::Complete)
            .ok_or_else(invalid)?;
        let field =
            |name: &str, ty: &str| instance.fields.get(&(OWNER.into(), name.into(), ty.into()));
        let (
            Some(Value::Long(ptr)),
            Some(Value::Reference(config)),
            Some(Value::Boolean(read_only)),
        ) = (
            field("mConnectionPtr", "J"),
            field("mConfiguration", CONFIG),
            field("mIsReadOnlyConnection", "Z"),
        )
        else {
            return Err(invalid());
        };
        if *ptr == 0 || *config == 0 {
            return Err(invalid());
        }
        Ok(Self {
            id,
            ptr: *ptr as u64,
            config: *config,
            read_only: *read_only,
        })
    }

    fn numeric(
        &self,
        e: &mut Engine,
        sql: &str,
        desired: i32,
        returns_row: bool,
    ) -> Result<(), Error> {
        let query = literal(e, sql)?;
        if statement::execute_for_long(e, self.id, query)? == i64::from(desired) {
            return Ok(());
        }
        let update = e.new_string(&format!("{sql}={desired}"))?;
        if returns_row {
            statement::execute_for_long(e, self.id, update)?;
        } else {
            statement::execute(e, self.id, update)?;
        }
        Ok(())
    }

    fn clear_truncation(&self, e: &mut Engine) -> Result<(), Error> {
        assign(
            e,
            self.config,
            configuration::OWNER,
            "shouldTruncateWalFile",
            "Z",
            Value::Boolean(false),
        )
    }
}

pub(super) fn literal(e: &mut Engine, text: &str) -> Result<u64, Error> {
    e.intern_utf16_string(&text.encode_utf16().collect::<Vec<_>>())
}

pub(super) fn configure(e: &mut Engine, id: u64) -> Result<(), Error> {
    let db = Connection::read(e, id)?;
    let memory = configuration::is_in_memory(e, db.config)?;
    if db.read_only {
        return db.clear_truncation(e);
    }
    if !memory {
        let size = e.sqlite_default_page_size()?;
        db.numeric(e, "PRAGMA page_size", size, false)?;
    }
    let Value::Boolean(enabled) =
        configuration::field(e, db.config, "foreignKeyConstraintsEnabled", "Z")?
    else {
        return Err(Error::InvalidJavaField(
            "foreignKeyConstraintsEnabled".into(),
        ));
    };
    db.numeric(e, "PRAGMA foreign_keys", i32::from(enabled), false)?;
    db.journal(e)?;
    db.checkpoint(e)?;
    db.sync(e)?;
    if !memory {
        let limit = e.sqlite_journal_size_limit()?;
        db.numeric(e, "PRAGMA journal_size_limit", limit, true)?;
        let interval = e.sqlite_wal_auto_checkpoint()?;
        db.numeric(e, "PRAGMA wal_autocheckpoint", interval, true)?;
    }
    Ok(())
}

#[cfg(test)]
pub(super) mod tests;
