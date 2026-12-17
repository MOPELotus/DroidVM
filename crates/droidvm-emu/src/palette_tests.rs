//! Android 16 `palette_android.cc` lines 47–58 and 81–99.
use crate::{clocks, Engine, Error, RegisterARM64};
use unicorn_engine::{uc_error, unicorn_const::Prot};

const HIGH: u64 = 0xdead_beef_0000_0000;

fn query(e: &mut Engine, tid: u64, out: u64) -> Result<u32, Error> {
    e.uc.reg_write(RegisterARM64::X0, tid)?;
    e.uc.reg_write(RegisterARM64::X1, out)?;
    e.dispatch_host_import("PaletteSchedGetPriority")?;
    Ok(e.reg(0)? as u32)
}

fn check_output(e: &Engine, base: u64, priority: i32, errno: u32) {
    let mut expected = [0xa5; 12];
    expected[4..8].copy_from_slice(&priority.to_le_bytes());
    assert_eq!(e.read(base, 12).unwrap(), expected);
    let cell = clocks::errno_cell(e).unwrap();
    assert_eq!(e.read(cell, 4).unwrap(), errno.to_le_bytes());
}

#[test]
fn every_nice_value_maps_to_one_managed_priority_and_clears_previous_errno() {
    let mut e = Engine::new().unwrap();
    let base = e.alloc_data(12, 8).unwrap();
    let tid = u64::from(e.current_tid);
    // HAL_PRIORITY_URGENT_DISPLAY is -8. Nice -7 also falls through to 10.
    for nice in -20..=19 {
        let priority = match nice {
            -20..=-7 => 10,
            -6 => 9,
            -5 => 8,
            -4..=-3 => 7,
            -2..=-1 => 6,
            0..=9 => 5,
            10..=12 => 4,
            13..=15 => 3,
            16..=18 => 2,
            19 => 1,
            _ => unreachable!(),
        };
        e.pthreads.main_nice = nice;
        for who in [HIGH, HIGH | tid] {
            e.write(base, &[0xa5; 12]).unwrap();
            clocks::set_errno(&mut e, 3).unwrap();
            assert_eq!(query(&mut e, who, base + 4).unwrap(), 0, "nice={nice}");
            check_output(&e, base, priority, 0);
        }
    }
}

#[test]
fn missing_thread_writes_normal_priority_and_reports_esrch() {
    let mut e = Engine::new().unwrap();
    let base = e.alloc_data(12, 8).unwrap();
    e.pthreads.main_nice = -1;
    for who in [HIGH | 0x2a, u64::MAX] {
        e.write(base, &[0xa5; 12]).unwrap();
        clocks::set_errno(&mut e, 77).unwrap();
        assert_eq!(query(&mut e, who, base + 4).unwrap(), 1);
        check_output(&e, base, 5, 3);
    }
}

#[test]
fn priority_store_faults_on_null_and_read_only_guest_memory() {
    let mut e = Engine::new().unwrap();
    let page = 0x7900_0000;
    e.uc.mem_map(page, crate::PAGE, Prot::READ).unwrap();
    for who in [0, 42] {
        assert!(matches!(
            query(&mut e, who, 0),
            Err(Error::Unicorn(uc_error::WRITE_UNMAPPED))
        ));
        assert!(matches!(
            query(&mut e, who, page),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
    }
    assert_eq!(e.read(page, 4).unwrap(), [0; 4]);
}

#[test]
fn arm64_entry_reaches_palette_through_an_import_stub() {
    let mut e = Engine::new().unwrap();
    e.pthreads.main_nice = -1;
    let output = e.alloc_data(4, 4).unwrap();
    let target = e.import_stub("PaletteSchedGetPriority").unwrap();
    e.uc.reg_write(RegisterARM64::X19, target).unwrap();
    e.uc.reg_write(RegisterARM64::X20, output).unwrap();
    let words = [
        0xaa1e_03f5, // mov x21,x30
        0xaa1f_03e0, // mov x0,xzr
        0xaa14_03e1, // mov x1,x20
        0xd63f_0260, // blr x19
        0xaa00_03f6, // mov x22,x0
        0xd280_00c0,
        0xf2a0_0020, // return JNI_VERSION_1_6
        0xd65f_02a0, // ret x21
    ];
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload(&crate::Module {
        name: "priority.so".into(),
        base,
        size: words.len() as u64 * 4,
    })
    .unwrap();
    assert_eq!(e.reg(22).unwrap(), 0);
    assert_eq!(e.read(output, 4).unwrap(), 6_i32.to_le_bytes());
}
