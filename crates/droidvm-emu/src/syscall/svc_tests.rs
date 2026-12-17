// Linux AArch64 SVC ABI. Synthetic guest code never invokes host syscalls.
use crate::{clocks, jni, tls, Engine, Error, Module};
use unicorn_engine::uc_error;

const SVC: u32 = 0xd400_0001; // svc #0
const GETPID: u32 = 0xd280_1588; // mov x8,#172
const GETTID: u32 = 0xd280_1648; // mov x8,#178

fn program(e: &mut Engine, body: &[u32]) -> Module {
    let mut words = body.to_vec();
    words.extend([0xd280_00c0, 0xf2a0_0020, 0xd65f_03c0]); // return JNI_VERSION_1_6
    let base = e.words_stub(&words).unwrap();
    e.export("JNI_OnLoad", base);
    Module {
        name: "svc.so".into(),
        base,
        size: words.len() as u64 * 4,
    }
}

fn assert_unhooked(e: &mut Engine) {
    // Without the VM's execution hooks Unicorn itself must reject a raw trap.
    let pc = e.words_stub(&[GETPID, SVC]).unwrap();
    assert_eq!(e.uc.emu_start(pc, pc + 8, 0, 0), Err(uc_error::EXCEPTION));
}

#[test]
fn svc_uses_x8_and_resumes_after_each_instruction_on_the_calling_thread() {
    let mut e = Engine::new().unwrap();
    tls::install_test_context(&mut e, 7);
    jni::install_jvm(&mut e).unwrap();
    jni::install_env(&mut e).unwrap();
    let module = program(
        &mut e,
        &[
            0xd280_7ce0, // mov x0,#999 (not the syscall number)
            GETPID,
            SVC,
            0xaa00_03f3, // mov x19,x0
            GETTID,
            SVC,
            0xaa00_03f4, // mov x20,x0
        ],
    );
    e.run_onload(&module).unwrap();
    assert_eq!(e.reg(19).unwrap(), u64::from(e.process_id));
    assert_eq!(e.reg(20).unwrap(), 7);
    assert_ne!(e.reg(19).unwrap(), e.reg(20).unwrap());
    assert_unhooked(&mut e);
}

#[test]
fn raw_madvise_uses_x0_for_address_and_returns_negative_errno_without_touching_tls() {
    let mut e = Engine::new().unwrap();
    clocks::set_errno(&mut e, 71).unwrap();
    let module = program(
        &mut e,
        &[
            0xd280_0020, // mov x0,#1 (unaligned)
            0xd282_0001, // mov x1,#4096
            0xd280_0082, // mov x2,#4 (MADV_DONTNEED)
            0xd280_1d28, // mov x8,#233
            SVC,
            0xaa00_03f3, // mov x19,x0
        ],
    );
    e.run_onload(&module).unwrap();
    assert_eq!(e.reg(19).unwrap() as i64, -22);
    let cell = clocks::errno_cell(&e).unwrap();
    assert_eq!(e.read(cell, 4).unwrap(), 71_u32.to_le_bytes());
}

#[test]
fn unknown_number_is_a_host_diagnostic_and_does_not_execute_the_next_instruction() {
    let mut e = Engine::new().unwrap();
    let module = program(
        &mut e,
        &[
            0xd280_0013, // mov x19,#0
            0xd280_7ce8, // mov x8,#999
            SVC,
            0x9100_0673, // add x19,x19,#1
        ],
    );
    assert!(matches!(
        e.run_onload(&module),
        Err(Error::UnsupportedSyscall { number: 999, .. })
    ));
    assert_eq!(e.reg(19).unwrap(), 0);
    assert_unhooked(&mut e);
}

#[test]
fn breakpoint_and_undefined_instruction_do_not_dispatch_the_number_in_x8() {
    let mut e = Engine::new().unwrap();
    for trap in [0xd420_0000, 0] {
        // brk #0, udf #0
        let module = program(&mut e, &[GETPID, trap]);
        assert!(matches!(
            e.run_onload(&module),
            Err(Error::Execution { .. })
        ));
        assert_unhooked(&mut e);
        let next = program(&mut e, &[GETPID, SVC, 0xaa00_03f3]);
        e.run_onload(&next).unwrap();
        assert_eq!(e.reg(19).unwrap(), u64::from(e.process_id));
    }
}

