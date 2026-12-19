use super::super::{invoke, Register, Returned};
use super::*;
use crate::java::instances::{self, Construction};
use droidvm_apk::dex::MemberReference;

fn fixture(names: &[&str]) -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let id = instances::allocate(&mut e, CURSOR, &format!("L{CURSOR};")).unwrap();
    let columns = arrays::allocate(&mut e, CURSOR, STRINGS, names.len() as i32).unwrap();
    for (i, s) in names.iter().enumerate() {
        let key = e.new_string(s).unwrap();
        arrays::put_reference(&mut e, columns, i as i32, key).unwrap();
    }
    assign(
        &mut e,
        id,
        CURSOR,
        "mColumns",
        STRINGS,
        Value::Reference(columns),
    )
    .unwrap();
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    (e, id, columns)
}

fn call(
    e: &mut Engine,
    id: u64,
    method: &str,
    arg: Register,
    opcode: u8,
) -> Result<Returned, Error> {
    let owner = if matches!(opcode, 0x72 | 0x78) {
        "Landroid/database/Cursor;"
    } else {
        "Landroid/database/sqlite/SQLiteCursor;"
    };
    let descriptor = if method == "getColumnName" {
        "(I)Ljava/lang/String;"
    } else {
        "(Ljava/lang/String;)I"
    };
    let target = MemberReference {
        owner: owner.into(),
        name: method.into(),
        descriptor: descriptor.into(),
    };
    Ok(invoke(e, CURSOR, &target, id, &[arg], opcode)?.unwrap())
}

fn exception(e: &mut Engine, err: &Error, owner: &str) -> String {
    let Error::UncaughtJavaException { object } = err else {
        panic!("{err:?}")
    };
    assert_eq!(e.java_instances.values[object].class, owner);
    let text = throwable::message(e, *object).unwrap();
    String::from_utf16(&strings::contents(e, text).unwrap()).unwrap()
}

#[test]
fn exact_keys_last_duplicate_and_map_identity_survive_array_changes() {
    let (mut e, id, columns) = fixture(&["aa", "Aa", "aa", "BB"]);
    assert_eq!(mv::reference(&e, id, CURSOR, CACHE, TYPE).unwrap(), 0);
    for (i, opcode) in [0x6e, 0x74, 0x72, 0x78].into_iter().enumerate() {
        let arg = Register::Word(i as u32);
        assert_eq!(
            call(&mut e, id, "getColumnName", arg, opcode).unwrap(),
            Returned::Reference(arrays::get_reference(&e, columns, i as i32).unwrap())
        );
        for (s, n) in [("aa", 2), ("Aa", 1), ("BB", 3), ("AA", -1)] {
            let arg = Register::Reference(e.new_string(s).unwrap());
            assert_eq!(
                call(&mut e, id, "getColumnIndex", arg, opcode).unwrap(),
                Returned::Word(n as u32)
            );
        }
    }
    let map = mv::reference(&e, id, CURSOR, CACHE, TYPE).unwrap();
    assert_ne!(map, 0);
    assert_eq!(hash_map::integer(&e, map, MAP, "size").unwrap(), 3);
    assert_eq!(hash_map::integer(&e, map, MAP, "threshold").unwrap(), 4);
    let updated = e.new_string("updated").unwrap();
    arrays::put_reference(&mut e, columns, 1, updated).unwrap();
    assert_eq!(index(&mut e, id, updated, false).unwrap(), -1);
    let old = e.new_string("Aa").unwrap();
    assert_eq!(index(&mut e, id, old, true).unwrap(), 1);
    assert_eq!(mv::reference(&e, id, CURSOR, CACHE, TYPE).unwrap(), map);
}

#[test]
fn qualified_name_logs_exception_then_matches_after_last_dot() {
    let (mut e, id, _) = fixture(&["id"]);
    let arg = Register::Reference(e.new_string("db.table.id").unwrap());
    assert_eq!(
        call(&mut e, id, "getColumnIndexOrThrow", arg, 0x72).unwrap(),
        Returned::Word(0)
    );
    let map = mv::reference(&e, id, CURSOR, CACHE, TYPE).unwrap();
    assert_eq!(hash_map::integer(&e, map, MAP, "threshold").unwrap(), 1);
    let records = e.main_log.records();
    assert!(records.iter().any(|r|r.starts_with(b"\x06SQLiteCursor\0requesting column name with table name -- db.table.id\njava.lang.Exception\n")));
}

#[test]
fn missing_name_null_input_and_array_index_have_distinct_exceptions() {
    let (mut e, id, _) = fixture(&["id", "漢字"]);
    let err = call(&mut e, id, "getColumnIndex", Register::Word(0), 0x78).unwrap_err();
    assert!(exception(&mut e, &err, "java/lang/NullPointerException").contains("lastIndexOf"));
    assert_ne!(mv::reference(&e, id, CURSOR, CACHE, TYPE).unwrap(), 0);
    let arg = Register::Reference(e.new_string("db.missing").unwrap());
    let err = call(&mut e, id, "getColumnIndexOrThrow", arg, 0x6e).unwrap_err();
    assert_eq!(
        exception(&mut e, &err, "java/lang/IllegalArgumentException"),
        "column 'db.missing' does not exist. Available columns: [id, 漢字]"
    );
    for n in [-1, 2] {
        let err = call(&mut e, id, "getColumnName", Register::Word(n as u32), 0x78).unwrap_err();
        assert_eq!(
            exception(&mut e, &err, "java/lang/ArrayIndexOutOfBoundsException"),
            format!("length=2; index={n}")
        );
    }
}
