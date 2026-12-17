//! Android 16 `SystemClock`, with guest clock snapshots shared by libc.
use super::{bootstrap::shapes::Initializer, classes::State, fields};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(super) const OWNER: &str = "android/os/SystemClock";
pub(super) const SYSTEM: &str = "java/lang/System";
const JAVA_CLOCKS: [&str; 2] = ["currentTimeMillis", "nanoTime"];
const METHODS: [&str; 4] = [
    "uptimeMillis",
    "uptimeNanos",
    "elapsedRealtime",
    "elapsedRealtimeNanos",
];
const FLAGS: u32 = 0x109; // public static native

pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    let names: &[&str] = match owner {
        SYSTEM => &JAVA_CLOCKS,
        OWNER => &METHODS,
        _ => &[],
    };
    names.iter().copied().map(|name| Method {
        name: name.into(),
        descriptor: "()J".into(),
        access_flags: FLAGS,
        code: None,
    })
}

pub(super) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    if descriptor != "()J" || !definitions(owner).any(|m| m.name == name) {
        return Ok(false);
    }
    let class = e
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(owner.into()))?;
    let definition = &class.definition;
    if class.source.is_some()
        || definition.name != format!("L{owner};")
        || definition.parent.as_deref() != Some("Ljava/lang/Object;")
        || definition.access_flags != 0x11
        || !matches!(
            (owner, class.bootstrap_shape.as_ref().map(|s| s.initializer)),
            (OWNER, Some(Initializer::SystemClock)) | (SYSTEM, Some(Initializer::System))
        )
        || !definition.methods.iter().any(|m| {
            m.name == name
                && m.descriptor == descriptor
                && m.access_flags == FLAGS
                && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected SystemClock declaration".into(),
        ));
    }
    Ok(true)
}

pub(super) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    let class = &e.java_methods.classes[OWNER];
    if name != OWNER
        || class.source.is_some()
        || class.state != State::Initializing(e.current_tid)
        || !class.static_values_applied
    {
        return Err(Error::JavaClassInitializationUnavailable(name.into()));
    }
    // SystemClock.java:119 uses System.nanoTime() for this static final.
    // Device-native calls below do not subtract the Ravenwood test anchor.
    let anchor = sample_engine(e, "nanoTime")?;
    fields::write(
        e,
        OWNER,
        "<clinit>",
        &MemberReference {
            owner: "Landroid/os/SystemClock;".into(),
            name: "sAnchorNanoTime$ravenwood".into(),
            descriptor: "J".into(),
        },
        1,
        fields::Operand::Wide(anchor),
    )
}

pub(super) fn invoke(e: &Engine, owner: &str, method: &Method) -> Result<u64, Error> {
    if !declared(e, owner, &method.name, &method.descriptor)?
        || e.java_methods.classes[owner].state != State::Initialized
    {
        return Err(Error::InvalidJavaMethod(
            "SystemClock method unavailable".into(),
        ));
    }
    sample_engine(e, &method.name)
}

