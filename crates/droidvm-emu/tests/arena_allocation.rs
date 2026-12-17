use droidvm_emu::{Engine, Error};

#[test]
fn invalid_requests_leave_cursors_unchanged() {
    let mut engine = Engine::new().unwrap();
    for (len, align) in [(0, 8), (1, 0), (1, 3), (u64::MAX, 8), (1, 1 << 63)] {
        assert!(matches!(
            engine.alloc_data(len, align),
            Err(Error::Allocation(_))
        ));
        assert!(matches!(
            engine.alloc_code(len, align),
            Err(Error::Allocation(_))
        ));
    }
    assert_eq!(engine.alloc_data(1, 8).unwrap(), 0x6000_0000);
    // Engine::new reserves its return instruction first.
    assert_eq!(engine.alloc_code(4, 4).unwrap(), 0x5000_0004);
}

#[test]
fn data_cannot_enter_object_region_and_code_cannot_enter_data_region() {
    let mut engine = Engine::new().unwrap();
    assert!(engine.alloc_data(0x0800_0001, 8).is_err());
    assert!(engine.alloc_code(0x1000_0000, 4).is_err());
    assert_eq!(engine.alloc_data(16, 4096).unwrap(), 0x6000_0000);
    assert_eq!(engine.alloc_code(16, 4096).unwrap(), 0x5000_1000);
}

#[test]
fn successful_allocations_are_aligned_disjoint_and_writable() {
    let mut engine = Engine::new().unwrap();
    let a = engine.alloc_data(17, 1).unwrap();
    let b = engine.alloc_data(9, 16).unwrap();
    assert_eq!(a % 8, 0);
    assert_eq!(b % 16, 0);
    assert!(b >= a + 17);
    engine.write(a, &[1; 17]).unwrap();
    engine.write(b, &[2; 9]).unwrap();
    assert_eq!(engine.read(a, 17).unwrap(), vec![1; 17]);
    assert_eq!(engine.read(b, 9).unwrap(), vec![2; 9]);
}

#[test]
fn object_size_overflow_and_capacity_fail_without_consuming_objects() {
    let mut engine = Engine::new().unwrap();
    for len in [usize::MAX, 0x0800_0000] {
        assert!(matches!(engine.new_object(len), Err(Error::Allocation(_))));
    }
    let empty = engine.new_object(0).unwrap();
    let object = engine.new_object(17).unwrap();
    assert_eq!(empty, 0x6800_0000);
    assert_eq!(object, empty + 16);
    assert_eq!(engine.object_len(object).unwrap(), 17);
    assert_eq!(engine.read(object + 8, 8 + 17).unwrap(), vec![0; 25]);
    assert_eq!(engine.new_object(1).unwrap(), object + 48);
}

#[test]
fn standalone_object_map_starts_in_object_region_and_checks_capacity() {
    let mut map = droidvm_emu::ObjectMap::default();
    assert!(droidvm_emu::jni::new_object(&mut map, usize::MAX).is_err());
    assert_eq!(
        droidvm_emu::jni::new_object(&mut map, 1).unwrap(),
        0x6800_0000
    );
}