#[test]
fn raw_dup_seek_and_pread_share_the_open_file_but_not_the_pread_position() {
    let mut e = Engine::new().unwrap();
    let fd = e.descriptors.open_snapshot(0, b"abcdef".to_vec()).unwrap();
    assert_eq!(fd, 3);
    let buf = e.alloc_data(8, 8).unwrap();
    e.uc.reg_write(crate::RegisterARM64::X22, buf).unwrap();
    clocks::set_errno(&mut e, 71).unwrap();
    let module = program(
        &mut e,
        &[
            0xd280_0060, // mov x0,#3
            0xd280_02e8, // mov x8,#23 (dup)
            SVC,
            0xaa00_03f3, // mov x19,x0
            0xd280_0041, // mov x1,#2
            0xd280_0002, // mov x2,#0 (SEEK_SET)
            0xd280_07c8, // mov x8,#62 (lseek)
            SVC,
            0xaa00_03f4, // mov x20,x0
            0xaa13_03e0, // mov x0,x19
            0xaa16_03e1, // mov x1,x22
            0xd280_0062, // mov x2,#3
            0xd280_0003, // mov x3,#0
            0xd280_0868, // mov x8,#67 (pread64)
            SVC,
            0xaa00_03f5, // mov x21,x0
        ],
    );
    e.run_onload(&module).unwrap();
    assert_eq!(e.reg(19).unwrap(), 4);
    assert_eq!(e.reg(20).unwrap(), 2);
    assert_eq!(e.reg(21).unwrap(), 3);
    assert_eq!(e.read(buf, 3).unwrap(), b"abc");
    assert_eq!(e.descriptors.snapshot_position(fd), Some(2));
    assert_eq!(e.descriptors.snapshot_position(4), Some(2));
    assert_eq!(
        e.read(clocks::errno_cell(&e).unwrap(), 4).unwrap(),
        71_u32.to_le_bytes()
    );
    assert_unhooked(&mut e);
}

#[cfg(target_os = "linux")]
#[test]
fn futex_timeout_replays_svc_or_libc_import_and_preserves_their_distinct_errno_abis() {
    use crate::RegisterARM64;
    for raw in [false, true] {
        let mut e = Engine::new().unwrap();
        let word = e.alloc_data(4, 4).unwrap();
        e.write_u32(word, 7).unwrap();
        let ts = e.alloc_data(16, 8).unwrap();
        e.write_u64(ts, 0).unwrap();
        e.write_u64(ts + 8, 1_000_000).unwrap();
        clocks::set_errno(&mut e, 71).unwrap();
        e.uc.reg_write(RegisterARM64::X20, word).unwrap();
        e.uc.reg_write(RegisterARM64::X21, ts).unwrap();
        let module = if raw {
            program(
                &mut e,
                &[
                    0xaa14_03e0, // mov x0,x20
                    0xd280_1001, // mov x1,#128 (FUTEX_WAIT_PRIVATE)
                    0xd280_00e2, // mov x2,#7
                    0xaa15_03e3, // mov x3,x21
                    0xd280_0c48, // mov x8,#98
                    SVC,
                    0xaa00_03f3, // mov x19,x0
                ],
            )
        } else {
            let wrapper = e.import_stub("syscall").unwrap();
            e.uc.reg_write(RegisterARM64::X22, wrapper).unwrap();
            program(
                &mut e,
                &[
                    0xa9bf_7bfd, // stp x29,x30,[sp,#-16]!
                    0xd280_0c40, // mov x0,#98
                    0xaa14_03e1, // mov x1,x20
                    0xd280_1002, // mov x2,#128
                    0xd280_00e3, // mov x3,#7
                    0xaa15_03e4, // mov x4,x21
                    0xd63f_02c0, // blr x22
                    0xaa00_03f3, // mov x19,x0
                    0xa8c1_7bfd, // ldp x29,x30,[sp],#16
                ],
            )
        };
        let start = crate::cond_deadline::now().unwrap();
        e.run_onload(&module).unwrap();
        assert!(crate::cond_deadline::now().unwrap() - start >= 1_000_000);
        assert_eq!(e.reg(19).unwrap() as i64, if raw { -110 } else { -1 });
        let errno: u32 = if raw { 71 } else { 110 };
        assert_eq!(
            e.read(clocks::errno_cell(&e).unwrap(), 4).unwrap(),
            errno.to_le_bytes()
        );
        assert!(!e.scheduler.has_timers());
        assert!(!e.scheduler.is_blocked(e.current_tid));
        assert_unhooked(&mut e);
    }
}

