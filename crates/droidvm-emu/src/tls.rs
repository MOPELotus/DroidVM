//! `AArch64` main-thread bootstrap and native TLS storage, not complete libc initialization.
//! Pinned field layouts: profiles/android-36/thread-record-layout.json.
use crate::{libc_memory, Engine, Error, RegisterARM64, PAGE, TLS_BASE};
use unicorn_engine::unicorn_const::Prot;

#[cfg(test)]
const THREAD_SIZE: u64 = 824;
const ERRNO_OFFSET: u64 = 768;
pub(crate) const MAIN_THREAD: u64 = 0x7f11_0000;
const EMPTY_DTV: u64 = 0x7f11_1000;
const DTV_GENERATION: u64 = EMPTY_DTV + 16;
pub(crate) const TCB_SIZE: u64 = 88;
pub(crate) const NATIVE_TLS_SIZE: u64 = 12200;
const MAIN_NATIVE_TLS: u64 = TLS_BASE - 24 + TCB_SIZE;

pub(crate) fn initialize_main_bootstrap(e: &mut Engine) -> Result<(), Error> {
    // Anonymous mappings are zeroed, matching the static main_thread / zero_dtv objects.
    // PT_TLS admission is rejected, so no module template is silently omitted.
    let mapping = crate::thread_mapping::allocate_at(
        e,
        TLS_BASE - 24 - crate::thread_mapping::GUARD_SIZE,
        0,
        crate::thread_mapping::GUARD_SIZE,
    )?;
    e.uc.mem_map(MAIN_THREAD, PAGE, Prot::READ | Prot::WRITE)?;
    e.uc.mem_map(EMPTY_DTV, PAGE, Prot::READ)?;
    e.write_u32(MAIN_THREAD + 16, e.current_tid)?;
    e.write_u32(MAIN_THREAD + 20, e.process_id & 0x7fff_ffff)?;
    e.write_u64(TLS_BASE + 8, MAIN_THREAD)?;
    e.write_u64(TLS_BASE, DTV_GENERATION)?;
    // A static const empty DTV is shared; mutating it is not a way to allocate TLS.
    // Selected main late/final fields; argv/auxv and signal delivery remain absent.
    crate::pthread_attr::initialize(e, MAIN_THREAD + 24)?;
    e.write_u32(MAIN_THREAD + 24, 4)?; // main inherits scheduling
    e.write_u64(MAIN_THREAD + 40, 0)?; // reported stack_size is computed at getattr time
    e.write_u64(MAIN_THREAD + 48, 0)?; // main has no stack guard
    e.write_u64(MAIN_THREAD + 168, mapping.base)?;
    e.write_u64(MAIN_THREAD + 176, mapping.size)?;
    e.write_u64(MAIN_THREAD + 184, mapping.writable)?;
    e.write_u64(MAIN_THREAD + 192, mapping.writable_size)?;
    if mapping.static_tls != TLS_BASE - 24 {
        return Err(Error::Allocation("main static TLS layout mismatch".into()));
    }
    link_native_tls(e, TLS_BASE, MAIN_THREAD, MAIN_NATIVE_TLS)?;
    crate::thread_list::add(e, MAIN_THREAD)
}
pub(crate) fn initialize_child(e: &mut Engine, raw_tcb: u64, record: u64) -> Result<u64, Error> {
    let tp = raw_tcb + 24;
    e.write_u64(tp + 8, record)?;
    e.write_u64(tp, DTV_GENERATION)?;
    let guard = match e.imports.get("__stack_chk_guard") {
        Some(&ptr) => e.read_u64(ptr)?,
        None => e.initial_stack_guard,
    };
    e.write_u64(tp + 40, guard)?;
    link_native_tls(e, tp, record, raw_tcb + TCB_SIZE)?;
    Ok(tp)
}
fn link_native_tls(e: &mut Engine, tp: u64, record: u64, native: u64) -> Result<(), Error> {
    // __init_bionic_tls_ptrs: both record pointers and negative slot -1 reference
    // the same objects. The TCB object begins 24 bytes before TP (slot -3).
    e.write_u64(record + 760, native)?;
    e.write_u64(record + 776, tp - 24)?;
    e.write_u64(tp - 8, native)
}
pub(crate) fn key_data(e: &Engine, index: usize) -> Result<u64, Error> {
    if index >= 130 {
        return Err(Error::Allocation(
            "native TLS key index out of range".into(),
        ));
    }
    native_field(e, index as u64 * 16, 16)
}

