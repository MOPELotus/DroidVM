//! Android 16 ReentrantLock.java:189–191,293–306,536–538.
//! AbstractQueuedSynchronizer.java:527–537,1483–1494,1935–1944.
use super::{art_offsets, class_value::store, unsafe_singleton};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::Operand,
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};

const OWN: &str = "java/util/concurrent/locks/AbstractOwnableSynchronizer";
const AQS: &str = "java/util/concurrent/locks/AbstractQueuedSynchronizer";
const SUPPORT: &str = "java/util/concurrent/locks/LockSupport";
const NODE: &str = "Ljava/util/concurrent/locks/AbstractQueuedSynchronizer$Node;";
const CONDITION: &str = "java/util/concurrent/locks/AbstractQueuedSynchronizer$ConditionObject";
pub(in crate::java) const LOCK: &str = "java/util/concurrent/locks/ReentrantLock";
const SYNC: &str = "java/util/concurrent/locks/ReentrantLock$Sync";
const SYNC_T: &str = "Ljava/util/concurrent/locks/ReentrantLock$Sync;";
const FAIR: &str = "java/util/concurrent/locks/ReentrantLock$FairSync";
const NORMAL: &str = "java/util/concurrent/locks/ReentrantLock$NonfairSync";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let singleton = unsafe_singleton::get(e, AQS)?;
    store(
        e,
        AQS,
        "U",
        "Ljdk/internal/misc/Unsafe;",
        Operand::Reference(singleton),
    )?;
    for (field, name, ty) in [
        ("STATE", "state", "I"),
        ("HEAD", "head", NODE),
        ("TAIL", "tail", NODE),
    ] {
        let offset = art_offsets::offset(e, AQS, name, ty)?;
        store(e, AQS, field, "J", Operand::Wide(offset))?;
    }
    e.intern_class(SUPPORT)?;
    Ok(())
}
fn invalid() -> Error {
    Error::InvalidJavaObject("invalid ReentrantLock synchronizer".into())
}

