//! Android 16 Message.java:46,97–172, 554 and 634–644.
mod factory;
use super::{class_value::store, parcelling};
use crate::java::{
    assignability,
    constructors::{self, assign},
    fields::Operand,
    instances, monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
pub(in crate::java) use factory::invoke_obtain;

const OWNER: &str = "android/os/Message";
const OBJECT: &str = "Ljava/lang/Object;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let lock = instances::allocate(e, OWNER, OBJECT)?;
    let init = MemberReference {
        owner: OBJECT.into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    if !constructors::invoke(e, &init, lock)? {
        return Err(Error::JavaLinkingUnavailable("Message pool lock".into()));
    }
    store(e, OWNER, "sPoolSync", OBJECT, Operand::Reference(lock))?;
    store(e, OWNER, "sPoolSize", "I", Operand::Word(0))?;
    store(e, OWNER, "gCheckRecycle", "Z", Operand::Word(1))?;
    parcelling::creator(e, OWNER)
}

const TY: &str = "Landroid/os/Message;";
const HANDLER: &str = "Landroid/os/Handler;";
pub(in crate::java) const EMPTY: &str = "()Landroid/os/Message;";
pub(in crate::java) const WITH_OBJECT: &str =
    "(Landroid/os/Handler;ILjava/lang/Object;)Landroid/os/Message;";

pub(in crate::java) fn construct(e: &mut Engine, id: u64) -> Result<(), Error> {
    let event = e.new_atomic_long(0)?;
    assign(
        e,
        id,
        OWNER,
        "mEventId",
        "Ljava/util/concurrent/atomic/AtomicLong;",
        Value::Reference(event),
    )?;
    for field in ["sendingUid", "workSourceUid"] {
        assign(e, id, OWNER, field, "I", Value::Int(-1))?;
    }
    Ok(())
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = droidvm_apk::dex::Method> {
    let matches = owner == OWNER;
    factory::OVERLOADS
        .into_iter()
        .chain(["()V"])
        .filter(move |_| matches)
        .map(|descriptor| droidvm_apk::dex::Method {
            name: if descriptor == "()V" {
                "recycle"
            } else {
                "obtain"
            }
            .into(),
            descriptor: descriptor.into(),
            access_flags: if descriptor == "()V" { 1 } else { 9 },
            code: None,
        })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || name != "obtain" || !factory::OVERLOADS.contains(&desc) {
        return Ok(false);
    }
    check_method(e, name, desc, 9)
}

pub(in crate::java) fn recycle_declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if (owner, name, desc) != (OWNER, "recycle", "()V") {
        return Ok(false);
    }
    check_method(e, name, desc, 1)
}

fn check_method(e: &Engine, name: &str, desc: &str, flags: u32) -> Result<bool, Error> {
    if !e.java_methods.classes.get(OWNER).is_some_and(|class| {
        class.source.is_none()
            && matches!(
                class.bootstrap_shape.as_ref().map(|s| s.initializer),
                Some(super::shapes::Initializer::Message)
            )
            && class.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == desc
                    && m.access_flags == flags
                    && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unexpected Message declaration".into(),
        ));
    }
    Ok(true)
}

fn pool_lock(e: &Engine) -> Result<u64, Error> {
    let Some(&Value::Reference(lock)) = e.java_methods.classes[OWNER]
        .fields
        .get(&("sPoolSync".into(), OBJECT.into()))
    else {
        return Err(Error::InvalidJavaField(
            "missing Message pool monitor".into(),
        ));
    };
    Ok(lock)
}

fn push(e: &mut Engine, id: u64) -> Result<(), Error> {
    let fields = &e.java_methods.classes[OWNER].fields;
    let (Some(&Value::Reference(head)), Some(&Value::Int(size))) = (
        fields.get(&("sPool".into(), TY.into())),
        fields.get(&("sPoolSize".into(), "I".into())),
    ) else {
        return Err(Error::InvalidJavaField("Message pool state".into()));
    };
    if !(0..=50).contains(&size)
        || (head == 0) != (size == 0)
        || head == id
        || !assignability::reference(e, head, TY)?
    {
        return Err(Error::InvalidJavaObject("inconsistent Message pool".into()));
    }
    if size < 50 {
        assign(e, id, OWNER, "next", TY, Value::Reference(head))?;
        store(e, OWNER, "sPool", TY, Operand::Reference(id))?;
        store(e, OWNER, "sPoolSize", "I", Operand::Word((size + 1) as u32))?;
    }
    Ok(())
}