// Android 16 bionic_tls.h: 130 key_data entries precede locale_t.
// See profiles/android-36/thread-record-layout.json.
pub(crate) fn locale(e: &Engine) -> Result<u64, Error> {
    native_field(e, 2080, 8)
}
fn native_field(e: &Engine, offset: u64, size: u64) -> Result<u64, Error> {
    let tp = e.uc.reg_read(RegisterARM64::TPIDR_EL0)?;
    let slot = tp
        .checked_sub(8)
        .ok_or_else(|| Error::Allocation("negative TLS slot underflow".into()))?;
    let native = u64::from_le_bytes(libc_memory::read(e, slot, 8)?.try_into().unwrap());
    if native == 0 {
        return Err(Error::Allocation(
            "current TCB has no native bionic_tls".into(),
        ));
    }
    let address = native
        .checked_add(offset)
        .ok_or_else(|| Error::Allocation("native TLS field address overflow".into()))?;
    address
        .checked_add(size)
        .ok_or_else(|| Error::Allocation("native TLS field range overflow".into()))?;
    Ok(address)
}
pub(crate) fn current_thread(e: &Engine) -> Result<u64, Error> {
    let tp = e.uc.reg_read(RegisterARM64::TPIDR_EL0)?;
    let slot = tp
        .checked_add(8)
        .ok_or_else(|| Error::Allocation("TCB address overflow".into()))?;
    let pointer = u64::from_le_bytes(libc_memory::read(e, slot, 8)?.try_into().unwrap());
    if pointer == 0 {
        return Err(Error::Allocation(
            "current TCB has no thread descriptor".into(),
        ));
    }
    Ok(pointer)
}
pub(crate) fn errno_address(e: &Engine) -> Result<u64, Error> {
    current_thread(e)?
        .checked_add(ERRNO_OFFSET)
        .ok_or_else(|| Error::Allocation("native errno address overflow".into()))
}

