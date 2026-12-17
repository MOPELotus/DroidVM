use droidvm_emu::{Engine, Error, Module};

#[test]
fn rejects_invalid_spans_without_consuming_address_space() {
    let mut engine = Engine::new().unwrap();
    for span in [0, 0x0100_0000, u64::MAX] {
        assert!(matches!(engine.reserve_module(span), Err(Error::Elf(_))));
    }
    assert_eq!(engine.reserve_module(1).unwrap(), 0x4000_0000);
}

#[test]
fn reports_mapping_failure_and_leaves_guard_unmapped() {
    let mut engine = Engine::new().unwrap();
    let base = engine.reserve_module(1).unwrap();
    assert!(matches!(engine.reserve_module(1), Err(Error::Unicorn(_))));
    assert!(engine.read(base + 0x1000, 1).is_err());
}

#[test]
fn module_slots_cannot_overlap_code_arena() {
    let mut engine = Engine::new().unwrap();
    for index in 0..16 {
        let base = engine.reserve_module(0x00ff_f000).unwrap();
        assert_eq!(base, 0x4000_0000 + index * 0x0100_0000);
        engine
            .push_module(Module {
                name: format!("module{index}"),
                base,
                size: 0x00ff_f000,
            })
            .unwrap();
    }
    assert!(matches!(engine.reserve_module(1), Err(Error::Elf(_))));
}
