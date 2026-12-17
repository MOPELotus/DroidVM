use super::super::{assign, pragma::tests::opened};
use super::*;
use crate::java::classes::State;

fn set_locale(e: &mut Engine, id: u64, constant: &str) {
    let config = Connection::read(e, id).unwrap().config;
    let locale = e.java_methods.classes["java/util/Locale"].fields
        [&(constant.into(), "Ljava/util/Locale;".into())]
        .clone();
    assign(
        e,
        config,
        configuration::OWNER,
        "locale",
        "Ljava/util/Locale;",
        locale,
    )
    .unwrap();
}

fn scalar(e: &mut Engine, id: u64, sql: &str) -> i64 {
    let query = literal(e, sql).unwrap();
    statement::execute_for_long(e, id, query).unwrap()
}

const GLOBAL: &str = "android/database/sqlite/SQLiteGlobal";
const TABLE: &str = "SELECT count(*) FROM sqlite_master WHERE name='android_metadata'";

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn localized_setup_is_skipped_before_reading_an_unsupported_locale() {
    let (mut e, id, ptr) = opened(":memory:", 0x10);
    set_locale(&mut e, id, "FRANCE");
    configure(&mut e, id).unwrap();
    assert_eq!(scalar(&mut e, id, TABLE), 0);
    let q: Vec<_> = "SELECT 'A' = 'a' COLLATE LOCALIZED"
        .encode_utf16()
        .collect();
    assert!(e.sqlite_prepare(ptr, &q).is_err());
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn read_only_registers_before_returning_and_checks_wipe_without_metadata() {
    let (mut e, id, _) = opened("/db/readonly.db", 1);
    set_locale(&mut e, id, "US");
    configure(&mut e, id).unwrap();
    assert_eq!(e.java_methods.classes[GLOBAL].state, State::Initialized);
    assert_eq!(
        scalar(&mut e, id, "SELECT 'Aa' = 'aA' COLLATE PHONEBOOK"),
        1
    );
    assert_eq!(scalar(&mut e, id, TABLE), 0);
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn configuration_drives_actual_transaction_bound_locale_and_reindex() {
    let (mut e, id, _) = opened(":memory:", 0);
    set_locale(&mut e, id, "ENGLISH");
    assert!(matches!(
        configure(&mut e, id),
        Err(Error::JavaLinkingUnavailable(_))
    ));
    assert_eq!(scalar(&mut e, id, TABLE), 0);
    set_locale(&mut e, id, "US");
    configure(&mut e, id).unwrap();
    let current = "SELECT count(*) FROM android_metadata WHERE locale='en_US'";
    assert_eq!(scalar(&mut e, id, current), 1);
    execute(
        &mut e,
        id,
        "CREATE INDEX by_locale ON android_metadata(locale COLLATE LOCALIZED)",
    )
    .unwrap();
    execute(&mut e, id, "INSERT INTO android_metadata VALUES('a')").unwrap();
    configure(&mut e, id).unwrap();
    assert_eq!(
        scalar(&mut e, id, "SELECT count(*) FROM android_metadata"),
        2
    );
    execute(&mut e, id, "UPDATE android_metadata SET locale='fr_FR'").unwrap();
    configure(&mut e, id).unwrap();
    assert_eq!(scalar(&mut e, id, current), 1);
    assert_eq!(
        scalar(&mut e, id, "SELECT count(*) FROM android_metadata"),
        1
    );
    assert_eq!(scalar(&mut e,id,"SELECT count(*) FROM android_metadata INDEXED BY by_locale WHERE locale='EN_us' COLLATE LOCALIZED"),1);
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn a_binding_exception_rolls_back_changes_and_keeps_the_sqlite_exception() {
    let (mut e, id, _) = opened(":memory:", 0);
    configure(&mut e, id).unwrap();
    let result = transaction(&mut e, id, |e| {
        execute(e, id, "DELETE FROM android_metadata")?;
        execute(e, id, "INSERT INTO android_metadata (locale) VALUES(?)")
    });
    let Err(Error::UncaughtJavaException { object }) = result else {
        panic!("{result:?}")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        throwable::SQLITE_BIND
    );
    let config = Connection::read(&e, id).unwrap().config;
    let locale = e.new_string("en_US").unwrap();
    assert!(
        matches!(wrap(&mut e,config,locale,object), Ok(Error::UncaughtJavaException{object:original}) if original==object)
    );
    assert_eq!(
        scalar(
            &mut e,
            id,
            "SELECT count(*) FROM android_metadata WHERE locale='en_US'"
        ),
        1
    );
    let cause = throwable::argument_with_message(&mut e, "bad locale").unwrap();
    let Error::UncaughtJavaException { object } = wrap(&mut e, config, locale, cause).unwrap()
    else {
        panic!()
    };
    let wrapper = &e.java_instances.values[&object];
    assert_eq!(wrapper.class, throwable::SQLITE);
    let field = |name: &str, ty: &str| {
        &wrapper.fields[&("java/lang/Throwable".into(), name.into(), ty.into())]
    };
    assert_eq!(
        field("cause", "Ljava/lang/Throwable;"),
        &Value::Reference(cause)
    );
    let Value::Reference(message) = field("detailMessage", "Ljava/lang/String;") else {
        panic!()
    };
    assert_eq!(
        String::from_utf16(&strings::contents(&e, *message).unwrap()).unwrap(),
        "Failed to change locale for db ':memory:' to 'en_US'."
    );
}
