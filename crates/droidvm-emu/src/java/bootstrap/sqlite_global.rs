//! Android 16 SQLiteGlobal.java:39–55,87–175.
mod page_size;
use super::{class_value::store, new_default};
use crate::java::{
    classes,
    fields::{self, Operand},
};
use crate::{Engine, Error};
use droidvm_apk::{
    dex::MemberReference,
    resources::{DefaultValue, Directory},
};

const OWNER: &str = "android/database/sqlite/SQLiteGlobal";
const OBJECT: &str = "Ljava/lang/Object;";
const STRING: &str = "Ljava/lang/String;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let lock = new_default(e, OWNER, OBJECT)?;
    store(e, OWNER, "sLock", OBJECT, Operand::Reference(lock))
}

// SQLite defaults in android-36/android.jar are unqualified simple values.
// Check the internal ID against the table before using its pool index or bits.
pub(super) fn resource(
    table: &Directory,
    id: u32,
    key: &str,
    ty: &str,
    kind: u8,
) -> Result<u32, Error> {
    if let Some(entry) = table.entry(id) {
        if let Some(DefaultValue::Simple { kind: actual, data }) = entry.default {
            if actual == kind
                && entry.type_name == ty
                && entry.key == key
                && entry.spec_flags.trailing_zeros() >= 30
            {
                return Ok(data);
            }
        }
    }
    Err(Error::JavaLinkingUnavailable(format!(
        "SQLiteGlobal: unsupported framework {ty}/{key}"
    )))
}