pub(super) fn sample_engine(e: &Engine, name: &str) -> Result<u64, Error> {
    // android_os_SystemClock.cpp:80–83, SystemClock.cpp:40–68. Uptime
    // uses CLOCK_MONOTONIC, elapsed time CLOCK_BOOTTIME. The guest libc
    // uses one elapsed duration for both, with no separate suspend input.
    // Both millisecond APIs convert the signed nanosecond result.
    let (wall, mono) = e
        .guest_clock
        .ok_or_else(|| Error::Clock("Java clocks require Engine::configure_clock".into()))?;
    match name {
        "nanoTime"
        | "uptimeNanos"
        | "elapsedRealtimeNanos"
        | "uptimeMillis"
        | "elapsedRealtime" => {
            let nanos = i64::try_from(mono.as_nanos())
                .map_err(|_| Error::Clock("guest monotonic time exceeds jlong".into()))?;
            Ok(if matches!(name, "uptimeMillis" | "elapsedRealtime") {
                nanos / 1_000_000
            } else {
                nanos
            } as u64)
        }
        "currentTimeMillis" => i64::try_from(wall.as_millis())
            .map(|v| v as u64)
            .map_err(|_| Error::Clock("guest currentTimeMillis exceeds jlong".into())),
        _ => Err(Error::InvalidJavaMethod(
            "unknown SystemClock method".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, values::Value};
    use crate::{jni, RegisterARM64};

    fn call(e: &mut Engine, slot: u32, class: u64, method: u64, arg: u64) -> Result<u64, Error> {
        e.uc.reg_write(RegisterARM64::X1, class)?;
        e.uc.reg_write(RegisterARM64::X2, method)?;
        e.uc.reg_write(RegisterARM64::X3, arg)?;
        jni::call(e, slot)?;
        e.reg(0)
    }

    fn lookup(e: &mut Engine, class: u64, name: &str) -> u64 {
        let ptr = e.alloc_data(name.len() as u64 + 1, 8).unwrap();
        e.write(ptr, format!("{name}\0").as_bytes()).unwrap();
        let signature = e.alloc_data(4, 8).unwrap();
        e.write(signature, b"()J\0").unwrap();
        let id = call(e, 113, class, ptr, signature).unwrap();
        assert_ne!(id, 0);
        assert_eq!(call(e, 113, class, ptr, signature).unwrap(), id);
        id
    }

    #[test]
    fn java_system_clocks_use_separate_time_bases_without_faking_class_startup() {
        for name in JAVA_CLOCKS {
            let mut e = Engine::new().unwrap();
            assert!(declared(&e, SYSTEM, name, "()J").unwrap());
            assert!(!declared(&e, OWNER, name, "()J").unwrap());
            let method = definitions(SYSTEM).find(|m| m.name == name).unwrap();
            assert!(invoke(&e, SYSTEM, &method).is_err());
            assert!(
                matches!(classes::initialize_engine(&mut e,SYSTEM,1),Err(Error::JavaClassInitializationUnavailable(c)) if c==SYSTEM)
            );
            assert_ne!(e.java_methods.classes[SYSTEM].state, State::Initialized);
        }
    }

    #[test]
    fn configured_uptime_and_elapsed_follow_guest_advances_even_across_wall_clock_reversal() {
        use std::time::Duration;
        let mut e = Engine::new().unwrap();
        let class = e.intern_class(OWNER).unwrap();
        let first = 9_876_543_210;
        for (wall, nanos) in [(500, first), (300, first + 1_000_000)] {
            e.configure_clock(Duration::from_millis(wall), Duration::from_nanos(nanos))
                .unwrap();
            assert_eq!(sample_engine(&e, "currentTimeMillis").unwrap(), wall);
            assert_eq!(sample_engine(&e, "nanoTime").unwrap(), nanos);
            for name in METHODS {
                let target = lookup(&mut e, class, name);
                let expected = if name.ends_with("Nanos") {
                    nanos
                } else {
                    nanos / 1_000_000
                };
                assert_eq!(call(&mut e, 132, class, target, 0).unwrap(), expected);
            }
            assert_eq!(
                e.java_methods.classes[OWNER].fields
                    [&("sAnchorNanoTime$ravenwood".into(), "J".into())],
                Value::Long(first as i64)
            );
        }
        e.configure_clock(Duration::ZERO, Duration::from_nanos(i64::MAX as u64 + 1))
            .unwrap();
        for name in METHODS {
            assert!(matches!(sample_engine(&e, name), Err(Error::Clock(_))));
        }
    }

    #[test]
    fn jni_long_calls_use_the_configured_elapsed_duration() {
        let mut e = Engine::new().unwrap();
        let class = e.intern_class(OWNER).unwrap();
        let mut ids = std::collections::HashSet::new();
        e.configure_clock(
            std::time::Duration::ZERO,
            std::time::Duration::from_nanos(88_123_456),
        )
        .unwrap();
        for name in METHODS {
            let id = lookup(&mut e, class, name);
            assert!(ids.insert(id));
            for slot in 132..=134 {
                let result = call(&mut e, slot, class, id, 0).unwrap();
                let expected = if name.ends_with("Nanos") {
                    88_123_456
                } else {
                    88
                };
                assert_eq!(result, expected, "{name} slot {slot}");
            }
            assert!(call(&mut e, 129, class, id, 0).is_err());
        }
        assert_eq!(jni::pending(&e), None);
    }

    #[test]
    fn initialization_materializes_the_anchor_once_and_keeps_services_lazy() {
        let mut e = Engine::new().unwrap();
        let anchor = ("sAnchorNanoTime$ravenwood".into(), "J".into());
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&anchor],
            Value::Long(0)
        );
        e.configure_clock(
            std::time::Duration::ZERO,
            std::time::Duration::from_nanos(123),
        )
        .unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let Value::Long(first) = e.java_methods.classes[OWNER].fields[&anchor] else {
            panic!()
        };
        assert_eq!(first, 123);
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&anchor],
            Value::Long(first)
        );
        for name in [
            "android/app/IAlarmManager",
            "android/app/timedetector/ITimeDetectorService",
        ] {
            assert!(!e.java_methods.classes.contains_key(name));
        }
        assert!(e.java_methods.ids.is_empty());
    }

    #[test]
    fn missing_or_changed_native_declarations_cannot_yield_method_ids() {
        let mut e = Engine::new().unwrap();
        assert!(!declared(&e, OWNER, "uptimeMillis", "()I").unwrap());
        assert!(!declared(&e, OWNER, "currentThreadTimeMillis", "()J").unwrap());
        let class = e.java_methods.classes.get_mut(OWNER).unwrap();
        let definition = std::sync::Arc::get_mut(&mut class.definition).unwrap();
        definition.methods[0].access_flags = 9;
        assert!(declared(&e, OWNER, "uptimeMillis", "()J").is_err());
        assert!(e.java_methods.ids.is_empty());
    }

    #[test]
    fn a_configured_guest_clock_answers_both_jdk_clocks() {
        // `SimpleDateFormat` derives its century window from
        // `System.currentTimeMillis()`, so leaving that one on the host would
        // make the result depend on the machine running the emulation.
        use std::time::Duration;
        let mut e = Engine::new().unwrap();
        e.configure_clock(
            Duration::from_millis(1_700_000_000_123),
            Duration::from_nanos(456_789_012),
        )
        .unwrap();
        assert_eq!(
            super::sample_engine(&e, "currentTimeMillis").unwrap(),
            1_700_000_000_123
        );
        assert_eq!(super::sample_engine(&e, "nanoTime").unwrap(), 456_789_012);
        let mut plain = Engine::new().unwrap();
        for name in METHODS.into_iter().chain(JAVA_CLOCKS) {
            assert!(
                matches!(sample_engine(&plain, name), Err(Error::Clock(_))),
                "{name}"
            );
        }
        plain
            .configure_clock(Duration::from_millis(1), Duration::from_nanos(2))
            .unwrap();
        assert_eq!(
            super::sample_engine(&plain, "currentTimeMillis").unwrap(),
            1
        );
    }
}