fn invoke_clock(
    e: &mut Engine,
    raw: bool,
    number: u64,
    id: u64,
    address: u64,
) -> Result<i64, Error> {
    use crate::RegisterARM64;
    e.uc.reg_write(RegisterARM64::X20, number).unwrap();
    e.uc.reg_write(RegisterARM64::X21, id).unwrap();
    e.uc.reg_write(RegisterARM64::X22, address).unwrap();
    let module = if raw {
        program(
            e,
            &[
                0xaa14_03e8, // mov x8,x20
                0xaa15_03e0, // mov x0,x21
                0xaa16_03e1, // mov x1,x22
                SVC,
                0xaa00_03f3,
            ],
        )
    } else {
        let wrapper = e.import_stub("syscall").unwrap();
        e.uc.reg_write(RegisterARM64::X23, wrapper).unwrap();
        program(
            e,
            &[
                0xa9bf_7bfd,
                0xaa14_03e0, // mov x0,x20
                0xaa15_03e1, // mov x1,x21
                0xaa16_03e2, // mov x2,x22
                0xd63f_02e0, // blr x23
                0xaa00_03f3,
                0xa8c1_7bfd,
            ],
        )
    };
    e.run_onload(&module)?;
    Ok(e.reg(19)? as i64)
}

#[test]
fn clock_syscalls_bind_to_guest_time_and_keep_abi_specific_errno() {
    use std::time::Duration;
    for raw in [true, false] {
        let mut e = Engine::new().unwrap();
        let ts = e.alloc_data(24, 8).unwrap();
        let cell = clocks::errno_cell(&e).unwrap();
        clocks::set_errno(&mut e, 71).unwrap();
        e.write(ts, &[0xa5; 24]).unwrap();
        assert!(matches!(
            invoke_clock(&mut e, raw, 113, 1, ts),
            Err(Error::Clock(_))
        ));
        assert_eq!(e.read(ts, 24).unwrap(), [0xa5; 24]);
        let wall = Duration::new(1_650_000_001, 999_999_999);
        let mono = Duration::new(42, 123);
        e.configure_clock(wall, mono).unwrap();
        for (id, time) in [
            (0, wall),
            (5, wall),
            (0xffff_ffff_0000_0001, mono),
            (4, mono),
            (6, mono),
            (7, mono),
        ] {
            assert_eq!(invoke_clock(&mut e, raw, 113, id, ts).unwrap(), 0);
            assert_eq!(e.read_u64(ts).unwrap(), time.as_secs());
            assert_eq!(e.read_u64(ts + 8).unwrap(), u64::from(time.subsec_nanos()));
        }
        assert_eq!(invoke_clock(&mut e, raw, 114, 1, 0).unwrap(), 0);
        assert!(matches!(
            invoke_clock(&mut e, raw, 114, 1, ts),
            Err(Error::Clock(_))
        ));
        e.configure_clock_resolution(Duration::from_nanos(1), Duration::from_millis(4))
            .unwrap();
        for (id, ns) in [(1, 1), (5, 4_000_000)] {
            assert_eq!(invoke_clock(&mut e, raw, 114, id, ts).unwrap(), 0);
            assert_eq!(e.read_u64(ts).unwrap(), 0);
            assert_eq!(e.read_u64(ts + 8).unwrap(), ns);
        }
        assert_eq!(e.read(cell, 4).unwrap(), 71_u32.to_le_bytes());
        let before = e.read(ts, 24).unwrap();
        assert_eq!(&before[16..], &[0xa5; 8]);
        for (number, id, pointer, errno) in [
            (113, 0, 0, 14_u32),
            (114, 1, u64::MAX, 14),
            (113, 10, ts, 22),
            (114, 10, 0, 22),
        ] {
            let value = invoke_clock(&mut e, raw, number, id, pointer).unwrap();
            assert_eq!(value, if raw { -i64::from(errno) } else { -1 });
            assert_eq!(
                e.read(cell, 4).unwrap(),
                if raw { 71_u32 } else { errno }.to_le_bytes()
            );
            assert_eq!(e.read(ts, 24).unwrap(), before);
        }
        assert_unhooked(&mut e);
    }
}
