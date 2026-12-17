//! Bionic primary stack/static-TLS mapping for the admitted no-PT_TLS module set.
//! Source: Android 16 `__allocate_thread_mapping` and `StaticTlsLayout`; no MTE yet.
use crate::{tls, Engine, Error, PAGE};
use unicorn_engine::unicorn_const::Prot;

pub(crate) const GUARD_SIZE: u64 = 16384;
pub(crate) const STATIC_TLS_SIZE: u64 = (tls::TCB_SIZE + tls::NATIVE_TLS_SIZE + 7) & !7;
const MAX_MAPPING: u64 = 128 * 1024 * 1024; // Per-mapping VM resource bound.
pub(crate) struct Mapping {
    pub(crate) base: u64,
    pub(crate) size: u64,
    pub(crate) writable: u64,
    pub(crate) writable_size: u64,
    pub(crate) static_tls: u64,
}
fn invalid(message: &str) -> Error {
    Error::Allocation(message.into())
}
pub(crate) fn allocate_at(
    e: &mut Engine,
    base: u64,
    stack_size: u64,
    stack_guard: u64,
) -> Result<Mapping, Error> {
    if base & (PAGE - 1) != 0 || stack_guard & (PAGE - 1) != 0 {
        return Err(invalid("thread mapping base/guard is not page aligned"));
    }
    let size = stack_size
        .checked_add(stack_guard)
        .and_then(|n| n.checked_add(STATIC_TLS_SIZE))
        .and_then(|n| n.checked_add(GUARD_SIZE))
        .and_then(|n| n.checked_add(PAGE - 1))
        .map(|n| n & !(PAGE - 1))
        .ok_or_else(|| invalid("thread mapping size overflow"))?;
    if size > MAX_MAPPING {
        return Err(invalid("thread mapping VM resource limit"));
    }
    let end = base
        .checked_add(size)
        .ok_or_else(|| invalid("thread mapping address overflow"))?;
    let writable = base + stack_guard;
    let writable_size = size - stack_guard - GUARD_SIZE;
    e.uc.mem_map(base, size, Prot::NONE)?;
    if let Err(error) =
        e.uc.mem_protect(writable, writable_size, Prot::READ | Prot::WRITE)
    {
        e.uc.mem_unmap(base, size)?;
        return Err(error.into());
    }
    Ok(Mapping {
        base,
        size,
        writable,
        writable_size,
        static_tls: end - GUARD_SIZE - STATIC_TLS_SIZE,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libc_memory;
    use unicorn_engine::uc_error;
    const BASE: u64 = 0x8000_0000;
    #[test]
    fn primary_mapping_has_real_lower_upper_guards_and_nonexecutable_zeroed_tls() {
        let mut e = Engine::new().unwrap();
        let map = allocate_at(&mut e, BASE, 65537, GUARD_SIZE).unwrap();
        assert_eq!(STATIC_TLS_SIZE, 12288);
        assert_eq!(map.writable, BASE + 16384);
        assert_eq!(map.size, 114_688);
        assert_eq!(map.writable_size, 81920);
        assert_eq!(map.static_tls, BASE + 86016);
        assert_eq!(
            e.read(map.writable, map.writable_size as usize).unwrap(),
            vec![0; map.writable_size as usize]
        );
        libc_memory::write(&mut e, map.writable, &[1]).unwrap();
        libc_memory::write(&mut e, map.static_tls + STATIC_TLS_SIZE - 1, &[2]).unwrap();
        for address in [
            BASE,
            map.writable - 1,
            map.static_tls + STATIC_TLS_SIZE,
            BASE + map.size - 1,
        ] {
            assert!(matches!(
                libc_memory::read(&e, address, 1),
                Err(Error::Unicorn(uc_error::READ_PROT))
            ));
            assert!(matches!(
                libc_memory::write(&mut e, address, &[1]),
                Err(Error::Unicorn(uc_error::WRITE_PROT))
            ));
        }
        e.uc.mem_write(map.static_tls, &0xd65f_03c0_u32.to_le_bytes())
            .unwrap();
        assert_eq!(
            e.uc.emu_start(map.static_tls, map.static_tls + 4, 0, 1),
            Err(uc_error::FETCH_PROT)
        );
    }
    #[test]
    fn zero_stack_main_layout_and_no_lower_guard_are_distinct() {
        let mut e = Engine::new().unwrap();
        let main = allocate_at(&mut e, BASE, 0, GUARD_SIZE).unwrap();
        assert_eq!(main.size, 45056);
        assert_eq!(main.static_tls, BASE + 16384);
        assert_eq!(main.writable_size, STATIC_TLS_SIZE);
        let no_guard = allocate_at(&mut e, BASE + 0x10_0000, 65536, 0).unwrap();
        assert_eq!(no_guard.writable, no_guard.base);
        assert_eq!(no_guard.static_tls, no_guard.base + 65536);
        libc_memory::write(&mut e, no_guard.base, &[9]).unwrap();
    }
    #[test]
    fn overflow_alignment_resource_and_collision_fail_without_partial_mappings() {
        let mut e = Engine::new().unwrap();
        for (base, size, guard) in [
            (BASE + 1, 0, GUARD_SIZE),
            (BASE, 0, 1),
            (BASE, u64::MAX, 0),
            (u64::MAX - 4095, 0, 0),
            (BASE, MAX_MAPPING, 0),
        ] {
            assert!(allocate_at(&mut e, base, size, guard).is_err());
            assert!(matches!(
                libc_memory::read(&e, BASE, 1),
                Err(Error::Unicorn(uc_error::READ_UNMAPPED))
            ));
        }
        e.uc.mem_map(BASE, PAGE, Prot::READ | Prot::WRITE).unwrap();
        e.write_u64(BASE, 0x1234).unwrap();
        assert!(allocate_at(&mut e, BASE, 0, GUARD_SIZE).is_err());
        assert_eq!(e.read_u64(BASE).unwrap(), 0x1234);
        assert!(matches!(
            libc_memory::read(&e, BASE + PAGE, 1),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }
}
