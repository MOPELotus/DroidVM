//! Android 16 ART `RegisterNatives`, `jni_internal.cc` lines 2560–2717.
use crate::java::{
    classes::{RuntimeClass, State},
    values::Value,
    Key,
};
use crate::{jni, strings, Engine, RegisterARM64};
use droidvm_apk::dex::{Class, Code, Method};

const PARENT: &str = "test/Parent";
const CHILD: &str = "test/Child";

fn native(name: &str, descriptor: &str, is_static: bool) -> Method {
    Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags: if is_static { 0x109 } else { 0x101 },
        code: None,
    }
}

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    let ordinary = Method {
        name: "shadow".into(),
        descriptor: "()V".into(),
        access_flags: 1,
        code: Some(Code {
            registers: 1,
            incoming: 1,
            outgoing: 0,
            tries: 0,
            exceptions: None,
            units: vec![0x000e],
        }),
    };
    for (name, parent, methods) in [
        (
            PARENT,
            "java/lang/Object",
            vec![native("run", "()V", false), native("shadow", "()V", false)],
        ),
        (CHILD, PARENT, vec![native("run", "(I)V", true), ordinary]),
    ] {
        let class = RuntimeClass::new(Class {
            name: format!("L{name};"),
            parent: Some(format!("L{parent};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods,
        })
        .unwrap();
        e.java_methods.classes.insert(name.into(), class);
    }
    e
}

fn key(class: &str, name: &str, descriptor: &str, is_static: bool) -> Key {
    Key {
        class: class.into(),
        name: name.into(),
        descriptor: descriptor.into(),
        is_static,
    }
}

fn register(e: &mut Engine, owner: &str, entries: &[(&str, &str, u64)]) -> u64 {
    let class = e.intern_class(owner).unwrap();
    let count = entries.len() as u64;
    let table = e.alloc_data(24 * count, 8).unwrap();
    for (i, &(name, descriptor, address)) in entries.iter().enumerate() {
        let entry = table + 24 * i as u64;
        let text = format!("{name}\0{descriptor}\0");
        let start = e.alloc_data(text.len() as u64, 8).unwrap();
        e.write(start, text.as_bytes()).unwrap();
        e.write_u64(entry, start).unwrap();
        e.write_u64(entry + 8, start + name.len() as u64 + 1)
            .unwrap();
        e.write_u64(entry + 16, address).unwrap();
    }
    e.set_ret(123).unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, table).unwrap();
    e.uc.reg_write(RegisterARM64::X3, count).unwrap();
    jni::call(e, 215).unwrap();
    for name in [PARENT, CHILD] {
        assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
    }
    assert!(e.java_methods.ids.is_empty());
    e.reg(0).unwrap()
}

fn check_shadow_error(e: &Engine) {
    let id = jni::pending(e).expect("missing exception");
    let throwable = &e.java_instances.values[&id];
    assert_eq!(throwable.class, "java/lang/NoSuchMethodError");
    let field = (
        "java/lang/Throwable".into(),
        "detailMessage".into(),
        "Ljava/lang/String;".into(),
    );
    let Value::Reference(message) = throwable.fields[&field] else {
        panic!("invalid detailMessage");
    };
    assert_eq!(
        String::from_utf16(&strings::contents(e, message).unwrap()).unwrap(),
        "no native method \"Ltest/Child;.shadow()V\""
    );
}

#[test]
fn lookup_uses_exact_descriptor_and_declaring_class_and_strips_deprecated_bang() {
    let mut e = fixture();
    let inherited = e.words_stub(&[0xd65f_03c0]).unwrap();
    let local = e.words_stub(&[0xd65f_03c0]).unwrap();
    let entries = [("run", "!()V", inherited), ("run", "(I)V", local)];
    assert_eq!(register(&mut e, CHILD, &entries), 0);
    assert_eq!(jni::pending(&e), None);
    assert_eq!(e.java_methods.bindings.len(), 2);
    assert_eq!(
        e.java_methods.bindings[&key(PARENT, "run", "()V", false)],
        inherited
    );
    assert_eq!(
        e.java_methods.bindings[&key(CHILD, "run", "(I)V", true)],
        local
    );
    assert_eq!(e.registry.0.len(), 2);
    assert_eq!(e.registry.0[0].method, "run()V");
    assert_eq!(e.registry.0[1].method, "run(I)V");
}

