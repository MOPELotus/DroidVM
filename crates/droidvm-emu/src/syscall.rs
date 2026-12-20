//! Android `AArch64` bionic wrappers and Linux SVC entry. No host syscall forwarding.
mod credentials;
mod futex;
mod getdents;
mod madvise;
mod mappings;
pub(crate) mod newfstatat;
pub(crate) mod stat;
pub(crate) mod statfs;
pub use statfs::FilesystemStatistics;

pub(crate) struct FilePage {
    bytes: std::sync::Arc<[u8]>,
    offset: usize,
    shared: bool,
}
#[cfg(test)]
mod priority_tests;
use crate::{Engine, Error, RegisterARM64};

#[derive(Clone, Copy)]
pub(crate) enum Abi {
    Libc,
    Raw,
}

impl Abi {
    pub(crate) fn failure(self, e: &mut Engine, errno: u32) -> Result<(), Error> {
        match self {
            Self::Libc => crate::clocks::failure(e, errno),
            Self::Raw => e.set_ret(0u64.wrapping_sub(u64::from(errno))),
        }
    }
}

// Unicorn qemu/target/arm/cpu.h EXCP_SWI. The saved PC already points
// beyond SVC. Do not accidentally handle a BRK or an undefined instruction.
pub(crate) fn interrupt(
    e: &mut Engine,
    exception: u32,
    gate: &crate::scheduler::ResumeGate,
) -> Result<u64, Error> {
    let pc = e.uc.reg_read(RegisterARM64::PC)?;
    let fail = || Error::Execution {
        source: unicorn_engine::uc_error::EXCEPTION,
        pc,
        location: e.locate(pc),
    };
    if exception != 2 {
        return Err(fail());
    }
    let site = pc.checked_sub(4).ok_or_else(fail)?;
    let mut word = [0; 4];
    // Instruction fetch can come from execute-only guest memory.
    e.uc.mem_read(site, &mut word)?;
    if u32::from_le_bytes(word) != 0xd400_0001 {
        return Err(fail());
    }
    let id = u64::from(e.reg(8)? as u32);
    match dispatch(e, id, 0, Abi::Raw, site) {
        // Replay the SVC instruction to consume the saved wait result.
        Err(Error::ThreadBlocked(address)) => {
            gate.park(e, crate::scheduler::Wait::Mutex(address), site)
        }
        result => result.map(|()| pc),
    }
}

pub fn supports(name: &str) -> bool {
    matches!(
        name,
        "syscall"
            | "getpriority"
            | "getpid"
            | "getppid"
            | "getresuid"
            | "getresgid"
            | "getuid"
            | "geteuid"
            | "getgid"
            | "getegid"
            | "gettid"
            | "madvise"
            | "mmap"
            | "mmap64"
            | "mprotect"
            | "munmap"
    )
}

pub fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let number = match name {
        "getpriority" => 141,
        "getpid" => 172,
        "getppid" => 173,
        "getresuid" => 148,
        "getresgid" => 149,
        "getuid" => 174,
        "geteuid" => 175,
        "getgid" => 176,
        "getegid" => 177,
        "gettid" => 178,
        "munmap" => 215,
        "mmap" | "mmap64" => 222,
        "mprotect" => 226,
        "madvise" => 233,
        "syscall" => engine.reg(0)?, // wrapper ABI: syscall number is x0, not x8
        _ => return Err(Error::UnsupportedImport(name.into())),
    };
    let site = engine.uc.reg_read(RegisterARM64::X30)?;
    dispatch(
        engine,
        number,
        u32::from(name == "syscall"),
        Abi::Libc,
        site,
    )
}

fn dispatch(engine: &mut Engine, number: u64, base: u32, abi: Abi, site: u64) -> Result<(), Error> {
    if std::env::var_os("DROIDVM_TRACE").is_some() {
        eprintln!("ARM64 syscall {number}");
    }
    let value = match number {
        61 => return getdents::call(engine, base, abi),
        // Android common 6.12 include/uapi/asm-generic/unistd.h:270,404.
        98 => return futex::call(engine, base, abi),
        23..=25 | 29 | 46 | 48 | 56 | 57 | 62..=68 | 82 | 83 => {
            return crate::files::syscall(engine, number, base, abi)
        }
        43 => {
            let pointer = engine.reg(base)?;
            let buffer = engine.reg(base + 1)?;
            let path = engine.read_cstr(pointer)?;
            return statfs::publish(engine, &path, buffer, abi);
        }
        78 => return newfstatat::readlink(engine, base + 1, abi),
        79 => {
            let dir = engine.reg(base)? as i32;
            let pointer = engine.reg(base + 1)?;
            let flags = engine.reg(base + 3)? as u32;
            return match newfstatat::resolve(engine, dir, pointer, flags)? {
                newfstatat::Resolution::Errno(errno) => abi.failure(engine, errno),
                // A descriptor stat needs inode attributes this VM cannot
                // produce; it must not return a zeroed record.
                newfstatat::Resolution::Path(path) => {
                    let buffer = engine.reg(base + 2)?;
                    let node = newfstatat::lookup(
                        engine,
                        &path,
                        flags & newfstatat::AT_SYMLINK_NOFOLLOW != 0,
                    )?;
                    return stat::publish(engine, node, buffer, abi);
                }
                newfstatat::Resolution::Descriptor(_) => Err(Error::UnsupportedSyscall {
                    number,
                    location: engine.locate(site),
                }),
            };
        }
        // Android common 6.12 asm-generic/unistd.h:318–321.
        113 => return crate::clocks::query(engine, "clock_gettime", base, abi),
        114 => return crate::clocks::query(engine, "clock_getres", base, abi),
        141 => return getpriority(engine, base, abi, site),
        148 | 149 => return credentials::publish(engine, number, base, abi),
        172 => engine.process_id,
        176 | 177 if engine.application_gid.is_some() => engine.application_gid.unwrap(),
        174 | 175 => engine
            .application_uid
            .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?,
        178 => engine.current_tid,
        215 => return mappings::unmap(engine, base, abi),
        222 => return mappings::map(engine, base, abi),
        226 => return mappings::protect(engine, base, abi),
        233 => return madvise::call(engine, base, abi),
        _ => {
            return Err(Error::UnsupportedSyscall {
                number,
                location: engine.locate(site),
            })
        }
    };
    engine.set_ret(u64::from(value))
}

