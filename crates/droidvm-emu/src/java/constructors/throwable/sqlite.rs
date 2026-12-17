//! Android 16 `android_database_SQLiteCommon.cpp`:159–221 and the matching
//! framework exception classes in the pinned profile.
mod result;
use super::{EXCEPTION, OBJECT, RUNTIME, SQL, SQLITE, SQLITE_BIND, SQLITE_CANT_OPEN, THROWABLE};
pub(crate) use result::sqlite_exception;
pub(super) const CANCELED: &str = "android/os/OperationCanceledException";

const fn child(leaf: &'static str) -> [&'static str; 7] {
    [OBJECT, THROWABLE, EXCEPTION, RUNTIME, SQL, SQLITE, leaf]
}

// The native switch selects by primary code. NOTADB shares the CORRUPT
// class. INTERRUPT is outside the database exception hierarchy.
const CLASSES: &[(u8, &[&str])] = &[
    (
        3,
        &child("android/database/sqlite/SQLiteAccessPermException"),
    ),
    (4, &child("android/database/sqlite/SQLiteAbortException")),
    (
        5,
        &child("android/database/sqlite/SQLiteDatabaseLockedException"),
    ),
    (
        6,
        &child("android/database/sqlite/SQLiteTableLockedException"),
    ),
    (
        7,
        &child("android/database/sqlite/SQLiteOutOfMemoryException"),
    ),
    (
        8,
        &child("android/database/sqlite/SQLiteReadOnlyDatabaseException"),
    ),
    (9, &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, CANCELED]),
    (10, &child("android/database/sqlite/SQLiteDiskIOException")),
    (
        11,
        &child("android/database/sqlite/SQLiteDatabaseCorruptException"),
    ),
    (13, &child("android/database/sqlite/SQLiteFullException")),
    (14, &child(SQLITE_CANT_OPEN)),
    (
        18,
        &child("android/database/sqlite/SQLiteBlobTooBigException"),
    ),
    (
        19,
        &child("android/database/sqlite/SQLiteConstraintException"),
    ),
    (
        20,
        &child("android/database/sqlite/SQLiteDatatypeMismatchException"),
    ),
    (21, &child("android/database/sqlite/SQLiteMisuseException")),
    (25, &child(SQLITE_BIND)),
    (101, &child("android/database/sqlite/SQLiteDoneException")),
];

pub(super) fn hierarchy(leaf: &str) -> Option<&'static [&'static str]> {
    CLASSES
        .iter()
        .find_map(|(_, chain)| (chain.last() == Some(&leaf)).then_some(*chain))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        java::{assignability, constructors::throwable, values::Value},
        Engine,
    };

    #[test]
    fn every_native_leaf_constructs_and_only_cancellation_bypasses_sqlite() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let message = e.new_string("guest message").unwrap();
        for &(code, chain) in CLASSES {
            let leaf = chain.last().unwrap();
            let object = throwable::from_reference(&mut e, leaf, message).unwrap();
            assert_eq!(throwable::message(&mut e, object).unwrap(), message);
            let fields = &e.java_instances.values[&object].fields;
            assert_eq!(
                fields[&(
                    THROWABLE.into(),
                    "detailMessage".into(),
                    "Ljava/lang/String;".into()
                )],
                Value::Reference(message)
            );
            assert_eq!(
                fields[&(
                    THROWABLE.into(),
                    "cause".into(),
                    "Ljava/lang/Throwable;".into()
                )],
                Value::Reference(object)
            );
            assert_eq!(
                assignability::reference(
                    &mut e,
                    object,
                    "Landroid/database/sqlite/SQLiteException;"
                )
                .unwrap(),
                code != 9
            );
            let empty = throwable::from_reference(&mut e, leaf, 0).unwrap();
            let Value::Reference(id) = e.java_instances.values[&empty].fields[&(
                THROWABLE.into(),
                "detailMessage".into(),
                "Ljava/lang/String;".into(),
            )] else {
                panic!()
            };
            if code == 9 {
                assert_eq!(
                    String::from_utf16(&crate::strings::contents(&e, id).unwrap()).unwrap(),
                    "The operation has been canceled."
                );
            } else {
                assert_eq!(id, 0);
            }
        }
    }
}