impl Engine {
    /// Construct an unlocked managed lock, including the chosen synchronizer.
    pub fn new_reentrant_lock(&mut self, fair: bool) -> Result<u64, Error> {
        create(self, None, fair)
    }
}
fn create(e: &mut Engine, receiver: Option<u64>, fair: bool) -> Result<u64, Error> {
    crate::java::constructors::class_value::construct_on(e, &[LOCK], receiver, |e, id, _| {
        let mode = if fair { FAIR } else { NORMAL };
        let sync = construct(e, &[OWN, AQS, SYNC, mode], |_, _, _| Ok(()))?;
        assign(e, id, LOCK, "sync", SYNC_T, Value::Reference(sync))
    })
}
impl Engine {
    /// Construct an empty condition queue owned by this lock's synchronizer.
    pub fn new_lock_condition(&mut self, lock: u64) -> Result<u64, Error> {
        let Some(Value::Reference(sync)) = self
            .java_instances
            .values
            .get(&lock)
            .filter(|v| v.class == LOCK && v.construction == Construction::Complete)
            .and_then(|v| v.fields.get(&(LOCK.into(), "sync".into(), SYNC_T.into())))
        else {
            return Err(invalid());
        };
        let sync = *sync;
        if !self.java_instances.values.get(&sync).is_some_and(|v| {
            matches!(v.class.as_str(), FAIR | NORMAL) && v.construction == Construction::Complete
        }) {
            return Err(invalid());
        }
        construct(self, &[CONDITION], |e, id, _| {
            assign(
                e,
                id,
                CONDITION,
                "this$0",
                "Ljava/util/concurrent/locks/AbstractQueuedSynchronizer;",
                Value::Reference(sync),
            )
        })
    }
}
use crate::java::bytecode::{Register, Returned};
use droidvm_apk::dex::Method;
const SDK: &[(&str, &str, u32)] = &[
    ("<init>", "()V", 1),
    ("lock", "()V", 1),
    ("unlock", "()V", 1),
    ("tryLock", "()Z", 1),
    ("tryLock", "(JLjava/util/concurrent/TimeUnit;)Z", 1),
    ("getHoldCount", "()I", 1),
    ("isLocked", "()Z", 1),
];
pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == LOCK { SDK } else { &[] })
        .iter()
        .map(|&(n, d, f)| Method {
            name: n.into(),
            descriptor: d.into(),
            access_flags: f,
            code: None,
        })
}
pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    if owner != LOCK {
        return Ok(false);
    }
    let flags = if is_static { 9 } else { 1 };
    if !SDK.contains(&(name, desc, flags)) {
        return Ok(false);
    }
    let c = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    if c.source.is_some()
        || c.bootstrap_shape.is_none()
        || !c.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == flags && m.code.is_none()
        })
    {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::java) fn constructor(
    e: &mut Engine,
    receiver: Option<u64>,
    args: &[Register],
) -> Result<u64, Error> {
    if !args.is_empty() {
        return Err(invalid());
    }
    create(e, receiver, false)
}
const THREAD: &str = "Ljava/lang/Thread;";
const UNIT: &str = "java/util/concurrent/TimeUnit";
pub(super) fn units(e: &mut Engine, name: &str) -> Result<(), Error> {
    let labels = [
        "NANOSECONDS",
        "MICROSECONDS",
        "MILLISECONDS",
        "SECONDS",
        "MINUTES",
        "HOURS",
        "DAYS",
    ];
    super::class_value::initialize_enum_constants(e, name, labels)?;
    for (label, scale) in labels.into_iter().zip([
        1_i64,
        1000,
        1_000_000,
        1_000_000_000,
        60_000_000_000,
        3_600_000_000_000,
        86_400_000_000_000,
    ]) {
        let Value::Reference(id) =
            e.java_methods.classes[name].fields[&(label.into(), format!("L{name};"))]
        else {
            return Err(invalid());
        };
        assign(e, id, name, "scale", "J", Value::Long(scale))?;
        for (max, ratio, base) in [
            ("maxNanos", "", 1),
            ("maxMicros", "microRatio", 1000),
            ("maxMillis", "milliRatio", 1_000_000),
            ("maxSecs", "secRatio", 1_000_000_000),
        ] {
            let r = scale.max(base) / scale.min(base);
            assign(e, id, name, max, "J", Value::Long(i64::MAX / r))?;
            if base == 1000 {
                assign(e, id, name, ratio, "J", Value::Long(r))?;
            } else if base > 1000 {
                assign(e, id, name, ratio, "I", Value::Int(r as i32))?;
            }
        }
    }
    Ok(())
}
pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::{Reference, Word};
    if args.is_empty() {
        return instance(e, id, name);
    }
    let ("tryLock", [Word(lo), Word(hi), unit]) = (name, args) else {
        return Err(invalid());
    };
    match unit {
        Word(0) | Reference(0) => {
            return Err(Error::UncaughtJavaException {
                object: crate::java::constructors::throwable::throw_null(e)?,
            })
        }
        Reference(u)
            if e.java_instances
                .values
                .get(u)
                .is_some_and(|v| v.class == UNIT && v.construction == Construction::Complete) => {}
        _ => return Err(invalid()),
    }
    if crate::jni::take_interrupt(e)? {
        return Err(Error::UncaughtJavaException {
            object: crate::java::constructors::throwable::from_reference(
                e,
                "java/lang/InterruptedException",
                0,
            )?,
        });
    }
    let result = instance(e, id, name)?;
    let timeout = (i64::from(*hi) << 32) | i64::from(*lo);
    if result == Returned::Word(0) && timeout > 0 {
        return Err(Error::JavaLinkingUnavailable(
            "timed ReentrantLock contention requires resumable DEX invocation".into(),
        ));
    }
    Ok(result)
}
fn instance(e: &mut Engine, id: u64, name: &str) -> Result<Returned, Error> {
    let lock = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.class == LOCK && v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let Some(&Value::Reference(sync)) =
        lock.fields
            .get(&(LOCK.into(), "sync".into(), SYNC_T.into()))
    else {
        return Err(invalid());
    };
    let obj = e
        .java_instances
        .values
        .get(&sync)
        .filter(|v| v.class == NORMAL && v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let Some(&Value::Int(count)) = obj.fields.get(&(AQS.into(), "state".into(), "I".into())) else {
        return Err(invalid());
    };
    let Some(&Value::Reference(owner)) =
        obj.fields
            .get(&(OWN.into(), "exclusiveOwnerThread".into(), THREAD.into()))
    else {
        return Err(invalid());
    };
    if count < 0 || (count == 0) != (owner == 0) {
        return Err(invalid());
    }
    let peer = crate::java::thread_current::current(e)?;
    let next = match name {
        "isLocked" => return Ok(Returned::Word(u32::from(count != 0))),
        "getHoldCount" => return Ok(Returned::Word(if owner == peer { count as u32 } else { 0 })),
        "unlock" if owner != peer => {
            return Err(Error::UncaughtJavaException {
                object: crate::java::constructors::throwable::from_reference(
                    e,
                    "java/lang/IllegalMonitorStateException",
                    0,
                )?,
            })
        }
        "unlock" => count - 1,
        "tryLock" if owner != 0 && owner != peer => return Ok(Returned::Word(0)),
        "lock" if owner != 0 && owner != peer => return Err(Error::MonitorBlocked(sync)),
        "tryLock" | "lock" => count.checked_add(1).ok_or_else(invalid)?,
        _ => return Err(invalid()),
    };
    if next == 0 {
        e.scheduler.reserve_wakes(1)?;
        e.scheduler
            .wake_one(crate::scheduler::Wait::Monitor(sync))?;
    }
    assign(
        e,
        sync,
        OWN,
        "exclusiveOwnerThread",
        THREAD,
        Value::Reference(if next == 0 { 0 } else { peer }),
    )?;
    assign(e, sync, AQS, "state", "I", Value::Int(next))?;
    Ok(if name == "tryLock" {
        Returned::Word(1)
    } else {
        Returned::Void
    })
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn timed_lock_uses_managed_milliseconds() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        crate::java::classes::initialize_engine(&mut e, UNIT, 1).unwrap();
        let Value::Reference(unit) =
            e.java_methods.classes[UNIT].fields[&("MILLISECONDS".into(), format!("L{UNIT};"))]
        else {
            panic!()
        };
        let id = constructor(&mut e, None, &[]).unwrap();
        let args = [
            Register::Word(100),
            Register::Word(0),
            Register::Reference(unit),
        ];
        assert_eq!(
            invoke(&mut e, id, "tryLock", &args).unwrap(),
            Returned::Word(1)
        );
        assert_eq!(
            instance(&mut e, id, "getHoldCount").unwrap(),
            Returned::Word(1)
        );
    }
    #[test]
    fn nonfair_lock() {
        use Returned::{Void, Word};
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let id = constructor(&mut e, None, &[]).unwrap();
        assert!(!declared(&e, LOCK, "<init>", "(Z)V", false).unwrap());
        for (name, want) in [
            ("isLocked", Word(0)),
            ("lock", Void),
            ("lock", Void),
            ("getHoldCount", Word(2)),
            ("isLocked", Word(1)),
            ("unlock", Void),
            ("unlock", Void),
            ("tryLock", Word(1)),
            ("tryLock", Word(1)),
            ("unlock", Void),
            ("unlock", Void),
            ("isLocked", Word(0)),
        ] {
            assert_eq!(instance(&mut e, id, name).unwrap(), want);
        }
        let Err(Error::UncaughtJavaException { object }) = instance(&mut e, id, "unlock") else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/IllegalMonitorStateException"
        );
    }
    #[test]
    fn conditions_keep_the_selected_synchronizer_and_offsets_include_owner() {
        let mut e = Engine::new().unwrap();
        assert!(e.new_lock_condition(0).is_err());
        let mut previous = 0;
        for (fair, class) in [(false, NORMAL), (true, FAIR)] {
            let lock = e.new_reentrant_lock(fair).unwrap();
            let Value::Reference(sync) =
                e.java_instances.values[&lock].fields[&(LOCK.into(), "sync".into(), SYNC_T.into())]
            else {
                panic!()
            };
            assert_ne!(previous, sync);
            previous = sync;
            let obj = &e.java_instances.values[&sync];
            assert_eq!(obj.class, class);
            assert_eq!(
                obj.fields[&(AQS.into(), "state".into(), "I".into())],
                Value::Int(0)
            );
            let a = e.new_lock_condition(lock).unwrap();
            let b = e.new_lock_condition(lock).unwrap();
            assert_ne!(a, b);
            for id in [a, b] {
                assert_eq!(
                    e.java_instances.values[&id].fields[&(
                        CONDITION.into(),
                        "this$0".into(),
                        "Ljava/util/concurrent/locks/AbstractQueuedSynchronizer;".into()
                    )],
                    Value::Reference(sync)
                );
            }
        }
        for (field, offset) in [("STATE", 20), ("HEAD", 12), ("TAIL", 16)] {
            assert_eq!(
                e.java_methods.classes[AQS].fields[&(field.into(), "J".into())],
                Value::Long(offset)
            );
        }
        assert!(e.classes.contains_key(SUPPORT));
    }
}