// Android 16 Message.recycleUnchecked leaves mInsertSeq and mSendingThreadName alone.
pub(in crate::java) fn recycle(e: &mut Engine, id: u64) -> Result<(), Error> {
    use crate::java::constructors::throwable;
    let Some(Value::Int(flags)) = e
        .java_instances
        .values
        .get(&id)
        .filter(|m| m.class == OWNER && m.construction == instances::Construction::Complete)
        .and_then(|m| m.fields.get(&(OWNER.into(), "flags".into(), "I".into())))
    else {
        return Err(Error::InvalidJavaObject(
            "expected a constructed Message".into(),
        ));
    };
    if flags & 1 != 0 {
        match e.java_methods.classes[OWNER]
            .fields
            .get(&("gCheckRecycle".into(), "Z".into()))
        {
            Some(Value::Boolean(false)) => return Ok(()),
            Some(Value::Boolean(true)) => {
                let text =
                    e.new_string("This message cannot be recycled because it is still in use.")?;
                return Err(Error::UncaughtJavaException {
                    object: throwable::from_reference(e, throwable::ILLEGAL_STATE, text)?,
                });
            }
            _ => return Err(Error::InvalidJavaField("Message.gCheckRecycle".into())),
        }
    }
    recycle_unchecked(e, id)
}

// Message.java:349–372. Looper already owns this in-use message.
pub(super) fn recycle_unchecked(e: &mut Engine, id: u64) -> Result<(), Error> {
    let lock = pool_lock(e)?;
    for (name, n) in [
        ("flags", 1),
        ("what", 0),
        ("arg1", 0),
        ("arg2", 0),
        ("sendingUid", -1),
        ("workSourceUid", -1),
    ] {
        assign(e, id, OWNER, name, "I", Value::Int(n))?;
    }
    assign(e, id, OWNER, "when", "J", Value::Long(0))?;
    for (name, ty) in [
        ("obj", OBJECT),
        ("replyTo", "Landroid/os/Messenger;"),
        ("target", HANDLER),
        ("callback", "Ljava/lang/Runnable;"),
        ("data", "Landroid/os/Bundle;"),
    ] {
        assign(e, id, OWNER, name, ty, Value::Reference(0))?;
    }
    monitor::synchronized(e, lock, |e| push(e, id))
}

// Message.java:178–190. Only the pop runs under sPoolSync.
fn pop(e: &mut Engine) -> Result<Option<u64>, Error> {
    let invalid = || Error::InvalidJavaObject("inconsistent Message pool".into());
    let fields = &e.java_methods.classes[OWNER].fields;
    let (Some(&Value::Reference(head)), Some(&Value::Int(size))) = (
        fields.get(&("sPool".into(), TY.into())),
        fields.get(&("sPoolSize".into(), "I".into())),
    ) else {
        return Err(invalid());
    };
    if head == 0 && size == 0 {
        return Ok(None);
    }
    let message = e
        .java_instances
        .values
        .get(&head)
        .filter(|m| m.class == OWNER && m.construction == instances::Construction::Complete)
        .ok_or_else(invalid)?;
    let Some(&Value::Reference(next)) =
        message
            .fields
            .get(&(OWNER.into(), "next".into(), TY.into()))
    else {
        return Err(invalid());
    };
    if !(1..=50).contains(&size)
        || (size == 1) != (next == 0)
        || head == next
        || !assignability::reference(e, next, TY)?
    {
        return Err(invalid());
    }
    store(e, OWNER, "sPool", TY, Operand::Reference(next))?;
    assign(e, head, OWNER, "next", TY, Value::Reference(0))?;
    assign(e, head, OWNER, "flags", "I", Value::Int(0))?;
    store(e, OWNER, "sPoolSize", "I", Operand::Word((size - 1) as u32))?;
    Ok(Some(head))
}

