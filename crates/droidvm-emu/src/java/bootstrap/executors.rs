//! Android 16 libcore Executors.java:161–166,396–398,630–644.
//! Factories have one VM-wide pool counter and independent thread counters.
use crate::java::{
    atomic,
    constructors::{self, assign, class_value::construct},
    fields::{self, Operand},
    instances, thread_current,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

mod pool;
mod single;

const OWNER: &str = "java/util/concurrent/Executors";
const FACTORY: &str = "java/util/concurrent/Executors$DefaultThreadFactory";
const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicInteger;";
const GROUP: &str = "Ljava/lang/ThreadGroup;";

pub(in crate::java) fn definition(owner: &str) -> impl Iterator<Item = Method> + '_ {
    [
        (
            "defaultThreadFactory",
            "()Ljava/util/concurrent/ThreadFactory;",
        ),
        (
            "newFixedThreadPool",
            "(I)Ljava/util/concurrent/ExecutorService;",
        ),
        (
            "newFixedThreadPool",
            "(ILjava/util/concurrent/ThreadFactory;)Ljava/util/concurrent/ExecutorService;",
        ),
        (
            "newSingleThreadExecutor",
            "()Ljava/util/concurrent/ExecutorService;",
        ),
        (
            "newSingleThreadExecutor",
            "(Ljava/util/concurrent/ThreadFactory;)Ljava/util/concurrent/ExecutorService;",
        ),
    ]
    .into_iter()
    .filter(move |_| owner == OWNER)
    .map(|(name, desc)| Method {
        name: name.into(),
        descriptor: desc.into(),
        access_flags: 9,
        code: None,
    })
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    name: &str,
    args: &[crate::java::bytecode::Register],
) -> Result<u64, Error> {
    use crate::java::bytecode::Register::{Reference, Word};
    match (name, args) {
        ("defaultThreadFactory", []) => default_factory(e),
        ("newSingleThreadExecutor", []) => {
            let factory = default_factory(e)?;
            single::create(e, factory)
        }
        ("newSingleThreadExecutor", [Reference(id)]) => single::create(e, *id),
        ("newSingleThreadExecutor", [Word(0)]) => single::create(e, 0),
        ("newFixedThreadPool", [Word(size)]) => pool::fixed(e, *size as i32, None),
        ("newFixedThreadPool", [Word(size), Reference(id)]) => {
            pool::fixed(e, *size as i32, Some(*id))
        }
        ("newFixedThreadPool", [Word(size), Word(0)]) => pool::fixed(e, *size as i32, Some(0)),
        _ => Err(Error::InvalidJavaMethod(
            "invalid Executors arguments".into(),
        )),
    }
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if !definition(owner).any(|m| m.name == name && m.descriptor == desc) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unexpected Executors declaration".into(),
        ));
    }
    Ok(true)
}

pub(super) fn counter(e: &mut Engine, owner: &str, initial: i32) -> Result<u64, Error> {
    let id = instances::allocate(e, owner, ATOMIC)?;
    let ctor = MemberReference {
        owner: ATOMIC.into(),
        name: "<init>".into(),
        descriptor: "(I)V".into(),
    };
    if !constructors::invoke_with_int(e, &ctor, id, initial)? {
        return Err(Error::JavaLinkingUnavailable("AtomicInteger(int)".into()));
    }
    Ok(id)
}

pub(super) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    if name == pool::OWNER {
        return pool::initialize(e);
    }
    if name != FACTORY {
        return Err(Error::JavaClassInitializationUnavailable(name.into()));
    }
    let id = counter(e, FACTORY, 1)?;
    super::class_value::store(e, FACTORY, "poolNumber", ATOMIC, Operand::Reference(id))
}

fn group(e: &mut Engine) -> Result<u64, Error> {
    // System.java:279 always returns null for Android's security manager.
    let peer = thread_current::current(e)?;
    let field = MemberReference {
        owner: "Ljava/lang/Thread;".into(),
        name: "group".into(),
        descriptor: GROUP.into(),
    };
    let Operand::Reference(id) = fields::read_instance(e, "java/lang/Thread", &field, 2, peer)?
    else {
        return Err(Error::InvalidJavaObject(
            "Thread.group is not a reference".into(),
        ));
    };
    if !crate::java::is_thread_group(e, id)? {
        return Err(Error::InvalidJavaObject(
            "current Thread has no group".into(),
        ));
    }
    Ok(id)
}

