use super::*;
use crate::java::arrays;
use crate::Engine;

const CALLER: &str = "java/lang/Object";

fn invoke(e: &mut Engine, owner: &str, opcode: u16, receiver: u64) -> Result<u64, Error> {
    let src = bootstrap_method_source(owner, "clone", "Ljava/lang/Object;", "L");
    let mut method = ordinary(
        "(Ljava/lang/Object;)Ljava/lang/Object;",
        1,
        1,
        &[opcode, 0, 0, 0x000c, 0x0011],
    );
    method.code.as_mut().unwrap().outgoing = 1;
    let result = execute_static(
        CALLER,
        &method,
        Some(&src),
        &[Register::Reference(receiver)],
        Some(e),
    )?;
    let Returned::Reference(id) = result else {
        panic!("expected reference")
    };
    Ok(id)
}

#[test]
fn clone_preserves_covariant_runtime_type_and_shares_only_the_elements() {
    let mut e = Engine::new().unwrap();
    let source = arrays::allocate(&mut e, CALLER, "[[B", 2).unwrap();
    let child = e.new_byte_array(&[42]).unwrap();
    arrays::put_reference(&mut e, source, 0, child).unwrap();
    for op in [0x106e, 0x0174] {
        let copy = invoke(&mut e, "[Ljava/lang/Object;", op, source).unwrap();
        assert_ne!(copy, source);
        assert_eq!(arrays::descriptor(&e, copy), Some("[[B"));
        assert_eq!(arrays::get_reference(&e, copy, 0).unwrap(), child);
        assert_eq!(arrays::get_reference(&e, copy, 1).unwrap(), 0);
        arrays::put_reference(&mut e, copy, 0, 0).unwrap();
        assert_eq!(arrays::get_reference(&e, source, 0).unwrap(), child);
    }
}

#[test]
fn primitive_clones_are_independent_and_reject_invalid_dispatch() {
    let mut e = Engine::new().unwrap();
    let source = e.new_byte_array(&[0xff, 0, 0x80]).unwrap();
    for op in [0x106e, 0x0174] {
        let copy = invoke(&mut e, "[B", op, source).unwrap();
        assert_eq!(arrays::primitive_bytes(&e, copy).unwrap(), &[0xff, 0, 0x80]);
        arrays::byte_slice_mut(&mut e, copy).unwrap()[0] = 1;
        assert_eq!(arrays::primitive_bytes(&e, source).unwrap()[0], 0xff);
        assert!(invoke(&mut e, "[I", op, source).is_err());
        assert!(matches!(
            invoke(&mut e, "[B", op, 0),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
    assert!(invoke(&mut e, "[B", 0x1072, source).is_err());
}