// Logical-context fixture only. No production API creates a thread this way.
#[cfg(test)]
pub(crate) fn install_test_context(e: &mut Engine, tid: u32) -> (u64, u64) {
    let record = e.alloc_data(THREAD_SIZE, 8).unwrap();
    let tcb = e.alloc_data(88, 8).unwrap();
    let native = e.alloc_data(NATIVE_TLS_SIZE, 8).unwrap();
    let tp = tcb + 24;
    e.write_u32(record + 16, tid).unwrap();
    e.write_u32(record + 20, e.process_id).unwrap();
    e.write_u64(tp + 8, record).unwrap();
    e.write_u64(tp, DTV_GENERATION).unwrap();
    link_native_tls(e, tp, record, native).unwrap();
    e.uc.reg_write(RegisterARM64::TPIDR_EL0, tp).unwrap();
    e.current_tid = tid;
    (record, tp)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Module;
    use unicorn_engine::uc_error;

    #[test]
    fn bootstrap_thread_pointer_negative_slots_and_empty_dtv_match_pinned_layout() {
        let mut e = Engine::new().unwrap();
        assert_eq!(current_thread(&e).unwrap(), MAIN_THREAD);
        assert_ne!(MAIN_THREAD, u64::from(e.current_tid));
        assert_eq!(e.read(MAIN_THREAD + 16, 4).unwrap(), 1_u32.to_le_bytes());
        assert_eq!(e.read(MAIN_THREAD + 20, 4).unwrap(), 1_u32.to_le_bytes());
        assert_eq!(e.read(TLS_BASE - 24, 16).unwrap(), [0; 16]);
        assert_eq!(e.read_u64(TLS_BASE - 8).unwrap(), MAIN_NATIVE_TLS);
        assert_eq!(e.read_u64(TLS_BASE).unwrap(), DTV_GENERATION);
        assert_eq!(e.read(EMPTY_DTV, 24).unwrap(), [0; 24]);
        assert_eq!(e.read(MAIN_THREAD + 24, 4).unwrap(), 4_u32.to_le_bytes());
        assert_eq!(e.read(MAIN_THREAD + 28, 52).unwrap(), [0; 52]);
        assert_eq!(e.read_u64(MAIN_THREAD + 168).unwrap(), 0x7f0f_c000);
        assert_eq!(e.read_u64(MAIN_THREAD + 176).unwrap(), 45056);
        assert_eq!(e.read_u64(MAIN_THREAD + 184).unwrap(), 0x7f10_0000);
        assert_eq!(e.read_u64(MAIN_THREAD + 192).unwrap(), 12288);
        assert_eq!(e.read_u64(MAIN_THREAD + 760).unwrap(), MAIN_NATIVE_TLS);
        assert_eq!(e.read_u64(MAIN_THREAD + 776).unwrap(), TLS_BASE - 24);
        assert_eq!(
            e.read(MAIN_NATIVE_TLS, NATIVE_TLS_SIZE as usize).unwrap(),
            vec![0; NATIVE_TLS_SIZE as usize]
        );
        assert!(matches!(
            libc_memory::write(&mut e, EMPTY_DTV, &[1]),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
    }
    #[test]
    fn errno_and_self_follow_actual_tcb_across_context_changes_without_a_tid_registry() {
        let mut e = Engine::new().unwrap();
        let first = errno_address(&e).unwrap();
        crate::clocks::set_errno(&mut e, 77).unwrap();
        let (record, tp) = install_test_context(&mut e, 2);
        assert_eq!(current_thread(&e).unwrap(), record);
        assert_eq!(errno_address(&e).unwrap(), record + 768);
        assert_eq!(e.read(record + 768, 4).unwrap(), [0; 4]);
        crate::clocks::set_errno(&mut e, 22).unwrap();
        assert_eq!(e.read(first, 4).unwrap(), 77_u32.to_le_bytes());
        // Identity comes from TP, not the host bookkeeping number.
        e.current_tid = 1;
        assert_eq!(current_thread(&e).unwrap(), record);
        assert_eq!(e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap(), tp);
        e.uc.reg_write(RegisterARM64::TPIDR_EL0, TLS_BASE).unwrap();
        assert_eq!(errno_address(&e).unwrap(), first);
        assert_eq!(current_thread(&e).unwrap(), MAIN_THREAD);
    }
    #[test]
    fn invalid_tcb_and_errno_storage_permissions_fail_explicitly() {
        let mut e = Engine::new().unwrap();
        e.uc.reg_write(RegisterARM64::TPIDR_EL0, 0).unwrap();
        assert!(matches!(
            current_thread(&e),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
        e.uc.reg_write(RegisterARM64::TPIDR_EL0, u64::MAX).unwrap();
        assert!(matches!(current_thread(&e), Err(Error::Allocation(_))));
        e.uc.reg_write(RegisterARM64::TPIDR_EL0, TLS_BASE).unwrap();
        e.write_u64(TLS_BASE + 8, 0).unwrap();
        assert!(matches!(current_thread(&e), Err(Error::Allocation(_))));
        e.write_u64(TLS_BASE + 8, MAIN_THREAD).unwrap();
        e.uc.mem_protect(MAIN_THREAD, PAGE, Prot::READ).unwrap();
        assert_eq!(errno_address(&e).unwrap(), MAIN_THREAD + 768);
        assert!(matches!(
            crate::clocks::set_errno(&mut e, 22),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(e.read(MAIN_THREAD + 768, 4).unwrap(), [0; 4]);
    }
    #[test]
    fn real_arm64_self_and_errno_agree_with_mrs_native_field_and_errno_store() {
        let mut e = Engine::new().unwrap();
        for (r, name) in [
            (RegisterARM64::X20, "pthread_self"),
            (RegisterARM64::X21, "__errno"),
        ] {
            let addr = e.import_stub(name).unwrap();
            e.uc.reg_write(r, addr).unwrap();
        }
        let base = e
            .words_stub(&[
                0xa9bf_7bfd, // stp x29,x30,[sp,#-16]!
                0xd53b_d048, // mrs x8,tpidr_el0
                0xf940_0516, // ldr x22,[x8,#8]
                0xd63f_0280,
                0xaa00_03f7, // blr x20; mov x23,x0
                0xd63f_02a0,
                0xaa00_03f8, // blr x21; mov x24,x0
                0x5280_09a9,
                0xb900_0009, // mov w9,#77; str w9,[x0]
                0xb943_02d9, // ldr w25,[x22,#768]
                0xd280_00c0,
                0xf2a0_0020,
                0xa8c1_7bfd,
                0xd65f_03c0,
            ])
            .unwrap();
        e.export("JNI_OnLoad", base);
        e.run_onload(&Module {
            name: "native-tcb.so".into(),
            base,
            size: 56,
        })
        .unwrap();
        assert_eq!(e.uc.reg_read(RegisterARM64::X22).unwrap(), MAIN_THREAD);
        assert_eq!(e.uc.reg_read(RegisterARM64::X23).unwrap(), MAIN_THREAD);
        assert_eq!(
            e.uc.reg_read(RegisterARM64::X24).unwrap(),
            MAIN_THREAD + 768
        );
        assert_eq!(e.uc.reg_read(RegisterARM64::X25).unwrap(), 77);
    }
}