#[test]
fn inherited_registration_replaces_the_parent_binding_but_retains_both_events() {
    let mut e = fixture();
    let first = e.words_stub(&[0xd65f_03c0]).unwrap();
    let second = e.words_stub(&[0xd65f_03c0]).unwrap();
    assert_ne!(first, second);
    let method = key(PARENT, "run", "()V", false);
    assert_eq!(register(&mut e, PARENT, &[("run", "()V", first)]), 0);
    assert_eq!(e.java_methods.bindings[&method], first);
    assert_eq!(register(&mut e, CHILD, &[("run", "()V", second)]), 0);
    assert_eq!(e.java_methods.bindings.len(), 1);
    assert_eq!(e.java_methods.bindings[&method], second);
    assert_eq!(e.registry.0.len(), 2);
    assert_eq!(e.registry.0[0].site, e.locate(first));
    assert_eq!(e.registry.0[1].site, e.locate(second));
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn local_non_native_method_shadows_the_parent_even_if_already_bound() {
    let mut e = fixture();
    let original = e.words_stub(&[0xd65f_03c0]).unwrap();
    let replacement = e.words_stub(&[0xd65f_03c0]).unwrap();
    assert_eq!(register(&mut e, PARENT, &[("shadow", "()V", original)]), 0);
    assert_eq!(
        register(&mut e, CHILD, &[("shadow", "()V", replacement)]),
        u64::from(u32::MAX)
    );
    check_shadow_error(&e);
    assert_eq!(
        e.pending_registration_failure(),
        Some(crate::RegistrationFailure::NotNative)
    );
    assert_eq!(e.java_methods.bindings.len(), 1);
    assert_eq!(
        e.java_methods.bindings[&key(PARENT, "shadow", "()V", false)],
        original
    );
    assert_eq!(e.registry.0.len(), 1);
}

#[test]
fn registration_commits_the_prefix_and_stops_on_the_first_failure() {
    let mut e = fixture();
    let function = e.words_stub(&[0xd65f_03c0]).unwrap();
    let entries = [
        ("run", "(I)V", function),
        ("shadow", "()V", function),
        ("run", "()V", function),
    ];
    assert_eq!(register(&mut e, CHILD, &entries), u64::from(u32::MAX));
    check_shadow_error(&e);
    assert_eq!(e.java_methods.bindings.len(), 1);
    assert_eq!(
        e.java_methods.bindings[&key(CHILD, "run", "(I)V", true)],
        function
    );
    assert_eq!(e.registry.0.len(), 1);
    assert_eq!(e.registry.0[0].method, "run(I)V");
}

fn loaded_fixture() -> (Engine, u64) {
    use goblin::elf::program_header::{PF_R, PF_X, PT_LOAD};

    let mut bytes = vec![0; 0x3208];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&3_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&183_u16.to_le_bytes());
    bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
    bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
    bytes[52..54].copy_from_slice(&64_u16.to_le_bytes());
    bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());

    // The second and third segments have disjoint byte ranges but map
    // different file pages over the same executable guest page.
    let rx = PF_R | PF_X;
    let loads = [
        (rx, 0x200_u64, 0x200_u64, 11_u64, 32_u64),
        (rx, 0x1200, 0x1200, 8, 8),
        (rx, 0x2300, 0x1300, 8, 8),
        (PF_R, 0x3200, 0x2200, 8, 8),
    ];
    bytes[56..58].copy_from_slice(&(loads.len() as u16).to_le_bytes());
    for (ph, (flags, offset, address, filesz, memsz)) in bytes[64..].chunks_exact_mut(56).zip(loads)
    {
        ph[..4].copy_from_slice(&PT_LOAD.to_le_bytes());
        ph[4..8].copy_from_slice(&flags.to_le_bytes());
        ph[8..16].copy_from_slice(&offset.to_le_bytes());
        ph[16..24].copy_from_slice(&address.to_le_bytes());
        ph[32..40].copy_from_slice(&filesz.to_le_bytes());
        ph[40..48].copy_from_slice(&memsz.to_le_bytes());
        ph[48..56].copy_from_slice(&crate::PAGE.to_le_bytes());
    }
    for offset in [0x1fc, 0x200, 0x204, 0x1200, 0x2304, 0x3200] {
        bytes[offset..offset + 4].copy_from_slice(&0xd65f_03c0_u32.to_le_bytes());
    }
    bytes[0x2200..0x2204].copy_from_slice(&0xd503_201f_u32.to_le_bytes());
    let mut e = fixture();
    crate::elf::load(&mut e, "fixture.so", &bytes).unwrap();
    let base = e.modules.last().unwrap().base;
    (e, base)
}