fn default_factory(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[FACTORY], |e, id, owner| {
        let threads = counter(e, FACTORY, 1)?;
        assign(
            e,
            id,
            owner,
            "threadNumber",
            ATOMIC,
            Value::Reference(threads),
        )?;
        let group = group(e)?;
        assign(e, id, owner, "group", GROUP, Value::Reference(group))?;
        let target = MemberReference {
            owner: format!("L{owner};"),
            name: "poolNumber".into(),
            descriptor: ATOMIC.into(),
        };
        let Operand::Reference(pool) = fields::read(e, owner, &target, 2)? else {
            return Err(Error::InvalidJavaObject("invalid pool counter".into()));
        };
        let number = atomic::get_and_add(e, pool, 1)?;
        let prefix = e.new_string(&format!("pool-{number}-thread-"))?;
        assign(
            e,
            id,
            owner,
            "namePrefix",
            "Ljava/lang/String;",
            Value::Reference(prefix),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        java::{classes::State, instances::Construction},
        jni, RegisterARM64,
    };

    fn field(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.construction, Construction::Complete);
        assert_eq!(instance.class, FACTORY);
        let Value::Reference(value) = instance.fields[&(FACTORY.into(), name.into(), ty.into())]
        else {
            panic!()
        };
        value
    }

    #[test]
    fn default_factory_uses_attached_group_and_separate_counters_without_starting_threads() {
        let mut e = Engine::new().unwrap();
        jni::start_main(&mut e).unwrap();
        let group = group(&mut e).unwrap();
        let threads = |e: &Engine| {
            e.java_instances
                .values
                .values()
                .filter(|obj| obj.class == "java/lang/Thread")
                .count()
        };
        let count = threads(&e);
        let class = e.intern_class(OWNER).unwrap();
        let text = b"defaultThreadFactory\0()Ljava/util/concurrent/ThreadFactory;\0";
        let pointer = e.alloc_data(text.len() as u64, 8).unwrap();
        e.write(pointer, text).unwrap();
        let call = |e: &mut Engine, slot, method, arg| {
            e.uc.reg_write(RegisterARM64::X1, class).unwrap();
            e.uc.reg_write(RegisterARM64::X2, method).unwrap();
            e.uc.reg_write(RegisterARM64::X3, arg).unwrap();
            jni::call(e, slot).unwrap();
            assert_eq!(jni::pending(e), None);
            e.reg(0).unwrap()
        };
        let method = call(
            &mut e,
            113,
            pointer,
            pointer + b"defaultThreadFactory\0".len() as u64,
        );
        assert_ne!(method, 0);
        assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
        assert_eq!(e.java_methods.classes[FACTORY].state, State::Uninitialized);
        let mut previous = 0;
        for number in 1..=2 {
            let id = call(&mut e, 114, method, 0);
            assert_eq!(field(&e, id, "group", GROUP), group);
            let name = field(&e, id, "namePrefix", "Ljava/lang/String;");
            assert_eq!(
                String::from_utf16(&crate::strings::contents(&e, name).unwrap()).unwrap(),
                format!("pool-{number}-thread-")
            );
            let counter = field(&e, id, "threadNumber", ATOMIC);
            assert_ne!(previous, counter);
            previous = counter;
            assert_eq!(
                atomic::access(&mut e, atomic::INTEGER, counter, None).unwrap(),
                Some(1)
            );
            assert_eq!(threads(&e), count);
        }
    }

    #[test]
    fn no_factory_is_returned_for_a_missing_peer() {
        let mut e = Engine::new().unwrap();
        assert!(default_factory(&mut e).is_err());
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|obj| obj.class == FACTORY && obj.construction == Construction::Complete));
        assert!(!declared(
            &e,
            OWNER,
            "newWorkStealingPool",
            "()Ljava/util/concurrent/ExecutorService;"
        )
        .unwrap());
    }
}
