// Android 16 SystemProperties::Get / ReadMutablePropertyValue copy the
// terminating byte but exclude it from the return value.
use super::Store;
use crate::{clocks, Engine, Error, Module, RegisterARM64, PAGE};
use unicorn_engine::{uc_error, unicorn_const::Prot};

const GET: &str = "__system_property_get";

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    e.properties = Store::device_fixture();
    clocks::set_errno(&mut e, 71).unwrap();
    e
}

fn key(e: &mut Engine, name: &str) -> u64 {
    let ptr = e.alloc_data(name.len() as u64 + 1, 1).unwrap();
    e.write(ptr, name.as_bytes()).unwrap();
    e.write(ptr + name.len() as u64, &[0]).unwrap();
    ptr
}

fn get(e: &mut Engine, name: u64, out: u64) -> Result<u64, Error> {
    e.set_ret(name)?;
    e.uc.reg_write(RegisterARM64::X1, out)?;
    e.dispatch_host_import(GET)?;
    e.reg(0)
}

fn assert_errno_unchanged(e: &Engine) {
    let cell = clocks::errno_cell(e).unwrap();
    assert_eq!(e.read(cell, 4).unwrap(), 71_u32.to_le_bytes());
}

#[test]
fn device_sdk_and_missing_property_leave_surrounding_bytes_and_errno_intact() {
    let mut e = fixture();
    let sdk = key(&mut e, "ro.build.version.sdk");
    let missing = key(
        &mut e,
        "test.property.with.no.definition.in.the.device.profile",
    );
    let buffer = e.alloc_data(5, 1).unwrap();
    e.write(buffer, &[0xa5; 5]).unwrap();
    assert_eq!(get(&mut e, sdk, buffer + 1).unwrap(), 2);
    assert_eq!(e.read(buffer, 5).unwrap(), [0xa5, b'3', b'6', 0, 0xa5]);
    assert_errno_unchanged(&e);
    assert_eq!(get(&mut e, missing, buffer + 1).unwrap(), 0);
    assert_eq!(e.read(buffer, 5).unwrap(), [0xa5, 0, b'6', 0, 0xa5]);
    assert_errno_unchanged(&e);
}