#[test]
fn verification_requires_a_complete_aligned_instruction_in_executable_file_bytes() {
    let (mut e, base) = loaded_fixture();
    let stub = e.words_stub(&[0xd65f_03c0]).unwrap();
    for address in [
        stub,         // executable, outside any ELF module
        base + 0x1fc, // page prefix before p_vaddr
        base + 0x201, // unaligned
        base + 0x208, // only three file bytes left
        base + 0x20c, // zero-filled memory inside p_memsz
        base + 0x220, // page padding beyond p_memsz
        u64::MAX,
    ] {
        assert_eq!(register(&mut e, CHILD, &[("run", "(I)V", address)]), 0);
        assert!(e.bound_natives().is_err(), "accepted {address:#x}");
    }
    assert_eq!(register(&mut e, CHILD, &[("run", "(I)V", base + 0x204)]), 0);
    assert_eq!(
        e.bound_natives().unwrap().text(),
        "CLASS test.Child\n  NATIVE run(I)V @ fixture.so+0x204\n"
    );
    assert_eq!(e.registry.0.len(), 8);
}

#[test]
fn verification_uses_the_last_load_covering_the_page() {
    let (mut e, base) = loaded_fixture();
    assert_eq!(
        e.read(base + 0x1200, 4).unwrap(),
        0xd503_201f_u32.to_le_bytes()
    );
    assert_eq!(
        register(&mut e, CHILD, &[("run", "(I)V", base + 0x1200)]),
        0
    );
    assert!(e.bound_natives().is_err());
    // The last instruction ends exactly at the replacement segment's file limit.
    assert_eq!(
        register(&mut e, CHILD, &[("run", "(I)V", base + 0x1304)]),
        0
    );
    assert_eq!(e.bound_natives().unwrap().0[0].site, "fixture.so+0x1304");
}

#[test]
fn verification_requires_both_original_and_current_execute_permissions() {
    use unicorn_engine::unicorn_const::Prot;

    fn protect(e: &mut Engine, page: u64, perms: Prot) {
        e.uc.reg_write(RegisterARM64::X0, page).unwrap();
        e.uc.reg_write(RegisterARM64::X1, crate::PAGE).unwrap();
        e.uc.reg_write(
            RegisterARM64::X2,
            u64::from(crate::libc_memory::protection_bits(perms)),
        )
        .unwrap();
        e.dispatch_host_import("mprotect").unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
    }

    let (mut e, base) = loaded_fixture();
    assert_eq!(register(&mut e, CHILD, &[("run", "(I)V", base + 0x200)]), 0);
    assert_eq!(e.bound_natives().unwrap().0.len(), 1);
    protect(&mut e, base, Prot::READ);
    assert!(e.bound_natives().is_err());
    protect(&mut e, base, Prot::EXEC);
    assert_eq!(e.bound_natives().unwrap().0[0].site, "fixture.so+0x200");

    protect(&mut e, base + 0x2000, Prot::READ | Prot::EXEC);
    assert_eq!(
        register(&mut e, CHILD, &[("run", "(I)V", base + 0x2200)]),
        0
    );
    assert!(e.bound_natives().is_err());
}

#[test]
fn absence_is_a_guest_error_only_when_the_hierarchy_is_known() {
    let mut e = fixture();
    let code = e.words_stub(&[0xd65f_03c0]).unwrap();
    assert_eq!(
        register(&mut e, CHILD, &[("absent", "()V", code)]),
        u64::from(u32::MAX)
    );
    let reason = crate::RegistrationFailure::MissingDeclaration;
    assert_eq!(e.pending_registration_failure(), Some(reason));
    let object = jni::pending(&e).unwrap();
    let error = e.onload_context("test.so", crate::Error::UncaughtJavaException { object });
    assert!(
        matches!(error, crate::Error::LibraryOnLoadException { registration: Some(r), .. } if r == reason)
    );
    assert_eq!(
        error.to_string(),
        "test.so JNI_OnLoad left java/lang/NoSuchMethodError pending (RegisterNatives: missing declaration)"
    );
    assert!(!format!("{error:?}").contains("absent"));
    jni::call(&mut e, 16).unwrap();
    assert_eq!(e.pending_registration_failure(), Some(reason));
    assert!(jni::pending(&e).is_some());
    assert!(e.java_methods.bindings.is_empty());
    jni::call(&mut e, 17).unwrap();
    assert!(super::resolve(&mut e, CHILD, "hashCode", "()I").is_err());
    assert!(super::resolve(&mut e, "java/lang/String", "absent", "()V").is_err());
    assert!(jni::pending(&e).is_none());
}
