//! Android 16 Message.java:178–315. DEX and JNI use the same factories.
use super::{
    assign, assignability, instances, obtain, Engine, Error, Value, EMPTY, HANDLER, OBJECT, OWNER,
    WITH_OBJECT,
};
use crate::java::{bootstrap::bundle, bytecode::Register, constructors::throwable};

const COPY: &str = "(Landroid/os/Message;)Landroid/os/Message;";
const TARGET: &str = "(Landroid/os/Handler;)Landroid/os/Message;";
const CALLBACK: &str = "(Landroid/os/Handler;Ljava/lang/Runnable;)Landroid/os/Message;";
const WHAT: &str = "(Landroid/os/Handler;I)Landroid/os/Message;";
const WITH_ARGS: &str = "(Landroid/os/Handler;III)Landroid/os/Message;";
const WITH_ALL: &str = "(Landroid/os/Handler;IIILjava/lang/Object;)Landroid/os/Message;";
const RUNNABLE: &str = "Ljava/lang/Runnable;";
const BUNDLE: &str = "Landroid/os/Bundle;";

pub(super) const OVERLOADS: [&str; 8] = [
    EMPTY,
    COPY,
    TARGET,
    CALLBACK,
    WHAT,
    WITH_OBJECT,
    WITH_ARGS,
    WITH_ALL,
];

fn invalid() -> Error {
    Error::InvalidJavaMethod("unexpected Message.obtain arguments".into())
}

fn reference(arg: &Register) -> Result<u64, Error> {
    match arg {
        Register::Reference(id) => Ok(*id),
        Register::Word(0) => Ok(0),
        _ => Err(invalid()),
    }
}

pub(in crate::java) fn invoke_obtain(
    e: &mut Engine,
    desc: &str,
    args: &[Register],
) -> Result<u64, Error> {
    use Register::Word;
    let (handler, what, obj) = match (desc, args) {
        (EMPTY, []) => return obtain(e, None),
        (COPY, [orig]) => return copy(e, reference(orig)?),
        (TARGET, [h]) => (h, 0, 0),
        (CALLBACK, [h, r]) => {
            let callback = reference(r)?;
            if !assignability::reference(e, callback, RUNNABLE)? {
                return Err(invalid());
            }
            let id = obtain(e, Some((reference(h)?, 0, 0)))?;
            assign(
                e,
                id,
                OWNER,
                "callback",
                RUNNABLE,
                Value::Reference(callback),
            )?;
            return Ok(id);
        }
        (WHAT, [h, Word(what)]) | (WITH_ARGS, [h, Word(what), Word(_), Word(_)]) => (h, *what, 0),
        (WITH_OBJECT, [h, Word(what), obj])
        | (WITH_ALL, [h, Word(what), Word(_), Word(_), obj]) => (h, *what, reference(obj)?),
        _ => return Err(invalid()),
    };
    let id = obtain(e, Some((reference(handler)?, what as i32, obj)))?;
    if let [_, _, Word(arg1), Word(arg2), ..] = args {
        assign(e, id, OWNER, "arg1", "I", Value::Int(*arg1 as i32))?;
        assign(e, id, OWNER, "arg2", "I", Value::Int(*arg2 as i32))?;
    }
    Ok(id)
}

// Copy payload and delivery fields only. Queue links, time, flags and event
// identity belong to the destination, even when it came from the pool.
fn copy(e: &mut Engine, orig: u64) -> Result<u64, Error> {
    if orig == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let original = e
        .java_instances
        .values
        .get(&orig)
        .filter(|v| v.class == OWNER && v.construction == instances::Construction::Complete)
        .ok_or_else(invalid)?;
    let mut values = Vec::new();
    for (name, ty) in [
        ("what", "I"),
        ("arg1", "I"),
        ("arg2", "I"),
        ("obj", OBJECT),
        ("replyTo", "Landroid/os/Messenger;"),
        ("sendingUid", "I"),
        ("workSourceUid", "I"),
        ("target", HANDLER),
        ("callback", RUNNABLE),
        ("data", BUNDLE),
    ] {
        let value = original
            .fields
            .get(&(OWNER.into(), name.into(), ty.into()))
            .ok_or_else(invalid)?
            .clone();
        values.push((name, ty, value));
    }
    let id = obtain(e, None)?;
    for (name, ty, value) in values {
        let value = match (name, value) {
            ("data", Value::Reference(data)) if data != 0 => {
                Value::Reference(bundle::copy_bundle(e, data)?)
            }
            (_, value) => value,
        };
        assign(e, id, OWNER, name, ty, value)?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap::message, classes};

    fn field(e: &Engine, id: u64, name: &str, ty: &str) -> Value {
        e.java_instances.values[&id].fields[&(OWNER.into(), name.into(), ty.into())].clone()
    }

    #[test]
    fn copy_keeps_sender_and_bundle_values_but_not_queue_state() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let source = obtain(&mut e, None).unwrap();
        let data = e.new_empty_bundle().unwrap();
        let bundle = "android/os/Bundle";
        let Value::Reference(stripped) =
            e.java_methods.classes[bundle].fields[&("STRIPPED".into(), BUNDLE.into())]
        else {
            panic!()
        };
        assign(
            &mut e,
            source,
            OWNER,
            "data",
            BUNDLE,
            Value::Reference(stripped),
        )
        .unwrap();
        for (name, v) in [
            ("sendingUid", 11000),
            ("workSourceUid", 12000),
            ("flags", 2),
        ] {
            assign(&mut e, source, OWNER, name, "I", Value::Int(v)).unwrap();
        }
        assign(&mut e, source, OWNER, "when", "J", Value::Long(55)).unwrap();
        let copy = invoke_obtain(&mut e, COPY, &[Register::Reference(source)]).unwrap();
        for name in ["sendingUid", "workSourceUid"] {
            assert_eq!(field(&e, copy, name, "I"), field(&e, source, name, "I"));
        }
        assert_eq!(field(&e, copy, "flags", "I"), Value::Int(0));
        assert_eq!(field(&e, copy, "when", "J"), Value::Long(0));
        let event = "Ljava/util/concurrent/atomic/AtomicLong;";
        assert_ne!(
            field(&e, copy, "mEventId", event),
            field(&e, source, "mEventId", event)
        );
        let Value::Reference(copied) = field(&e, copy, "data", BUNDLE) else {
            panic!()
        };
        assert_ne!(copied, stripped);
        let key = e.new_string("STRIPPED").unwrap();
        assert_eq!(bundle::get_int(&mut e, copied, key, 0).unwrap(), 1);
        assert_eq!(bundle::get_int(&mut e, data, key, 0).unwrap(), 0);
    }

    #[test]
    fn invalid_callback_and_unknown_overload_leave_the_pool_untouched() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let id = obtain(&mut e, None).unwrap();
        message::recycle(&mut e, id).unwrap();
        assert!(invoke_obtain(
            &mut e,
            CALLBACK,
            &[Register::Word(0), Register::Reference(id)]
        )
        .is_err());
        assert!(!message::declared(
            &e,
            OWNER,
            "obtain",
            "(Landroid/os/Handler;II)Landroid/os/Message;"
        )
        .unwrap());
        assert_eq!(
            invoke_obtain(&mut e, WHAT, &[Register::Word(0), Register::Word(12)]).unwrap(),
            id
        );
    }
}
