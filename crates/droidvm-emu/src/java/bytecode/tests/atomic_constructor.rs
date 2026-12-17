//! Exercise the boot constructor through a synthetic caller's DEX tables only.
use super::*;
use crate::java::{
    archive, classes::State, instances::Construction, source::Source, tests::minimal_dex,
    values::Value,
};

const OWNER: &str = "java/util/concurrent/atomic/AtomicBoolean";
// invoke-direct {v0, v1}, method@0 and invoke-direct/range {v0 .. v1}, method@0
const CALLS: [(u16, u16); 2] = [(0x2070, 0x0010), (0x0276, 0)];

fn caller() -> Source {
    let mut bytes = minimal_dex();
    // Replace the fixture's class definition with metadata for a boot reference.
    // Five strings, three types, one proto, one method, one aligned type_list.
    bytes.truncate(172);
    bytes[112..].fill(0);
    bytes[56..60].copy_from_slice(&5_u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&132_u32.to_le_bytes());
    bytes[76..80].copy_from_slice(&144_u32.to_le_bytes());
    bytes[92..96].copy_from_slice(&156_u32.to_le_bytes());
    bytes[96..104].fill(0);
    let class = format!("L{OWNER};");
    for (i, text) in ["<init>", class.as_str(), "V", "VZ", "Z"]
        .into_iter()
        .enumerate()
    {
        let offset = bytes.len() as u32;
        bytes[112 + 4 * i..116 + 4 * i].copy_from_slice(&offset.to_le_bytes());
        bytes.push(text.len() as u8);
        bytes.extend_from_slice(text.as_bytes());
        bytes.push(0);
    }
    // Types: AtomicBoolean, void, boolean. Proto: shorty VZ, void, (boolean).
    // Method 0 uses type 0, proto 0 and name 0 (<init>).
    for (slot, value) in bytes[132..156]
        .chunks_exact_mut(4)
        .zip([1_u32, 2, 4, 3, 1, 164])
    {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    bytes[164..168].copy_from_slice(&1_u32.to_le_bytes());
    bytes[168..170].copy_from_slice(&2_u16.to_le_bytes());
    let length = bytes.len() as u32;
    bytes[32..36].copy_from_slice(&length.to_le_bytes());
    Source::from_bytes("classes.dex".into(), bytes).unwrap()
}

fn program(argument: u16, (invoke, registers): (u16, u16)) -> Method {
    // new-instance v0, type@0; initialize v1; invoke; return-void.
    let mut m = method(2, &[0x0022, 0, argument, invoke, 0, registers, 0x000e]);
    m.code.as_mut().unwrap().outgoing = 2;
    m
}

fn value_handle(engine: &crate::Engine) -> u64 {
    let owner = &engine.java_methods.classes[OWNER];
    assert_eq!(owner.state, State::Initialized);
    let Value::Reference(handle) =
        owner.fields[&("VALUE".into(), "Ljava/lang/invoke/VarHandle;".into())]
    else {
        panic!("AtomicBoolean.VALUE is not a reference")
    };
    assert_ne!(handle, 0);
    handle
}

#[test]
fn both_direct_forms_initialize_atomic_boolean_and_preserve_the_shared_handle() {
    let source = caller();
    for call in CALLS {
        let mut engine = crate::Engine::new().unwrap();
        archive::ensure_loaded(&mut engine, OWNER).unwrap();
        assert_eq!(
            engine.java_methods.classes[OWNER].state,
            State::Uninitialized
        );
        let mut previous = None;
        // const/4 v1, #0 or #1
        for (argument, expected) in [(0x0112, 0), (0x1112, 1)] {
            let m = program(argument, call);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            assert_eq!(
                f.run_with_engine(Some(&mut engine)).unwrap(),
                Returned::Void
            );
            let Register::Reference(object) = f.get(0).unwrap() else {
                panic!("new-instance lost the receiver")
            };
            let handle = value_handle(&engine);
            if let Some((first, shared)) = previous {
                assert_ne!(object, first);
                assert_eq!(handle, shared);
            }
            previous = Some((object, handle));
            let instance = &engine.java_instances.values[&object];
            assert_eq!(instance.class, OWNER);
            assert_eq!(instance.construction, Construction::Complete);
            assert!(instance.constructed_owners.contains("java/lang/Object"));
            assert!(instance.constructed_owners.contains(OWNER));
            assert_eq!(
                instance.fields[&(OWNER.into(), "value".into(), "I".into())],
                Value::Int(expected)
            );
        }
    }
}

#[test]
fn both_direct_forms_reject_non_boolean_arguments_before_constructor_effects() {
    let source = caller();
    for call in CALLS {
        let mut engine = crate::Engine::new().unwrap();
        // const/4 v1, #2 and move-object v1, v0
        for argument in [0x2112, 0x0107] {
            let m = program(argument, call);
            let mut f = frame(&m);
            f.source = Some(SourceRef::Borrowed(&source));
            assert!(matches!(
                f.run_with_engine(Some(&mut engine)),
                Err(Error::InvalidJavaBytecode { pc: 3, .. })
            ));
            let Register::Reference(object) = f.get(0).unwrap() else {
                panic!("new-instance must finish before the bad invocation")
            };
            // Even a rejected constructor call follows successful active initialization.
            value_handle(&engine);
            let instance = &engine.java_instances.values[&object];
            assert_eq!(instance.construction, Construction::Allocated);
            assert!(instance.constructed_owners.is_empty());
            assert_eq!(
                instance.fields[&(OWNER.into(), "value".into(), "I".into())],
                Value::Int(0)
            );
        }
    }
}

#[test]
fn random_direct_constructor_preserves_allocated_identity() {
    use crate::java::bootstrap::random;
    let mut e = crate::Engine::new().unwrap();
    let id = crate::java::instances::allocate(&mut e, random::OWNER, "Ljava/util/Random;").unwrap();
    let target = droidvm_apk::dex::MemberReference {
        owner: "Ljava/util/Random;".into(),
        name: "<init>".into(),
        descriptor: "(J)V".into(),
    };
    let m = method(3, &[0x000e]);
    let mut f = frame(&m);
    f.set(0, Register::Reference(id)).unwrap();
    f.set_wide(1, 123).unwrap();
    assert!(f
        .bootstrap_constructor(&mut e, &target, random::OWNER, id, &[0, 1, 2])
        .unwrap());
    assert_eq!(f.get(0).unwrap(), Register::Reference(id));
    assert_eq!(
        e.java_instances.values[&id].construction,
        Construction::Complete
    );
    let control = e.new_java_random(Some(123)).unwrap();
    for _ in 0..5 {
        assert_eq!(
            e.java_random_next_int(id).unwrap(),
            e.java_random_next_int(control).unwrap()
        );
    }
    assert!(f
        .bootstrap_constructor(&mut e, &target, random::OWNER, id, &[0, 1, 2])
        .is_err());
}