// Android bionic getpriority.cpp converts the kernel value only in the
// named wrapper. A successful nice of -1 must leave the caller's errno alone.
fn getpriority(e: &mut Engine, base: u32, abi: Abi, site: u64) -> Result<(), Error> {
    match e.reg(base)? as u32 {
        0 => {}
        // No guest process group or user-wide task enumeration yet.
        1 | 2 => {
            return Err(Error::UnsupportedSyscall {
                number: 141,
                location: e.locate(site),
            })
        }
        _ => return abi.failure(e, 22),
    }
    let who = e.reg(base + 1)? as u32;
    let tid = if who == 0 { e.current_tid } else { who };
    let Some(nice) = crate::pthread::nice(e, tid) else {
        return abi.failure(e, 3);
    };
    if matches!(abi, Abi::Libc) && base == 0 {
        e.set_ret(u64::from(i32::from(nice) as u32))
    } else {
        e.set_ret((20 - i32::from(nice)) as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Module;

    fn identity_paths(e: &mut Engine, name: &str, number: u64) -> [Result<u64, Error>; 3] {
        assert!(supports(name));
        let named = call(e, name).and_then(|()| e.reg(0));
        e.set_ret(number).unwrap();
        let wrapper = call(e, "syscall").and_then(|()| e.reg(0));
        let site = e.words_stub(&[0xd400_0001]).unwrap();
        e.uc.reg_write(RegisterARM64::PC, site + 4).unwrap();
        e.uc.reg_write(RegisterARM64::X8, number).unwrap();
        let raw = interrupt(e, 2, &crate::scheduler::ResumeGate::default()).and_then(|_| e.reg(0));
        [named, wrapper, raw]
    }

    #[test]
    fn application_identity_requires_binding_on_all_paths() {
        let mut e = Engine::new().unwrap();
        let queries = [("getuid", 174), ("geteuid", 175)];
        for (name, number) in queries {
            for result in identity_paths(&mut e, name, number) {
                assert!(matches!(result, Err(Error::DeviceProfile(_))));
            }
        }
        e.configure_application_uid(1_010_123).unwrap();
        for (name, number) in queries {
            for result in identity_paths(&mut e, name, number) {
                assert_eq!(result.unwrap(), 1_010_123);
            }
        }
        for (name, number) in [("getppid", 173), ("getgid", 176), ("getegid", 177)] {
            for result in identity_paths(&mut e, name, number) {
                assert!(matches!(
                    result,
                    Err(Error::UnsupportedSyscall { number: n, .. }) if n == number
                ));
            }
        }
    }

    #[test]
    fn process_id_is_stable_while_thread_id_follows_guest_context() {
        let mut engine = Engine::new().unwrap();
        call(&mut engine, "getpid").unwrap();
        let pid = engine.reg(0).unwrap();
        assert_ne!(pid, 0);
        call(&mut engine, "gettid").unwrap();
        assert_eq!(engine.reg(0).unwrap(), pid);
        crate::tls::install_test_context(&mut engine, 2);
        for result in identity_paths(&mut engine, "gettid", 178) {
            assert_eq!(result.unwrap(), 2);
        }
        for result in identity_paths(&mut engine, "getpid", 172) {
            assert_eq!(result.unwrap(), pid);
        }
    }

    #[test]
    fn wrapper_uses_x0_and_unknown_syscalls_fail_with_number_and_location() {
        let mut engine = Engine::new().unwrap();
        engine.uc.reg_write(RegisterARM64::X8, 999).unwrap();
        engine.set_ret(178).unwrap();
        call(&mut engine, "syscall").unwrap();
        assert_eq!(engine.reg(0).unwrap(), u64::from(engine.current_tid));
        engine.set_ret(999).unwrap();
        assert!(matches!(
            call(&mut engine, "syscall"),
            Err(Error::UnsupportedSyscall { number: 999, .. })
        ));
    }

    #[test]
    fn guest_wrapper_and_direct_import_return_the_same_identity() {
        let mut engine = Engine::new().unwrap();
        let wrapper = engine.import_stub("syscall").unwrap();
        let direct = engine.import_stub("gettid").unwrap();
        for (function, number) in [(wrapper, 178), (direct, 999)] {
            engine.uc.reg_write(RegisterARM64::X20, function).unwrap();
            let words = [
                0xa9bf_7bfd,
                0xd280_0000 | (number << 5),
                0xd63f_0280,
                0xaa00_03f3, // blr x20; mov x19,x0
                0xd280_00c0,
                0xf2a0_0020,
                0xa8c1_7bfd,
                0xd65f_03c0,
            ];
            let base = engine.words_stub(&words).unwrap();
            engine.export("JNI_OnLoad", base);
            engine
                .run_onload(&Module {
                    name: "syscall.so".into(),
                    base,
                    size: 32,
                })
                .unwrap();
            assert_eq!(
                engine.uc.reg_read(RegisterARM64::X19).unwrap(),
                u64::from(engine.current_tid)
            );
        }
    }
}

#[cfg(test)]
mod svc_tests;