impl Engine {
    fn sqlite_mode(
        &mut self,
        id: u32,
        key: &str,
        property: &str,
        sync: bool,
    ) -> Result<u64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        if sync {
            let target = MemberReference {
                owner: format!("L{OWNER};"),
                name: "sDefaultSyncMode".into(),
                descriptor: STRING.into(),
            };
            let Operand::Reference(value) = fields::read(self, OWNER, &target, 2)? else {
                return Err(Error::InvalidJavaMethod(
                    "SQLiteGlobal.sDefaultSyncMode".into(),
                ));
            };
            if value != 0 {
                return Ok(value);
            }
        }
        // Java evaluates getString even when the property is set.
        let loader = self.active_apk_loader()?;
        let table = self.framework_resources(loader)?;
        let index = resource(&table.directory, id, key, "string", 3)?;
        let text = table
            .directory
            .plain_string(index)
            .map_err(|err| Error::DeviceProfile(err.to_string()))?;
        let default = self.resource_pool_string(loader, 1, index, text)?;
        match self.properties.text(property).map(str::to_owned) {
            Some(value) => self.new_string(&value),
            None => Ok(default),
        }
    }
    fn sqlite_integer(&mut self, id: u32, key: &str, property: &str) -> Result<i32, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let table = self.framework_resources(self.active_apk_loader()?)?;
        let default = resource(&table.directory, id, key, "integer", 0x10)? as i32;
        Ok(self
            .properties
            .text(property)
            .and_then(crate::java::bytecode::system_properties::integer)
            .unwrap_or(default))
    }
    pub fn sqlite_wal_sync_mode(&mut self) -> Result<u64, Error> {
        self.sqlite_mode(
            0x0104_0340,
            "db_wal_sync_mode",
            "debug.sqlite.wal.syncmode",
            true,
        )
    }
    pub fn sqlite_default_sync_mode(&mut self) -> Result<u64, Error> {
        self.sqlite_mode(
            0x0104_033f,
            "db_default_sync_mode",
            "debug.sqlite.syncmode",
            true,
        )
    }
    pub fn sqlite_default_journal_mode(&mut self) -> Result<u64, Error> {
        self.sqlite_mode(
            0x0104_033e,
            "db_default_journal_mode",
            "debug.sqlite.journalmode",
            false,
        )
    }
    pub fn sqlite_wal_connection_pool_size(&mut self) -> Result<i32, Error> {
        self.sqlite_integer(
            0x010e_0169,
            "db_connection_pool_size",
            "debug.sqlite.wal.poolsize",
        )
        .map(|n| n.max(2))
    }
    pub fn sqlite_journal_size_limit(&mut self) -> Result<i32, Error> {
        self.sqlite_integer(
            0x010e_016b,
            "db_journal_size_limit",
            "debug.sqlite.journalsizelimit",
        )
    }
    pub fn sqlite_wal_auto_checkpoint(&mut self) -> Result<i32, Error> {
        self.sqlite_integer(
            0x010e_016c,
            "db_wal_autocheckpoint",
            "debug.sqlite.wal.autocheckpoint",
        )
        .map(|n| n.max(1))
    }
    pub fn sqlite_wal_truncate_size(&mut self) -> Result<i64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let setting = self.sqlite_compatibility_wal_truncate_size()?;
        if setting >= 0 {
            return Ok(setting);
        }
        self.sqlite_integer(
            0x010e_016d,
            "db_wal_truncate_size",
            "debug.sqlite.wal.truncatesize",
        )
        .map(i64::from)
    }
    pub fn sqlite_idle_connection_timeout(&mut self) -> Result<i32, Error> {
        self.sqlite_integer(
            0x010e_016a,
            "db_default_idle_connection_timeout",
            "debug.sqlite.idle_connection_timeout",
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{dex_file, values::Value};
    #[test]
    fn truncate_setting_including_zero_bypasses_resources_and_properties() {
        for expected in [0, 12] {
            let (mut e, at, _, pkg, ctx, app) =
                crate::java::bootstrap::process_name::bound_context();
            e.attach_application_context(app, ctx).unwrap();
            e.publish_primary_application(at, pkg, ctx, app).unwrap();
            assert!(e.sqlite_wal_truncate_size().is_err());
            let value = e.new_string("FULL").unwrap();
            store(
                &mut e,
                OWNER,
                "sDefaultSyncMode",
                STRING,
                Operand::Reference(value),
            )
            .unwrap();
            e.configure_sqlite_compatibility_wal_flags(Some(&format!("truncate_size={expected}")))
                .unwrap();
            e.properties
                .test_property("debug.sqlite.wal.truncatesize", "99")
                .unwrap();
            assert_eq!(e.sqlite_wal_truncate_size().unwrap(), expected);
        }
    }
    #[test]
    fn sync_override_skips_resources_without_affecting_journal() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.properties
            .test_property("debug.sqlite.wal.syncmode", "OFF")
            .unwrap();
        assert!(e.sqlite_wal_sync_mode().is_err());
        let Value::Reference(lock) =
            e.java_methods.classes[OWNER].fields[&("sLock".into(), OBJECT.into())]
        else {
            panic!()
        };
        assert_ne!(lock, 0);
        let value = e.new_string("FULL").unwrap();
        store(
            &mut e,
            OWNER,
            "sDefaultSyncMode",
            STRING,
            Operand::Reference(value),
        )
        .unwrap();
        assert_eq!(e.sqlite_wal_sync_mode().unwrap(), value);
        assert_eq!(e.sqlite_default_sync_mode().unwrap(), value);
        assert!(e.sqlite_default_journal_mode().is_err());
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&("sLock".into(), OBJECT.into())],
            Value::Reference(lock)
        );
    }
    #[test]
    #[ignore = "requires Android 36 resources.arsc"]
    fn framework_defaults_and_properties() {
        let mut e = dex_file::loader_fixture();
        e.configure_debug_store_enabled(false).unwrap();
        e.configure_hardware_timeout(None).unwrap();
        let (loader, dex) = e
            .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
            .unwrap();
        e.bind_apk_class_loader(loader, dex).unwrap();
        assert!(e.sqlite_default_sync_mode().is_err());
        let path = std::env::var_os("DROIDVM_TEST_SDK36_ARSC").unwrap_or_else(|| {
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../target/android36-public-resources.arsc"
            )
            .into()
        });
        e.install_framework_resources(loader, &std::fs::read(path).unwrap())
            .unwrap();
        for (id, text) in [
            (e.sqlite_default_journal_mode().unwrap(), "TRUNCATE"),
            (e.sqlite_default_sync_mode().unwrap(), "FULL"),
            (e.sqlite_wal_sync_mode().unwrap(), "NORMAL"),
        ] {
            assert_eq!(
                &*crate::strings::contents(&e, id).unwrap(),
                text.encode_utf16().collect::<Vec<_>>()
            );
        }
        let normal = e.sqlite_wal_sync_mode().unwrap();
        assert_eq!(e.sqlite_wal_sync_mode().unwrap(), normal);
        assert_eq!(e.sqlite_idle_connection_timeout().unwrap(), 30000);
        assert_eq!(e.sqlite_journal_size_limit().unwrap(), 524_288);
        assert_eq!(e.sqlite_wal_auto_checkpoint().unwrap(), 100);
        assert_eq!(e.sqlite_wal_truncate_size().unwrap(), 1_048_576);
        e.properties
            .test_property("debug.sqlite.journalsizelimit", "-1")
            .unwrap();
        e.properties
            .test_property("debug.sqlite.wal.autocheckpoint", "0")
            .unwrap();
        e.properties
            .test_property("debug.sqlite.wal.truncatesize", "-3")
            .unwrap();
        assert_eq!(e.sqlite_journal_size_limit().unwrap(), -1);
        assert_eq!(e.sqlite_wal_auto_checkpoint().unwrap(), 1);
        assert_eq!(e.sqlite_wal_truncate_size().unwrap(), -3);
        for (v, n) in [("bad", 4), ("1", 2), ("-7", 2), ("6", 6), ("0x10", 16)] {
            e.properties
                .test_property("debug.sqlite.wal.poolsize", v)
                .unwrap();
            assert_eq!(e.sqlite_wal_connection_pool_size().unwrap(), n);
        }
        e.properties
            .test_property("debug.sqlite.wal.syncmode", "OFF")
            .unwrap();
        let id = e.sqlite_wal_sync_mode().unwrap();
        assert_eq!(&*crate::strings::contents(&e, id).unwrap(), [79, 70, 70]);
    }
}
