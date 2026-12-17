//! Android 16 SQLiteConnection.java:475–525,556–559.
use super::{
    configuration, number,
    pragma::{literal, Connection},
    statement, text, Engine, Error, Value,
};
use crate::java::{assignability, classes, constructors::throwable, instances::Construction};
use crate::strings;

// Locale.java:1689–1720. Reject unverified ICU locales, including any
// script, variant or extensions. The connection owns its own configuration.
fn locale_name(e: &Engine, config: u64) -> Result<String, Error> {
    let Value::Reference(locale) = configuration::field(e, config, "locale", "Ljava/util/Locale;")?
    else {
        return Err(Error::InvalidJavaField("locale".into()));
    };
    let reference = |id, owner: &str, name: &str, ty: &str| match e
        .java_instances
        .values
        .get(&id)
        .filter(|o| o.class == owner && o.construction == Construction::Complete)
        .and_then(|o| o.fields.get(&(owner.into(), name.into(), ty.into())))
    {
        Some(Value::Reference(value)) => Ok(*value),
        _ => Err(Error::InvalidJavaField(format!("{owner}.{name}"))),
    };
    let base = reference(
        locale,
        "java/util/Locale",
        "baseLocale",
        "Lsun/util/locale/BaseLocale;",
    )?;
    let extensions = reference(
        locale,
        "java/util/Locale",
        "localeExtensions",
        "Lsun/util/locale/LocaleExtensions;",
    )?;
    let part = |key: &str| {
        let id = reference(
            base,
            "sun/util/locale/BaseLocale",
            key,
            "Ljava/lang/String;",
        )?;
        String::from_utf16(&strings::contents(e, id)?)
            .map_err(|_| Error::InvalidJavaString(key.into()))
    };
    let language = part("language")?;
    let region = part("region")?;
    if language != "en"
        || region != "US"
        || extensions != 0
        || !part("script")?.is_empty()
        || !part("variant")?.is_empty()
    {
        return Err(Error::JavaLinkingUnavailable(
            "SQLite localized collators require en_US".into(),
        ));
    }
    Ok(format!("{language}_{region}"))
}

pub(super) fn configure(e: &mut Engine, id: u64) -> Result<(), Error> {
    let db = Connection::read(e, id)?;
    // SQLiteDatabase.java:264 NO_LOCALIZED_COLLATORS
    if number(e, db.config, "openFlags")? & 0x10 != 0 {
        return Ok(());
    }
    let name = locale_name(e, db.config)?;
    let locale = e.new_string(&name)?;
    let rc = e.register_sqlite_localized_collators(db.ptr, &name)?;
    if rc != 0 {
        return Err(Error::JavaLinkingUnavailable(format!(
            "SQLite nativeRegisterLocalizedCollators returned {rc}"
        )));
    }
    if !configuration::is_in_memory(e, db.config)? {
        // SQLiteGlobal.java:178–180 checkDbWipe() returns false.
        classes::initialize_engine(e, "android/database/sqlite/SQLiteGlobal", e.current_tid)?;
    }
    if db.read_only {
        return Ok(());
    }
    match metadata(e, id, locale) {
        Err(Error::UncaughtJavaException { object }) => Err(wrap(e, db.config, locale, object)?),
        result => result,
    }
}

fn execute(e: &mut Engine, id: u64, sql: &str) -> Result<(), Error> {
    let statement = literal(e, sql)?;
    statement::execute(e, id, statement)
}

fn metadata(e: &mut Engine, id: u64, locale: u64) -> Result<(), Error> {
    execute(
        e,
        id,
        "CREATE TABLE IF NOT EXISTS android_metadata (locale TEXT)",
    )?;
    let query = literal(
        e,
        "SELECT locale FROM android_metadata UNION SELECT NULL ORDER BY locale DESC LIMIT 1",
    )?;
    let previous = statement::execute_for_string(e, id, query)?;
    if previous != 0 && strings::contents(e, previous)? == strings::contents(e, locale)? {
        return Ok(());
    }
    transaction(e, id, |e| {
        execute(e, id, "DELETE FROM android_metadata")?;
        let insert = literal(e, "INSERT INTO android_metadata (locale) VALUES(?)")?;
        statement::execute_with_string(e, id, insert, locale)?;
        execute(e, id, "REINDEX LOCALIZED")
    })
}

fn transaction(
    e: &mut Engine,
    id: u64,
    change: impl FnOnce(&mut Engine) -> Result<(), Error>,
) -> Result<(), Error> {
    execute(e, id, "BEGIN")?;
    let result = change(e);
    // Only guest returns and Java throws reach the Java finally block.
    match result {
        Ok(()) => execute(e, id, "COMMIT"),
        Err(err @ Error::UncaughtJavaException { .. }) => {
            execute(e, id, "ROLLBACK")?;
            Err(err)
        }
        Err(err) => Err(err),
    }
}

fn wrap(e: &mut Engine, config: u64, locale: u64, object: u64) -> Result<Error, Error> {
    if assignability::reference(e, object, "Landroid/database/sqlite/SQLiteException;")?
        || !assignability::reference(e, object, "Ljava/lang/RuntimeException;")?
    {
        return Ok(Error::UncaughtJavaException { object });
    }
    let mut msg: Vec<_> = "Failed to change locale for db '".encode_utf16().collect();
    msg.extend_from_slice(&strings::contents(e, text(e, config, "label")?)?);
    msg.extend("' to '".encode_utf16());
    msg.extend_from_slice(&strings::contents(e, locale)?);
    msg.extend("'.".encode_utf16());
    let message = e.new_utf16_string(&msg)?;
    Ok(Error::UncaughtJavaException {
        object: throwable::sqlite_with_cause(e, throwable::SQLITE, message, object)?,
    })
}

#[cfg(test)]
mod tests;