// Message.java:266–272 permits null targets and payloads.
pub(in crate::java) fn obtain(e: &mut Engine, args: Option<(u64, i32, u64)>) -> Result<u64, Error> {
    if let Some((handler, _, payload)) = args {
        if !assignability::reference(e, handler, HANDLER)?
            || !assignability::reference(e, payload, OBJECT)?
        {
            return Err(Error::InvalidJavaMethod(
                "Message.obtain argument type".into(),
            ));
        }
    }
    let lock = pool_lock(e)?;
    let id = if let Some(id) = monitor::synchronized(e, lock, pop)? {
        id
    } else {
        let id = instances::allocate(e, OWNER, TY)?;
        let init = MemberReference {
            owner: TY.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        if !constructors::invoke(e, &init, id)? {
            return Err(Error::JavaLinkingUnavailable("Message constructor".into()));
        }
        id
    };
    if let Some((handler, what, payload)) = args {
        assign(e, id, OWNER, "target", HANDLER, Value::Reference(handler))?;
        assign(e, id, OWNER, "what", "I", Value::Int(what))?;
        assign(e, id, OWNER, "obj", OBJECT, Value::Reference(payload))?;
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, instances::Construction, values::Value};

    #[test]
    fn recycle_resets_before_reuse_and_rejects_double_recycle() {
        let mut e = Engine::new().unwrap();
        let main = crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let fresh = obtain(&mut e, None).unwrap();
        let id = obtain(&mut e, Some((0, 3, main))).unwrap();
        for field in ["arg1", "arg2", "flags", "sendingUid", "workSourceUid"] {
            assign(&mut e, id, OWNER, field, "I", Value::Int(2)).unwrap();
        }
        assign(&mut e, id, OWNER, "when", "J", Value::Long(37)).unwrap();
        recycle(&mut e, id).unwrap();
        let Err(Error::UncaughtJavaException { object }) = recycle(&mut e, id) else {
            panic!("expected double recycle exception")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalStateException"
        );
        store(&mut e, OWNER, "gCheckRecycle", "Z", Operand::Word(0)).unwrap();
        recycle(&mut e, id).unwrap();
        assert_eq!(obtain(&mut e, None).unwrap(), id);
        let fields = |value| {
            let mut fields = e.java_instances.values[&value].fields.clone();
            let Some(Value::Reference(event)) = fields.remove(&(
                OWNER.into(),
                "mEventId".into(),
                "Ljava/util/concurrent/atomic/AtomicLong;".into(),
            )) else {
                panic!()
            };
            (fields, event)
        };
        let (base, first) = fields(fresh);
        let (reset, reused) = fields(id);
        assert_eq!(base, reset);
        assert_ne!(first, reused);
        assert_eq!(e.atomic_long_value(first).unwrap(), 0);
        assert_eq!(e.atomic_long_value(reused).unwrap(), 0);
        assert_ne!(obtain(&mut e, None).unwrap(), id);
    }

    #[test]
    fn recycle_caps_pool_and_returns_newest_first() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let ids: Vec<_> = (0..51).map(|_| obtain(&mut e, None).unwrap()).collect();
        for &id in &ids {
            recycle(&mut e, id).unwrap();
        }
        for &id in ids[..50].iter().rev() {
            assert_eq!(obtain(&mut e, None).unwrap(), id);
        }
        assert!(!ids.contains(&obtain(&mut e, None).unwrap()));
    }

    #[test]
    fn obtain_validates_before_pop_and_resets_the_head() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let tail = obtain(&mut e, None).unwrap();
        let head = obtain(&mut e, None).unwrap();
        assert_ne!(head, tail);
        assign(&mut e, head, OWNER, "next", TY, Value::Reference(tail)).unwrap();
        assign(&mut e, head, OWNER, "flags", "I", Value::Int(1)).unwrap();
        store(&mut e, OWNER, "sPool", TY, Operand::Reference(head)).unwrap();
        store(&mut e, OWNER, "sPoolSize", "I", Operand::Word(2)).unwrap();
        assert!(obtain(&mut e, Some((head, 1, 0))).is_err());
        assert_eq!(obtain(&mut e, Some((0, -7, tail))).unwrap(), head);
        let fields = &e.java_instances.values[&head].fields;
        for (name, ty, value) in [
            ("what", "I", Value::Int(-7)),
            ("flags", "I", Value::Int(0)),
            ("next", TY, Value::Reference(0)),
            ("obj", OBJECT, Value::Reference(tail)),
            ("target", HANDLER, Value::Reference(0)),
        ] {
            assert_eq!(fields[&(OWNER.into(), name.into(), ty.into())], value);
        }
        assert_eq!(obtain(&mut e, None).unwrap(), tail);
        assert_ne!(obtain(&mut e, None).unwrap(), tail);
    }

    #[test]
    fn pool_lock_is_shared_but_new_messages_are_distinct() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let fields = e.java_methods.classes[OWNER].fields.clone();
        let get = |key: &str, ty: &str| fields[&(key.into(), ty.into())].clone();
        assert_eq!(get("sPool", "Landroid/os/Message;"), Value::Reference(0));
        assert_eq!(get("sPoolSize", "I"), Value::Int(0));
        assert_eq!(get("gCheckRecycle", "Z"), Value::Boolean(true));
        for (key, ty, class) in [
            ("sPoolSync", OBJECT, "java/lang/Object"),
            (
                "CREATOR",
                "Landroid/os/Parcelable$Creator;",
                "android/os/Message$1",
            ),
        ] {
            let Value::Reference(id) = get(key, ty) else {
                panic!()
            };
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.class, class);
            assert_eq!(obj.construction, Construction::Complete);
        }
        let target = MemberReference {
            owner: "Landroid/os/Message;".into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        let mut previous = 0;
        for _ in 0..2 {
            let id = instances::allocate(&mut e, OWNER, &target.owner).unwrap();
            assert_ne!(id, previous);
            previous = id;
            assert!(constructors::invoke(&mut e, &target, id).unwrap());
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.construction, Construction::Complete);
            for (name, expected) in [
                ("what", 0),
                ("flags", 0),
                ("sendingUid", -1),
                ("workSourceUid", -1),
            ] {
                assert_eq!(
                    obj.fields[&(OWNER.into(), name.into(), "I".into())],
                    Value::Int(expected)
                );
            }
        }
        assert_eq!(e.java_methods.classes[OWNER].fields, fields);
    }
}
