//! Android 16 sun.misc.VM and jdk.internal.misc.VM are separate boot domains.
//! See profiles/android-36/vm-boot.json for source locations and the OS hook.
use super::{class_value::store, new_default};
use crate::java::{
    classes,
    fields::{self, Operand},
    monitor,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const SUN: &str = "sun/misc/VM";
const INTERNAL: &str = "jdk/internal/misc/VM";
const OBJECT: &str = "Ljava/lang/Object;";
const PROPS: &str = "Ljava/util/Properties;";

fn read(e: &mut Engine, owner: &str, name: &str, ty: &str, kind: u8) -> Result<Operand, Error> {
    fields::read(
        e,
        owner,
        &MemberReference {
            owner: format!("L{owner};"),
            name: name.into(),
            descriptor: ty.into(),
        },
        kind,
    )
}

pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    if !matches!(owner, SUN | INTERNAL) {
        return Err(Error::InvalidJavaMethod("unexpected VM owner".into()));
    }
    for name in ["suspended", "booted"] {
        store(e, owner, name, "Z", Operand::Word(0))?;
    }
    let lock = new_default(e, owner, OBJECT)?;
    store(e, owner, "lock", OBJECT, Operand::Reference(lock))?;
    store(e, owner, "directMemory", "J", Operand::Wide(67_108_864))?;
    store(e, owner, "defaultAllowArraySyntax", "Z", Operand::Word(0))?;
    let allow = read(e, owner, "defaultAllowArraySyntax", "Z", 3)?;
    store(e, owner, "allowArraySyntax", "Z", allow)?;
    let saved = new_default(e, owner, PROPS)?;
    store(e, owner, "savedProps", PROPS, Operand::Reference(saved))?;
    for name in ["finalRefCount", "peakFinalRefCount"] {
        store(e, owner, name, "I", Operand::Word(0))?;
    }
    Ok(())
}

pub(super) fn finish(e: &mut Engine) -> Result<(), Error> {
    // System.java:1823 first invokes sun.misc.VM.initializeOSEnvironment.
    // Its Android body is empty, but it triggers active initialization.
    for owner in [SUN, INTERNAL] {
        classes::initialize_engine(e, owner, e.current_tid)?;
        let Operand::Reference(lock) = read(e, owner, "lock", OBJECT, 2)? else {
            return Err(Error::InvalidJavaField("invalid VM boot monitor".into()));
        };
        monitor::synchronized_notify_all(e, lock, |e| {
            store(e, owner, "booted", "Z", Operand::Word(1))
        })?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bootstrap::concurrent_map::tests::fixture;
    #[test]
    fn vm_domains_construct_distinct_locks_and_saved_properties_before_boot() {
        let mut e = fixture();
        crate::jni::start_main(&mut e).unwrap();
        let mut seen = std::collections::HashSet::new();
        for owner in [SUN, INTERNAL] {
            classes::initialize_engine(&mut e, owner, 1).unwrap();
            assert_eq!(
                read(&mut e, owner, "booted", "Z", 3).unwrap(),
                Operand::Word(0)
            );
            assert_eq!(
                read(&mut e, owner, "directMemory", "J", 1).unwrap(),
                Operand::Wide(67_108_864)
            );
            for (key, ty) in [("lock", OBJECT), ("savedProps", PROPS)] {
                let Operand::Reference(id) = read(&mut e, owner, key, ty, 2).unwrap() else {
                    panic!()
                };
                assert_ne!(id, 0);
                assert!(seen.insert(id));
            }
        }
        for _ in 0..2 {
            finish(&mut e).unwrap();
            for owner in [SUN, INTERNAL] {
                assert_eq!(
                    read(&mut e, owner, "booted", "Z", 3).unwrap(),
                    Operand::Word(1)
                );
            }
        }
    }
}
