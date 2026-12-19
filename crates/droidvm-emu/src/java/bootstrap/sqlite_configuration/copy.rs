//! Android 16 SQLiteDatabaseConfiguration.java:172–212.
//! A copy constructor always owns new collections, even for an empty source.
use super::{
    assign, construct, field, initialize_collections, invalid, throwable, Engine, Error, Value,
    LIST, LOCALE, MAP, OWNER, STRING,
};
use crate::java::{
    array_list,
    bootstrap::array_map,
    bytecode::{Register, Returned},
};
use droidvm_apk::dex::MemberReference;

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    let Value::Reference(r) = field(e, id, name, ty)? else {
        return Err(invalid());
    };
    Ok(r)
}

fn copy_list(e: &mut Engine, id: u64, src: u64) -> Result<(), Error> {
    let member = |name: &str, descriptor: &str| MemberReference {
        owner: LIST.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let cleared = array_list::invoke(e, OWNER, &member("clear", "()V"), id, &[], false)?;
    if !matches!(cleared, Some(Returned::Void)) {
        return Err(invalid());
    }
    let added = array_list::invoke(
        e,
        OWNER,
        &member("addAll", "(Ljava/util/Collection;)Z"),
        id,
        &[Register::Reference(src)],
        false,
    )?;
    if !matches!(added, Some(Returned::Word(0 | 1))) {
        return Err(invalid());
    }
    Ok(())
}

pub(in crate::java) fn copy(e: &mut Engine, other: u64) -> Result<u64, Error> {
    construct(e, &[OWNER], |e, id, owner| {
        initialize_collections(e, id)?;
        if other == 0 {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_with_message(e, "other must not be null.")?,
            });
        }
        // The assigned path has the same identity as the source, so
        // updateParametersFrom's path comparison always succeeds.
        for (name, ty) in [
            ("path", STRING),
            ("label", STRING),
            ("openFlags", "I"),
            ("maxSqlCacheSize", "I"),
            ("locale", LOCALE),
            ("foreignKeyConstraintsEnabled", "Z"),
        ] {
            let item = field(e, other, name, ty)?;
            assign(e, id, owner, name, ty, item)?;
        }
        for (name, ty) in [
            ("customScalarFunctions", MAP),
            ("customAggregateFunctions", MAP),
            ("perConnectionSql", LIST),
        ] {
            let src = reference(e, other, name, ty)?;
            // Only the source has completed its constructor.
            let Value::Reference(dest) =
                e.java_instances.values[&id].fields[&(OWNER.into(), name.into(), ty.into())]
            else {
                return Err(invalid());
            };
            if ty == MAP {
                array_map::copy_into_fresh(e, dest, src)?;
            } else {
                copy_list(e, dest, src)?;
            }
        }
        for (name, ty) in [
            ("lookasideSlotSize", "I"),
            ("lookasideSlotCount", "I"),
            ("idleConnectionTimeoutMs", "J"),
            ("journalMode", STRING),
            ("syncMode", STRING),
        ] {
            let item = field(e, other, name, ty)?;
            assign(e, id, owner, name, ty, item)?;
        }
        // shouldTruncateWalFile is recomputed by resolveJournalMode.
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::super::tests::engine;
    use super::*;
    fn mod_count(e: &Engine, id: u64) -> Value {
        e.java_instances.values[&id].fields[&(
            "java/util/AbstractList".into(),
            "modCount".into(),
            "I".into(),
        )]
            .clone()
    }
    #[test]
    fn copy_retains_elements_but_allocates_distinct_collection_storage() {
        let mut e = engine();
        let path = e.new_string("x@y.db").unwrap();
        let source = e.new_sqlite_configuration(path, 0x1234).unwrap();
        let item = e.new_string("value").unwrap();
        let key = e.new_string("key").unwrap();
        let wal = e.new_string("WAL").unwrap();
        assign(
            &mut e,
            source,
            OWNER,
            "journalMode",
            STRING,
            Value::Reference(wal),
        )
        .unwrap();
        assign(
            &mut e,
            source,
            OWNER,
            "shouldTruncateWalFile",
            "Z",
            Value::Boolean(true),
        )
        .unwrap();
        assign(
            &mut e,
            source,
            OWNER,
            "idleConnectionTimeoutMs",
            "J",
            Value::Long(1000),
        )
        .unwrap();
        let original = reference(&e, source, "customScalarFunctions", MAP).unwrap();
        array_map::first_string_entry(&mut e, original, key, item).unwrap();
        let list = reference(&e, source, "perConnectionSql", LIST).unwrap();
        array_list::append(&mut e, list, item).unwrap();
        let other = copy(&mut e, source).unwrap();
        for (name, ty) in [
            ("path", STRING),
            ("label", STRING),
            ("journalMode", STRING),
            ("locale", LOCALE),
            ("openFlags", "I"),
            ("idleConnectionTimeoutMs", "J"),
        ] {
            assert_eq!(
                field(&e, other, name, ty).unwrap(),
                field(&e, source, name, ty).unwrap()
            );
        }
        assert_eq!(
            field(&e, other, "shouldTruncateWalFile", "Z").unwrap(),
            Value::Boolean(false)
        );
        let clone = reference(&e, other, "customScalarFunctions", MAP).unwrap();
        assert_ne!(clone, original);
        assert_eq!(array_map::key_at(&e, clone, 0).unwrap(), key);
        let entries = |map| {
            e.java_instances.values[&map].fields[&(
                "android/util/ArrayMap".into(),
                "mArray".into(),
                "[Ljava/lang/Object;".into(),
            )]
                .clone()
        };
        assert_ne!(entries(clone), entries(original));
        let Value::Reference(data) = entries(clone) else {
            panic!()
        };
        assert_eq!(
            crate::java::arrays::get_reference(&e, data, 1).unwrap(),
            item
        );
        assert_eq!(crate::java::arrays::length(&e, data).unwrap(), 2);
        let copied = reference(&e, other, "perConnectionSql", LIST).unwrap();
        assert_ne!(copied, list);
        assert_eq!(mod_count(&e, copied), Value::Int(2));
        array_list::append(&mut e, list, key).unwrap();
        assert_eq!(array_list::contents(&e, copied).unwrap(), [item]);
    }
    #[test]
    fn copy_empty_configuration_and_reject_null_or_wrong_source() {
        let mut e = engine();
        let path = e.new_string(":memory:").unwrap();
        let source = e.new_sqlite_configuration(path, 0).unwrap();
        let other = e.copy_sqlite_configuration(source).unwrap();
        assert!(e.sqlite_is_in_memory(other).unwrap());
        let copied = reference(&e, other, "perConnectionSql", LIST).unwrap();
        assert_eq!(mod_count(&e, copied), Value::Int(2));
        assert!(e.copy_sqlite_configuration(path).is_err());
        let Err(Error::UncaughtJavaException { object }) = e.copy_sqlite_configuration(0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalArgumentException"
        );
    }
}
