//! DEX 23x reference array access. Check stored values through aget-object itself.
use super::*;
use crate::{java::arrays, Engine};
use Register::{Reference, Uninitialized, Word};

const GET: [u16; 2] = [0x0046, 0x0201]; // aget-object v0, v1, v2
const PUT: [u16; 2] = [0x004d, 0x0201]; // aput-object v0, v1, v2

fn execute(
    engine: &mut Engine,
    op: [u16; 2],
    registers: [Register; 3],
) -> Result<[Register; 3], Error> {
    let m = method(3, &[op[0], op[1], 0x000e]);
    let mut f = frame(&m);
    f.registers.copy_from_slice(&registers);
    let result = f.run_with_engine(Some(engine));
    if result.is_err() || op[0] as u8 == 0x4d {
        assert_eq!(f.registers, registers);
    }
    assert_eq!(result?, Returned::Void);
    Ok(f.registers.try_into().unwrap())
}

fn load(engine: &mut Engine, id: u64, index: u32) -> Register {
    let registers = execute(engine, GET, [Uninitialized, Reference(id), Word(index)]).unwrap();
    assert_eq!(&registers[1..], &[Reference(id), Word(index)]);
    registers[0]
}

fn store(engine: &mut Engine, id: u64, index: u32, value: Register) -> Result<(), Error> {
    execute(engine, PUT, [value, Reference(id), Word(index)]).map(|_| ())
}

#[test]
fn object_elements_keep_vm_identity_and_both_null_encodings() {
    let mut engine = Engine::new().unwrap();
    let array = arrays::allocate(&mut engine, "Example", "[Ljava/lang/Object;", 2).unwrap();
    let text = engine.new_string("sample").unwrap();
    let mirror = engine.intern_class("java/lang/Object").unwrap();
    let bytes = arrays::allocate(&mut engine, "Example", "[B", 1).unwrap();
    assert_eq!(load(&mut engine, array, 1), Reference(0));
    for value in [text, mirror, bytes, array] {
        store(&mut engine, array, 1, Reference(value)).unwrap();
        assert_eq!(load(&mut engine, array, 1), Reference(value));
        assert_eq!(load(&mut engine, array, 0), Reference(0));
    }
    for null in [Word(0), Reference(0)] {
        store(&mut engine, array, 1, Reference(text)).unwrap();
        store(&mut engine, array, 1, null).unwrap();
        assert_eq!(load(&mut engine, array, 1), Reference(0));
    }
}

#[test]
fn byte_matrix_accepts_only_byte_rows_or_null() {
    let mut engine = Engine::new().unwrap();
    let matrix = arrays::allocate(&mut engine, "Example", "[[B", 2).unwrap();
    let row = arrays::allocate(&mut engine, "Example", "[B", 3).unwrap();
    store(&mut engine, matrix, 0, Reference(row)).unwrap();
    for descriptor in ["[Z", "[S", "[[B", "[Ljava/lang/Object;"] {
        let other = arrays::allocate(&mut engine, "Example", descriptor, 3).unwrap();
        assert!(
            store(&mut engine, matrix, 0, Reference(other)).is_err(),
            "{descriptor}"
        );
        assert_eq!(load(&mut engine, matrix, 0), Reference(row));
    }
    assert_eq!(load(&mut engine, matrix, 1), Reference(0));
    store(&mut engine, matrix, 0, Word(0)).unwrap();
    assert_eq!(load(&mut engine, matrix, 0), Reference(0));
}

#[test]
fn reference_row_covariance_follows_the_runtime_component_type() {
    let mut engine = Engine::new().unwrap();
    let lists = arrays::allocate(&mut engine, "Example", "[[Ljava/util/List;", 1).unwrap();
    let concrete = arrays::allocate(&mut engine, "Example", "[[Ljava/util/ArrayList;", 1).unwrap();
    let row = arrays::allocate(&mut engine, "Example", "[Ljava/util/ArrayList;", 1).unwrap();
    let general = arrays::allocate(&mut engine, "Example", "[Ljava/util/List;", 1).unwrap();
    store(&mut engine, lists, 0, Reference(row)).unwrap();
    assert_eq!(load(&mut engine, lists, 0), Reference(row));
    store(&mut engine, concrete, 0, Reference(row)).unwrap();
    assert!(store(&mut engine, concrete, 0, Reference(general)).is_err());
    assert_eq!(load(&mut engine, concrete, 0), Reference(row));
}

#[test]
fn operands_are_read_before_aliasing_destinations_are_written() {
    let mut engine = Engine::new().unwrap();
    let array = arrays::allocate(&mut engine, "Example", "[Ljava/lang/Object;", 1).unwrap();
    let text = engine.new_string("element").unwrap();
    let regs = [Uninitialized, Reference(array), Word(0)];
    store(&mut engine, array, 0, Reference(text)).unwrap();
    let on_array = execute(&mut engine, [0x0146, 0x0201], regs).unwrap();
    assert_eq!(on_array, [Uninitialized, Reference(text), Word(0)]);
    let on_index = execute(&mut engine, [0x0246, 0x0201], regs).unwrap();
    assert_eq!(on_index, [Uninitialized, Reference(array), Reference(text)]);
    // aput-object v1, v1, v2 stores a self-reference.
    execute(&mut engine, [0x014d, 0x0201], regs).unwrap();
    assert_eq!(load(&mut engine, array, 0), Reference(array));
}

#[test]
fn invalid_operands_do_not_change_the_array_or_clobber_the_destination() {
    let mut engine = Engine::new().unwrap();
    let array = arrays::allocate(&mut engine, "Example", "[Ljava/lang/Object;", 1).unwrap();
    let primitive = arrays::allocate(&mut engine, "Example", "[I", 1).unwrap();
    let text = engine.new_string("retained").unwrap();
    store(&mut engine, array, 0, Reference(text)).unwrap();
    for op in [GET, PUT] {
        for (target, index) in [
            (Reference(array), Word(u32::MAX)),
            (Reference(array), Word(1)),
            (Reference(array), Reference(0)),
            (Reference(array), Uninitialized),
            (Reference(0), Word(0)),
            (Word(0), Word(0)),
            (Word(1), Word(0)),
            (Reference(123), Word(0)),
            (Reference(primitive), Word(0)),
            (Reference(text), Word(0)),
        ] {
            assert!(execute(&mut engine, op, [Reference(array), target, index]).is_err());
            assert_eq!(load(&mut engine, array, 0), Reference(text));
        }
        for bad in [[op[0] | 0x0300, op[1]], [op[0], 0x0203], [op[0], 0x0301]] {
            assert!(execute(
                &mut engine,
                bad,
                [Reference(array), Reference(array), Word(0)]
            )
            .is_err());
            assert_eq!(load(&mut engine, array, 0), Reference(text));
        }
    }
    for value in [Word(1), Reference(123), Uninitialized] {
        assert!(store(&mut engine, array, 0, value).is_err());
        assert_eq!(load(&mut engine, array, 0), Reference(text));
    }
}
