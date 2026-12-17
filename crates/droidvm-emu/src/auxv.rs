// Selected Linux ELF auxiliary entries with Android 16 bionic lookup semantics.
// Sources are bionic libc/bionic/getauxval.cpp and the arm64 UAPI hwcap.h.
// The host's own executable, identity, entropy addresses and CPU are never exposed.
use crate::{clocks, Engine, Error, PAGE};
use unicorn_engine::{Arm64CpuModel, RegisterARM64CP};

const AT_NULL: u64 = 0;
const AT_PAGESZ: u64 = 6;
const AT_FLAGS: u64 = 8;
const AT_PLATFORM: u64 = 15;
const AT_HWCAP: u64 = 16;
const AT_CLKTCK: u64 = 17;
const AT_RANDOM: u64 = 25;
const AT_HWCAP2: u64 = 26;
const ENOENT: u32 = 2;

// The CPU model is selected by Unicorn 2.1.5 (qemu/target/arm/cpu64.c).
// Only advertise extensions of the emulated CPU. EVTSTRM and CPUID also
// require kernel features that this guest has not installed.
fn hwcap(e: &Engine) -> Result<u64, Error> {
    const FP: u64 = 1;
    const ASIMD: u64 = 1 << 1;
    const AES: u64 = 1 << 3;
    const PMULL: u64 = 1 << 4;
    const SHA1: u64 = 1 << 5;
    const SHA2: u64 = 1 << 6;
    const CRC32: u64 = 1 << 7;
    let mut pfr = RegisterARM64CP::new().op0(3).crm(4);
    let mut isar = RegisterARM64CP::new().op0(3).crm(6);
    e.uc.reg_read_arm64_coproc(&mut pfr)?;
    e.uc.reg_read_arm64_coproc(&mut isar)?;
    if e.uc.ctl_get_cpu_model()? != Arm64CpuModel::A72 as i32
        || (pfr.val >> 16) & 0xff != 0
        || isar.val != 0x11120
    {
        return Err(Error::UnsupportedImport(
            "unprofiled ARM64 CPU capabilities".into(),
        ));
    }
    Ok(FP | ASIMD | AES | PMULL | SHA1 | SHA2 | CRC32)
}

#[derive(Clone, Copy)]
pub(crate) struct Vector {
    address: u64,
    count: usize,
}

// The initial guest environment is empty. Its terminating char* is followed
// by the ELF64 (type, value) pairs and their AT_NULL sentinel. libc retains
// the original auxv pointer even if the application later changes environ.
pub(crate) fn environment(e: &mut Engine) -> Result<u64, Error> {
    let caps = hwcap(e)?;
    let platform = e.alloc_data(8, 8)?;
    e.write(platform, b"aarch64\0")?;
    let mut entropy = [0; 16];
    getrandom::getrandom(&mut entropy)
        .map_err(|_| Error::GuestAbort("ELF auxiliary entropy unavailable".into()))?;
    let random = e.alloc_data(16, 16)?;
    e.write(random, &entropy)?;
    let entries = [
        (AT_PAGESZ, PAGE),
        (AT_FLAGS, 0),
        (AT_PLATFORM, platform),
        (AT_HWCAP, caps),
        (AT_CLKTCK, 100),
        (AT_RANDOM, random),
        (AT_HWCAP2, 0),
        (AT_NULL, 0),
    ];
    let envp = e.alloc_data(8 + 16 * entries.len() as u64, 8)?;
    e.write_u64(envp, 0)?;
    let address = envp + 8;
    for (i, (kind, value)) in entries.into_iter().enumerate() {
        let p = address + 16 * i as u64;
        e.write_u64(p, kind)?;
        e.write_u64(p + 8, value)?;
    }
    e.auxv = Some(Vector {
        address,
        count: entries.len(),
    });
    Ok(envp)
}

pub(crate) fn get(e: &mut Engine) -> Result<(), Error> {
    let kind = e.reg(0)?;
    if e.auxv.is_none() {
        e.data_import("environ")?;
    }
    let vector = e
        .auxv
        .ok_or_else(|| Error::Elf("missing auxiliary vector".into()))?;
    for i in 0..vector.count {
        let ptr = vector.address + 16 * i as u64;
        match e.read_u64(ptr)? {
            AT_NULL => {
                // Some normally present Linux entries depend on executable
                // mappings and process credentials we have not modeled yet.
                if matches!(kind,3..=5 | 7 | 9 | 11..=14 | 23 | 31 | 33 | 51) {
                    return Err(Error::UnsupportedImport(format!(
                        "auxiliary vector entry {kind}"
                    )));
                }
                clocks::set_errno(e, ENOENT)?;
                return e.set_ret(0);
            }
            entry if entry == kind => return e.set_ret(e.read_u64(ptr + 8)?),
            _ => {}
        }
    }
    Err(Error::Elf("unterminated auxiliary vector".into()))
}

#[cfg(test)]
#[test]
fn declared_capabilities_execute_in_the_selected_guest_cpu() {
    let mut e = Engine::new().unwrap();
    assert_eq!(hwcap(&e).unwrap(), 0xfb);
    // llvm-mc -triple aarch64 -mattr=+crypto,+crc,+lse
    let words = [
        0x1e6e_1000, // fmov d0,#1.0
        0x4ea0_8401, // add v1.4s,v0.4s,v0.4s
        0x4e28_4802, // aese v2.16b,v0.16b
        0x0ee2_e023, // pmull v3.1q,v1.1d,v2.1d
        0x5e28_0864, // sha1h s4,s3
        0x5e00_4043, // sha256h q3,q2,v0.4s
        0x9ac6_4ca4, // crc32x w4,w5,x6
        0xb821_0002, // ldadd w1,w2,[x0] (LSE, absent)
    ];
    let pc = e.words_stub(&words).unwrap();
    let end = pc + 28;
    e.uc.emu_start(pc, end, 0, 8).unwrap();
    assert_eq!(e.uc.reg_read(crate::RegisterARM64::PC).unwrap(), end);
    let data = e.alloc_data(8, 8).unwrap();
    e.set_ret(data).unwrap();
    assert!(e.uc.emu_start(end, end + 4, 0, 1).is_err());
}

#[cfg(test)]
mod tests;
