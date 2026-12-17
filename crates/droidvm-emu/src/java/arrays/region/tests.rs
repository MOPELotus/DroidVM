use crate::java::arrays::{allocate, primitive_bytes};
use crate::{jni, Engine, Error, RegisterARM64, PAGE};
use unicorn_engine::{uc_error, unicorn_const::Prot};

fn region(
    engine: &mut Engine,
    slot: u32,
    object: u64,
    start: u32,
    length: u32,
    buffer: u64,
) -> Result<(), Error> {
    // The ABI only defines the low 32 bits of jsize arguments.
    for (reg, value) in [
        (RegisterARM64::X1, object),
        (RegisterARM64::X2, 0xfeed_face_0000_0000 | u64::from(start)),
        (RegisterARM64::X3, 0xdead_beef_0000_0000 | u64::from(length)),
        (RegisterARM64::X4, buffer),
    ] {
        engine.uc.reg_write(reg, value)?;
    }
    jni::call(engine, slot)
}

#[test]
fn all_primitive_slots_preserve_exact_bytes_and_element_offsets() {
    let mut engine = Engine::new().unwrap();
    let source = engine.alloc_data(16, 8).unwrap();
    let destination = engine.alloc_data(18, 8).unwrap();
    // Noncanonical booleans, high-bit bytes and NaN payloads for float/double.
    let data = [
        0xa5, 0x80, 0xc1, 0x7f, 0x53, 0x16, 0xf8, 0x7f, 0x91, 0x38, 0x29, 0x5d, 0x00, 0x00, 0x00,
        0x80,
    ];
    engine.write(source, &data).unwrap();
    for (get, set, descriptor, width) in [
        (199, 207, "[Z", 1),
        (200, 208, "[B", 1),
        (201, 209, "[C", 2),
        (202, 210, "[S", 2),
        (203, 211, "[I", 4),
        (204, 212, "[J", 8),
        (205, 213, "[F", 4),
        (206, 214, "[D", 8),
    ] {
        let array = allocate(&mut engine, "java/lang/Object", descriptor, 4).unwrap();
        for slot in [get, set] {
            region(&mut engine, slot, array, 4, 1, source).unwrap();
            assert_eq!(
                engine.pending_exception_class(),
                Some("java/lang/ArrayIndexOutOfBoundsException")
            );
            jni::call(&mut engine, 17).unwrap();
            assert_eq!(primitive_bytes(&engine, array).unwrap(), vec![0; 4 * width]);
            assert_eq!(engine.read(source, 16).unwrap(), data);
        }
        region(&mut engine, set, array, 1, 2, source).unwrap();
        let mut expected = vec![0; 4 * width];
        expected[width..3 * width].copy_from_slice(&data[..2 * width]);
        assert_eq!(
            primitive_bytes(&engine, array).unwrap(),
            expected,
            "{descriptor}"
        );
        assert_eq!(engine.read(source, 16).unwrap(), data);

        // Read through the last element. Both guard bytes must survive.
        engine.write(destination, &[0xcc; 18]).unwrap();
        region(&mut engine, get, array, 2, 2, destination + 1).unwrap();
        let mut output = [0xcc; 18];
        output[1..=2 * width].copy_from_slice(&expected[2 * width..]);
        assert_eq!(
            engine.read(destination, 18).unwrap(),
            output,
            "{descriptor}"
        );
        assert_eq!(primitive_bytes(&engine, array).unwrap(), expected);
    }
}

#[test]
fn array_checks_precede_bounds_and_bounds_precede_buffer_access() {
    let mut engine = Engine::new().unwrap();
    let array = allocate(&mut engine, "java/lang/Object", "[B", 3).unwrap();
    let boolean = allocate(&mut engine, "java/lang/Object", "[Z", 3).unwrap();
    let nested = allocate(&mut engine, "java/lang/Object", "[[B", 3).unwrap();
    for slot in [200, 208] {
        for wrong in [0, boolean, nested] {
            for start in [0, u32::MAX] {
                assert!(matches!(
                    region(&mut engine, slot, wrong, start, 0, 0),
                    Err(Error::JniContext(_))
                ));
            }
        }
        for (start, length) in [
            (u32::MAX, 0),
            (0, u32::MAX),
            (4, 0),
            (3, 1),
            (2, 2),
            (2, i32::MAX as u32),
            (i32::MAX as u32, 1),
        ] {
            region(&mut engine, slot, array, start, length, 0).unwrap();
            let exception = jni::pending(&engine).unwrap();
            assert_eq!(
                engine.pending_exception_class(),
                Some("java/lang/ArrayIndexOutOfBoundsException")
            );
            assert!(matches!(
                region(&mut engine, slot, array, 0, 0, 0),
                Err(Error::JniContext(_))
            ));
            jni::call(&mut engine, 16).unwrap();
            let which = if slot == 200 { "src" } else { "dst" };
            let message = format!("java.lang.ArrayIndexOutOfBoundsException: byte[] offset={} length={} {which}.length=3\n", start as i32, length as i32);
            assert!(crate::stdio::captured_stderr(&engine).ends_with(message.as_bytes()));
            assert_eq!(jni::pending(&engine), Some(exception));
            jni::call(&mut engine, 17).unwrap();
        }
        assert!(matches!(
            region(&mut engine, slot, array, 2, 1, 0),
            Err(Error::JniContext(_))
        ));
        region(&mut engine, slot, array, 3, 0, 0).unwrap();
        region(&mut engine, slot, array, 3, 0, u64::MAX).unwrap();
    }
    assert_eq!(primitive_bytes(&engine, array).unwrap(), &[0; 3]);
}

#[test]
fn cross_page_permission_errors_leave_both_destinations_untouched() {
    let mut engine = Engine::new().unwrap();
    let array = allocate(&mut engine, "java/lang/Object", "[B", 4).unwrap();
    let page = 0x7900_0000;
    let buffer = page + PAGE - 2;
    engine
        .uc
        .mem_map(page, PAGE * 2, Prot::READ | Prot::WRITE)
        .unwrap();
    engine.write(buffer, b"abcd").unwrap();
    engine
        .uc
        .mem_protect(page + PAGE, PAGE, Prot::READ)
        .unwrap();
    region(&mut engine, 208, array, 0, 4, buffer).unwrap();
    assert_eq!(primitive_bytes(&engine, array).unwrap(), b"abcd");
    engine.write(buffer, b"XY").unwrap();
    assert!(matches!(
        region(&mut engine, 200, array, 0, 4, buffer),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    assert_eq!(engine.read(buffer, 4).unwrap(), b"XYcd");
    engine
        .uc
        .mem_protect(page + PAGE, PAGE, Prot::WRITE)
        .unwrap();
    assert!(matches!(
        region(&mut engine, 208, array, 0, 4, buffer),
        Err(Error::Unicorn(uc_error::READ_PROT))
    ));
    assert_eq!(primitive_bytes(&engine, array).unwrap(), b"abcd");
    region(&mut engine, 200, array, 0, 4, buffer).unwrap();
    engine
        .uc
        .mem_protect(page + PAGE, PAGE, Prot::READ)
        .unwrap();
    assert_eq!(engine.read(buffer, 4).unwrap(), b"abcd");
}
