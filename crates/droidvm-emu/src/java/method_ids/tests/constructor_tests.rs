//! JNI constructors loaded from a synthetic, hash-bound DEX.
use super::*;
use crate::{java::instances::Construction, jni};
use std::collections::HashSet;

const CLASS: &str = "test/Class";
const PUBLIC_CONSTRUCTOR: u32 = 0x10001;

fn fixture(e: &mut Engine, units: &[u16]) -> (tempfile::TempDir, u64, u64) {
    let mut bytes = dex("<init>", PUBLIC_CONSTRUCTOR, &[]);
    // dex() ends its method table with test/Class.<init>()V immediately
    // before class_data_item. Append java/lang/Object.<init>()V as method@1.
    let data = u32::from_le_bytes(bytes[184..188].try_into().unwrap());
    bytes.truncate(data as usize);
    bytes.extend([1, 0, 0, 0, 3, 0, 0, 0]); // type@1, proto@0, string@3
    bytes[88..92].copy_from_slice(&2_u32.to_le_bytes());
    align(&mut bytes);
    let code = bytes.len() as u32;
    for word in [1_u16, 1, 1, 0] {
        // v0 is this, one outgoing word
        bytes.extend_from_slice(&word.to_le_bytes());
    }
    bytes.extend_from_slice(&0_u32.to_le_bytes());
    bytes.extend_from_slice(&(units.len() as u32).to_le_bytes());
    for unit in units {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    let data = bytes.len() as u32;
    bytes.extend([0, 0, 1, 0, 0]); // one direct method, method@0
    bytes.extend(leb(PUBLIC_CONSTRUCTOR));
    bytes.extend(leb(code));
    bytes[184..188].copy_from_slice(&data.to_le_bytes());
    let size = bytes.len() as u32;
    bytes[32..36].copy_from_slice(&size.to_le_bytes());

    let apk = anchor(e, &bytes);
    let id = query(e, "<init>", false).unwrap(); // GetMethodID
    assert_ne!(id, 0);
    assert_eq!(jni::pending(e), None);
    (apk, e.intern_class(CLASS).unwrap(), id)
}

fn call(e: &mut Engine, slot: u32, args: [u64; 3]) -> Result<u64, Error> {
    let [first, second, third] = args;
    e.uc.reg_write(RegisterARM64::X1, first)?;
    e.uc.reg_write(RegisterARM64::X2, second)?;
    e.uc.reg_write(RegisterARM64::X3, third)?;
    e.uc.reg_write(RegisterARM64::X4, 0)?;
    e.set_ret(0)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn assert_complete(e: &Engine, object: u64) {
    let instance = &e.java_instances.values[&object];
    assert_eq!(instance.class, CLASS);
    assert_eq!(instance.construction, Construction::Complete);
    assert_eq!(instance.constructed_owners.len(), 2);
    assert!(instance.constructed_owners.contains(CLASS));
    assert!(instance.constructed_owners.contains("java/lang/Object"));
    assert_eq!(jni::pending(e), None);
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(e.java_methods.frames, Vec::new());
}

#[test]
fn jni_new_and_split_construction_run_the_dex_body_on_each_fresh_receiver() {
    // invoke-direct {v0}, method@1 or invoke-direct/range {v0 .. v0}, method@1
    for invoke in [0x1070, 0x0176] {
        let mut e = Engine::new().unwrap();
        let (_apk, class, id) = fixture(&mut e, &[invoke, 1, 0, 0x000e]);
        let mut seen = HashSet::new();
        for slot in 28..=30 {
            let object = call(&mut e, slot, [class, id, 0]).unwrap();
            assert!(seen.insert(object));
            assert_complete(&e, object);
        }
        for slot in 91..=93 {
            let object = call(&mut e, 27, [class, 0, 0]).unwrap();
            assert!(seen.insert(object));
            let instance = &e.java_instances.values[&object];
            assert_eq!(instance.construction, Construction::Allocated);
            assert!(instance.constructed_owners.is_empty());
            let next = e.objects.next;
            call(&mut e, slot, [object, class, id]).unwrap();
            assert_eq!(e.objects.next, next);
            assert_complete(&e, object);
        }
    }
}

#[test]
fn missing_or_repeated_super_calls_cannot_publish_a_constructed_object() {
    for units in [&[0x000e][..], &[0x1070, 1, 0, 0x1070, 1, 0, 0x000e][..]] {
        let mut e = Engine::new().unwrap();
        let (_apk, class, id) = fixture(&mut e, units);
        for slot in 28..=30 {
            assert!(call(&mut e, slot, [class, id, 0]).is_err());
            assert_eq!(e.reg(0).unwrap(), 0);
            assert!(e
                .java_instances
                .values
                .values()
                .all(|instance| instance.class != CLASS
                    || instance.construction != Construction::Complete));
        }
        for slot in 91..=93 {
            let object = call(&mut e, 27, [class, 0, 0]).unwrap();
            assert!(call(&mut e, slot, [object, class, id]).is_err());
            assert_ne!(
                e.java_instances.values[&object].construction,
                Construction::Complete
            );
        }
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
    }
}
