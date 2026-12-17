//! SQLiteDatabase.java:680–682,828–918. Both invoke-virtual encodings
//! dispatch to the same thread-local transaction stack.
use super::*;
use crate::java::{
    bootstrap::sqlite_database::CLOSABLE,
    bytecode::{execute_static, Returned},
};

fn call(e: &mut Engine, db: u64, name: &str, range: bool) -> Result<Returned, Error> {
    let query = matches!(name, "inTransaction" | "isDbLockedByCurrentThread");
    let result = if query { "Z" } else { "V" };
    let source = bootstrap_method_source(DB, name, result, result);
    let invoke = if range { 0x0174 } else { 0x106e };
    let mut body = vec![invoke, 0, 0];
    if query {
        body.extend([0x000a, 0x000f]);
    } else {
        body.push(0x000e);
    }
    let mut method = ordinary(&format!("({DB}){result}"), 1, 1, &body);
    method.code.as_mut().unwrap().outgoing = 1;
    execute_static(
        "java/lang/Object",
        &method,
        Some(&source),
        &[Register::Reference(db)],
        Some(e),
    )
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn dex_transactions_commit_or_rollback_and_balance_references() {
    let (mut e, helper) = setup("");
    writable(&mut e, helper, false).unwrap();
    let db = cached(&e, helper);
    let refs = |e: &Engine| field(e, db, CLOSABLE, "mReferenceCount", "I");
    for range in [false, true] {
        for name in ["inTransaction", "isDbLockedByCurrentThread"] {
            assert_eq!(call(&mut e, db, name, range).unwrap(), Returned::Word(0));
        }
        assert_eq!(
            call(&mut e, db, "beginTransaction", range).unwrap(),
            Returned::Void
        );
        for name in ["inTransaction", "isDbLockedByCurrentThread"] {
            assert_eq!(call(&mut e, db, name, range).unwrap(), Returned::Word(1));
        }
        version::set(&mut e, db, if range { 31 } else { 25 }).unwrap();
        if range {
            assert_eq!(
                call(&mut e, db, "beginTransaction", range).unwrap(),
                Returned::Void
            );
        }
        assert_eq!(
            call(&mut e, db, "setTransactionSuccessful", range).unwrap(),
            Returned::Void
        );
        if range {
            assert_eq!(
                call(&mut e, db, "endTransaction", range).unwrap(),
                Returned::Void
            );
        }
        assert_eq!(
            call(&mut e, db, "endTransaction", range).unwrap(),
            Returned::Void
        );
        assert_eq!(version::get(&mut e, db).unwrap(), 25);
        assert_eq!(
            call(&mut e, db, "inTransaction", range).unwrap(),
            Returned::Word(0)
        );
        for command in ["endTransaction", "setTransactionSuccessful"] {
            let Err(Error::UncaughtJavaException { object }) = call(&mut e, db, command, range)
            else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/IllegalStateException"
            );
        }
        assert_eq!(refs(&e), Value::Int(1));
    }
    close(&mut e, db).unwrap();
    for name in [
        "inTransaction",
        "isDbLockedByCurrentThread",
        "beginTransaction",
        "endTransaction",
        "setTransactionSuccessful",
    ] {
        assert!(matches!(
            call(&mut e, db, name, false),
            Err(Error::UncaughtJavaException { .. })
        ));
        assert_eq!(refs(&e), Value::Int(0));
    }
}