#[test]
fn output_requires_only_the_value_and_terminator_to_be_writable() {
    let mut e = fixture();
    let sdk = key(&mut e, "ro.build.version.sdk");
    let missing = key(&mut e, "test.unset");
    let page = 0x7900_0000;
    e.uc.mem_map(page, PAGE, Prot::READ | Prot::WRITE).unwrap();
    let end = page + PAGE;
    assert_eq!(get(&mut e, sdk, end - 3).unwrap(), 2);
    assert_eq!(e.read(end - 3, 3).unwrap(), b"36\0");
    assert!(matches!(
        get(&mut e, sdk, end - 2),
        Err(Error::Unicorn(uc_error::WRITE_UNMAPPED))
    ));
    assert_eq!(e.read(end - 3, 3).unwrap(), b"36\0");
    e.write(end - 1, &[0xa5]).unwrap();
    assert_eq!(get(&mut e, missing, end - 1).unwrap(), 0);
    assert_eq!(e.read(end - 1, 1).unwrap(), [0]);
    assert!(matches!(
        get(&mut e, end, page),
        Err(Error::Unicorn(uc_error::READ_UNMAPPED))
    ));
    e.uc.mem_protect(page, PAGE, Prot::READ).unwrap();
    for name in [sdk, missing] {
        assert!(matches!(
            get(&mut e, name, page),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
    }
}

#[test]
fn arm64_property_get_receives_name_and_destination_and_returns_abi_length() {
    let mut e = fixture();
    let function = e.import_stub(GET).unwrap();
    let output = e.alloc_data(24, 8).unwrap();
    e.write(output, &[0xa5; 24]).unwrap();
    let name = key(&mut e, "ro.product.cpu.abi");
    e.uc.reg_write(RegisterARM64::X20, function).unwrap();
    e.uc.reg_write(RegisterARM64::X21, output).unwrap();
    e.uc.reg_write(RegisterARM64::X22, name).unwrap();
    let words = [
        0xa9bf_7bfd, // stp x29,x30,[sp,#-16]!
        0xaa16_03e0, // mov x0,x22
        0xaa15_03e1, // mov x1,x21
        0xd63f_0280, // blr x20
        0xf900_0aa0, // str x0,[x21,#16]
        0xd280_00c0, // JNI 1.6
        0xf2a0_0020,
        0xa8c1_7bfd,
        0xd65f_03c0,
    ];
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload(&Module {
        name: "properties.so".into(),
        base,
        size: words.len() as u64 * 4,
    })
    .unwrap();
    assert_eq!(e.read_u64(output + 16).unwrap(), 9);
    assert_eq!(e.read(output, 11).unwrap(), b"arm64-v8a\0\xa5");
    assert_errno_unchanged(&e);
}

#[test]
fn configured_processors_share_the_read_only_sysfs_snapshot() {
    let mut e = fixture();
    let path = std::str::from_utf8(super::POSSIBLE).unwrap();
    let ptr = key(&mut e, path);
    for name in ["sysconf", "get_nprocs_conf"] {
        e.set_ret(0xdead_beef_0000_0060).unwrap();
        e.dispatch_host_import(name).unwrap();
        assert_eq!(e.reg(0).unwrap(), 8);
    }
    e.set_ret(0x61).unwrap();
    assert!(matches!(
        e.dispatch_host_import("sysconf"),
        Err(Error::UnsupportedImport(_))
    ));
    assert_eq!(
        crate::files::access_path(&e, super::POSSIBLE, 4).unwrap(),
        Ok(())
    );
    assert_eq!(
        crate::files::access_path(&e, super::POSSIBLE, 2).unwrap(),
        Err(13)
    );
    e.set_ret(ptr).unwrap();
    e.uc.reg_write(RegisterARM64::X1, 0).unwrap();
    e.dispatch_host_import("open").unwrap();
    let fd = e.reg(0).unwrap();
    let out = e.alloc_data(8, 1).unwrap();
    for n in [4, 0] {
        e.set_ret(fd).unwrap();
        e.uc.reg_write(RegisterARM64::X1, out).unwrap();
        e.uc.reg_write(RegisterARM64::X2, 8).unwrap();
        e.dispatch_host_import("read").unwrap();
        assert_eq!(e.reg(0).unwrap(), n);
        assert_eq!(e.read(out, 4).unwrap(), b"0-7\n");
    }
    assert_errno_unchanged(&e);
}

#[test]
fn cpu_count_is_required_and_never_derived_from_the_host() {
    let mut e = Engine::new().unwrap();
    assert!(matches!(
        e.dispatch_host_import("get_nprocs_conf"),
        Err(Error::DeviceProfile(_))
    ));
    assert!(e.properties.possible().is_err());
    let mut device: serde_json::Value =
        serde_json::from_slice(include_bytes!("../../../../device/device.json")).unwrap();
    for n in [0, -1, 65536, 1] {
        device["cpu"]["cores"] = n.into();
        let store = Store::from_device(&serde_json::to_vec(&device).unwrap());
        if n == 1 {
            assert_eq!(store.unwrap().possible().unwrap(), b"0\n");
        } else {
            assert!(store.is_err());
        }
    }
}

#[test]
fn display_properties_use_the_native_store_with_separate_values() {
    let mut e = fixture();
    e.configure_display_properties(Some(420), Some(480))
        .unwrap();
    let out = e.alloc_data(4, 1).unwrap();
    for (name, expected) in [
        ("ro.sf.lcd_density", b"420\0"),
        ("qemu.sf.lcd_density", b"480\0"),
    ] {
        let ptr = key(&mut e, name);
        assert_eq!(get(&mut e, ptr, out).unwrap(), 3);
        assert_eq!(e.read(out, 4).unwrap(), *expected);
    }
    assert_errno_unchanged(&e);
}

#[test]
fn unknown_display_properties_leave_native_output_untouched_until_bound() {
    let mut e = fixture();
    let out = e.alloc_data(4, 1).unwrap();
    e.write(out, &[0xaa; 4]).unwrap();
    for name in ["ro.sf.lcd_density", "qemu.sf.lcd_density"] {
        let ptr = key(&mut e, name);
        assert!(matches!(
            get(&mut e, ptr, out),
            Err(Error::DeviceProfile(_))
        ));
        assert_eq!(e.read(out, 4).unwrap(), [0xaa; 4]);
    }
    e.configure_display_properties(None, None).unwrap();
    let ptr = key(&mut e, "ro.sf.lcd_density");
    assert_eq!(get(&mut e, ptr, out).unwrap(), 0);
    assert_eq!(e.read(out, 4).unwrap(), [0, 0xaa, 0xaa, 0xaa]);
}

#[test]
fn hardware_timeout_snapshot_distinguishes_unknown_absent_and_explicit() {
    for (input, expected, bytes) in [
        (None, 1, &b"\0"[..]),
        (Some(3), 3, &b"3\0"[..]),
        (Some(-2), -2, &b"-2\0"[..]),
    ] {
        let mut e = fixture();
        let ptr = key(&mut e, "ro.hw_timeout_multiplier");
        let out = e.alloc_data(4, 1).unwrap();
        e.write(out, &[0xaa; 4]).unwrap();
        assert!(get(&mut e, ptr, out).is_err());
        assert!(e.hardware_timeout_multiplier().is_err());
        assert_eq!(e.read(out, 4).unwrap(), [0xaa; 4]);
        e.configure_hardware_timeout(input).unwrap();
        assert!(e.configure_hardware_timeout(Some(9)).is_err());
        assert_eq!(e.hardware_timeout_multiplier().unwrap(), expected);
        assert_eq!(get(&mut e, ptr, out).unwrap(), bytes.len() as u64 - 1);
        assert_eq!(e.read(out, bytes.len()).unwrap(), bytes);
        assert_errno_unchanged(&e);
    }
}

#[test]
fn low_ram_build_inputs_gate_the_activity_manager_override() {
    for (low, force, debug, expected) in [
        (Some(true), None, None, Some(true)),
        (Some(false), Some(true), Some(false), Some(false)),
        (None, Some(true), Some(true), Some(true)),
        (None, None, Some(true), Some(false)),
        (None, None, None, None),
    ] {
        let mut e = Engine::new().unwrap();
        let mut device: serde_json::Value =
            serde_json::from_str(include_str!("../../../../device/device.json")).unwrap();
        device["configLowRam"] = low.into();
        device["debugForceLowRam"] = force.into();
        e.properties = Store::from_device(&serde_json::to_vec(&device).unwrap()).unwrap();
        assert_eq!(
            e.properties.text("ro.config.low_ram"),
            low.map(|v| if v { "true" } else { "false" })
        );
        crate::jni::start_main(&mut e).unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        e.configure_application_uid(10_000).unwrap();
        e.configure_ipc_cache_flags(crate::IpcCacheFlags {
            application_shared_memory_enabled: Some(false),
            pic_isolate_cache_by_uid: Some(false),
            pic_isolated_cache_statistics: Some(false),
            ..Default::default()
        })
        .unwrap();
        if let Some(debug) = debug {
            e.configure_build_debuggable(debug).unwrap();
        }
        match expected {
            Some(value) => assert_eq!(e.is_low_ram_device().unwrap(), value),
            None => assert!(
                matches!(e.is_low_ram_device(), Err(Error::DeviceProfile(msg)) if msg.contains("IS_DEBUGGABLE"))
            ),
        }
    }
}
