//! Android 16 SQLiteCompatibilityWalFlags.java:38–50,56–143.
//! The class initializer sets the truncate sentinel. The first non-reentrant
//! read consults the guest's global setting and publishes the process cache.
mod flags;
use super::{class_value::store, log, process_name};
use crate::java::{
    classes,
    fields::{self, Operand},
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "android/database/sqlite/SQLiteCompatibilityWalFlags";
const INIT: &str = "sInitialized";
const CALLING: &str = "sCallingGlobalSettings";
const LEGACY: &str = "sLegacyCompatibilityWalEnabled";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    store(e, OWNER, "sTruncateSize", "J", Operand::Wide(u64::MAX))
}

fn read(e: &mut Engine, name: &str, ty: &str, kind: u8) -> Result<Operand, Error> {
    let member = MemberReference {
        owner: format!("L{OWNER};"),
        name: name.into(),
        descriptor: ty.into(),
    };
    fields::read(e, OWNER, &member, kind)
}

fn flag(e: &mut Engine, name: &str) -> Result<bool, Error> {
    match read(e, name, "Z", 3)? {
        Operand::Word(word) => Ok(word != 0),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

fn set(e: &mut Engine, name: &str, value: bool) -> Result<(), Error> {
    store(e, OWNER, name, "Z", Operand::Word(u32::from(value)))
}

fn write_log(
    e: &mut Engine,
    level: &str,
    message: &str,
    exception: Option<u64>,
) -> Result<(), Error> {
    classes::initialize_engine(e, "android/util/Log", e.current_tid)?;
    let tag = e.intern_utf16_string(
        &"SQLiteCompatibilityWalFlags"
            .encode_utf16()
            .collect::<Vec<_>>(),
    )?;
    let text = e.new_string(message)?;
    log::invoke(e, level, tag, text, exception).map(|_| ())
}

// Settings.java:18658–18676,19320–19321. Only this global key is bound.
// An unavailable backend is not the null value of an absent setting.
fn read_global(e: &mut Engine, app: u64) -> Result<u64, Error> {
    if e.application_content_resolver(app)? == 0 {
        return Err(Error::InvalidJavaObject(
            "missing application ContentResolver".into(),
        ));
    }
    e.java_methods.sqlite_wal_setting.ok_or_else(|| {
        Error::JavaLinkingUnavailable(
            "unbound Settings.Global.sqlite_compatibility_wal_flags".into(),
        )
    })
}

fn init_if_needed(e: &mut Engine) -> Result<(), Error> {
    if flag(e, INIT)? || flag(e, CALLING)? {
        return Ok(());
    }
    let app = process_name::current_application(e)?;
    let flags = if app == 0 {
        write_log(
            e,
            "w",
            concat!(
                "Cannot read global setting sqlite_compatibility_wal_flags",
                " - Application state not available"
            ),
            None,
        )?;
        0
    } else {
        set(e, CALLING, true)?;
        let result = read_global(e, app);
        set(e, CALLING, false)?;
        result?
    };
    classes::initialize_engine(e, "android/text/TextUtils", e.current_tid)?;
    if flags != 0 && !strings::contents(e, flags)?.is_empty() {
        let input = String::from_utf16(&strings::contents(e, flags)?)
            .map_err(|_| Error::InvalidJavaObject("invalid UTF-16 WAL flags".into()))?;
        flags::apply(e, &input)?;
    }
    set(e, INIT, true)
}

impl Engine {
    /// Bind the guest's global SQLite WAL flags once. Passing `None` explicitly
    /// declares the setting absent. Omitting this call leaves the input unbound.
    pub fn configure_sqlite_compatibility_wal_flags(
        &mut self,
        value: Option<&str>,
    ) -> Result<(), Error> {
        if self.java_methods.sqlite_wal_setting.is_some()
            || (self.java_methods.classes[OWNER].state == classes::State::Initialized
                && (flag(self, INIT)? || flag(self, CALLING)?))
        {
            return Err(Error::DeviceProfile(
                "SQLite WAL setting already bound or in use".into(),
            ));
        }
        self.java_methods.sqlite_wal_setting =
            Some(value.map(|v| self.new_string(v)).transpose()?.unwrap_or(0));
        Ok(())
    }
    /// Read the process-wide compatibility flag used by `SQLiteDatabase`.
    pub fn sqlite_legacy_compatibility_wal_enabled(&mut self) -> Result<bool, Error> {
        init_if_needed(self)?;
        flag(self, LEGACY)
    }

    /// Read the compatibility sync mode, rejecting explicit WAL use as in
    /// `SQLiteCompatibilityWalFlags.java:65–76`.
    pub fn sqlite_compatibility_wal_sync_mode(&mut self) -> Result<u64, Error> {
        use crate::java::constructors::throwable;
        if !self.sqlite_legacy_compatibility_wal_enabled()? {
            let object = throwable::construct_native(
                self,
                throwable::ILLEGAL_STATE,
                throwable::Message::Text("isLegacyCompatibilityWalEnabled() == false"),
            )?;
            return Err(Error::UncaughtJavaException { object });
        }
        match read(self, "sWALSyncMode", "Ljava/lang/String;", 2)? {
            Operand::Reference(id) => Ok(id),
            _ => Err(Error::InvalidJavaField("sWALSyncMode".into())),
        }
    }

    /// Return the signed truncation override, including the unset sentinel.
    pub fn sqlite_compatibility_wal_truncate_size(&mut self) -> Result<i64, Error> {
        init_if_needed(self)?;
        match read(self, "sTruncateSize", "J", 1)? {
            Operand::Wide(value) => Ok(value as i64),
            _ => Err(Error::InvalidJavaField("sTruncateSize".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::values::Value;
    fn supply_default(e: &mut Engine) -> u64 {
        let global = "android/database/sqlite/SQLiteGlobal";
        classes::initialize_engine(e, global, 1).unwrap();
        let default = e.new_string("FULL").unwrap();
        store(
            e,
            global,
            "sDefaultSyncMode",
            "Ljava/lang/String;",
            Operand::Reference(default),
        )
        .unwrap();
        default
    }
    #[test]
    fn explicit_sync_still_requires_global_default_before_publishing() {
        let mut e = published();
        e.configure_sqlite_compatibility_wal_flags(Some(
            "legacy_compatibility_wal_enabled=TRue,wal_syncmode=OFF,truncate_size=１２",
        ))
        .unwrap();
        assert!(e.sqlite_legacy_compatibility_wal_enabled().is_err());
        assert!(flag(&mut e, LEGACY).unwrap());
        assert!(!flag(&mut e, INIT).unwrap());
        supply_default(&mut e);
        assert!(e.sqlite_legacy_compatibility_wal_enabled().unwrap());
        let mode = e.sqlite_compatibility_wal_sync_mode().unwrap();
        assert!(strings::contents(&e, mode)
            .unwrap()
            .iter()
            .copied()
            .eq("OFF".encode_utf16()));
        assert_eq!(e.sqlite_compatibility_wal_truncate_size().unwrap(), 12);
        assert_eq!(e.main_log.records().back().unwrap(),b"\x04SQLiteCompatibilityWalFlags\0Read compatibility WAL flags: legacy_compatibility_wal_enabled=true, wal_syncmode=OFF\0");
    }
    #[test]
    fn omitted_sync_retains_global_string_handle() {
        let mut e = published();
        let default = supply_default(&mut e);
        e.configure_sqlite_compatibility_wal_flags(Some(
            "legacy_compatibility_wal_enabled=true,truncate_size=-12",
        ))
        .unwrap();
        assert_eq!(e.sqlite_compatibility_wal_sync_mode().unwrap(), default);
        assert_eq!(e.sqlite_compatibility_wal_truncate_size().unwrap(), -12);
    }
    fn published() -> Engine {
        let (mut e, at, _, pkg, ctx, app) = process_name::bound_context();
        e.attach_application_context(app, ctx).unwrap();
        e.publish_primary_application(at, pkg, ctx, app).unwrap();
        e
    }
    #[test]
    fn missing_input_does_not_initialize_and_an_explicit_absence_is_cached() {
        let mut e = published();
        assert!(
            matches!(e.sqlite_legacy_compatibility_wal_enabled(),Err(Error::JavaLinkingUnavailable(message)) if message.contains("unbound Settings.Global"))
        );
        assert!(!flag(&mut e, CALLING).unwrap());
        assert!(!flag(&mut e, INIT).unwrap());
        e.configure_sqlite_compatibility_wal_flags(None).unwrap();
        assert!(!e.sqlite_legacy_compatibility_wal_enabled().unwrap());
        assert!(flag(&mut e, INIT).unwrap());
        assert!(e
            .configure_sqlite_compatibility_wal_flags(Some(""))
            .is_err());
        e.java_methods.sqlite_wal_setting = None;
        assert!(!e.sqlite_legacy_compatibility_wal_enabled().unwrap());
        let fields = &e.java_methods.classes[OWNER].fields;
        assert_eq!(
            fields[&("sTruncateSize".into(), "J".into())],
            Value::Long(-1)
        );
        assert_eq!(
            fields[&("sWALSyncMode".into(), "Ljava/lang/String;".into())],
            Value::Reference(0)
        );
    }
    #[test]
    fn malformed_flags_log_the_android_argument_exception_and_cache_defaults() {
        let mut e = published();
        e.configure_sqlite_compatibility_wal_flags(Some(
            "legacy_compatibility_wal_enabled=true,bad",
        ))
        .unwrap();
        assert!(!e.sqlite_legacy_compatibility_wal_enabled().unwrap());
        let records = e.main_log.records();
        let message = String::from_utf8_lossy(records.back().unwrap());
        assert!(message
            .contains("Setting has invalid format: legacy_compatibility_wal_enabled=true,bad"));
        assert!(message.contains("java.lang.IllegalArgumentException: 'bad' in 'legacy_compatibility_wal_enabled=true,bad' is not a valid key-value pair"));
        let count = records.len();
        assert!(!e.sqlite_legacy_compatibility_wal_enabled().unwrap());
        assert_eq!(e.main_log.records().len(), count);
    }
    #[test]
    fn recursive_query_skips_the_settings_read_then_empty_text_initializes() {
        let mut e = published();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        set(&mut e, CALLING, true).unwrap();
        assert!(!e.sqlite_legacy_compatibility_wal_enabled().unwrap());
        assert!(!flag(&mut e, INIT).unwrap());
        assert!(flag(&mut e, CALLING).unwrap());
        set(&mut e, CALLING, false).unwrap();
        e.configure_sqlite_compatibility_wal_flags(Some(""))
            .unwrap();
        assert!(!e.sqlite_legacy_compatibility_wal_enabled().unwrap());
        assert!(flag(&mut e, INIT).unwrap());
    }
    #[test]
    fn explicit_wal_must_not_consume_the_compatibility_mode() {
        let mut e = published();
        e.configure_sqlite_compatibility_wal_flags(None).unwrap();
        assert_eq!(e.sqlite_compatibility_wal_truncate_size().unwrap(), -1);
        let Err(Error::UncaughtJavaException { object }) = e.sqlite_compatibility_wal_sync_mode()
        else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalStateException"
        );
        let msg = crate::java::constructors::throwable::message(&mut e, object).unwrap();
        assert!(strings::contents(&e, msg)
            .unwrap()
            .iter()
            .copied()
            .eq("isLegacyCompatibilityWalEnabled() == false".encode_utf16()));
        assert_eq!(crate::jni::pending(&e), None);
    }

    #[test]
    fn early_query_logs_once_and_keeps_the_default_after_publication() {
        let (mut e, at, _, pkg, ctx, app) = process_name::bound_context();
        assert!(!e.sqlite_legacy_compatibility_wal_enabled().unwrap());
        assert_eq!(e.main_log.records().back().unwrap(),b"\x05SQLiteCompatibilityWalFlags\0Cannot read global setting sqlite_compatibility_wal_flags - Application state not available\0");
        let records = e.main_log.records().len();
        e.attach_application_context(app, ctx).unwrap();
        e.publish_primary_application(at, pkg, ctx, app).unwrap();
        assert!(!e.sqlite_legacy_compatibility_wal_enabled().unwrap());
        assert_eq!(e.main_log.records().len(), records);
        assert!(e.configure_sqlite_compatibility_wal_flags(None).is_err());
    }
}
