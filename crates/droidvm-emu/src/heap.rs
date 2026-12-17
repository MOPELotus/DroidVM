//! Bounded guest heap with reusable aligned blocks; not Scudo metadata or MTE emulation.
use crate::{Engine, Error};
use unicorn_engine::unicorn_const::Prot;
const BASE: u64 = 0x7000_0000;
const LIMIT: u64 = 0x7800_0000;
const MAX_BLOCKS: usize = 65536;
#[derive(Clone, Copy, Debug)]
struct Block {
    address: u64,
    capacity: u64,
    requested: Option<u64>,
}
#[derive(Debug)]
pub(crate) struct Store {
    blocks: Vec<Block>,
    next: u64,
    mapped: u64,
}
impl Store {
    pub(crate) fn contains_mapping(&self, start: u64, end: u64) -> bool {
        BASE <= start && start < end && end <= self.mapped
    }
}
impl Default for Store {
    fn default() -> Self {
        Self {
            blocks: Vec::new(),
            next: BASE,
            mapped: BASE,
        }
    }
}
pub(crate) fn supports(name: &str) -> bool {
    matches!(
        name,
        "malloc"
            | "calloc"
            | "realloc"
            | "free"
            | "malloc_usable_size"
            | "_Znwm"
            | "_Znam"
            | "_ZdlPv"
            | "_ZdaPv"
            | "_ZdlPvm"
            | "_ZdaPvm"
            | "strdup"
    )
}
fn invalid(reason: &str) -> Error {
    Error::Allocation(reason.into())
}
fn index(engine: &Engine, pointer: u64) -> Result<usize, Error> {
    engine
        .heap
        .blocks
        .iter()
        .position(|block| block.address == pointer && block.requested.is_some())
        .ok_or_else(|| invalid("unknown, interior or already freed guest heap pointer"))
}
fn releasable_index(engine: &Engine, pointer: u64) -> Result<usize, Error> {
    // Only Release*ArrayElements may end the lifetime of these VM-owned
    // buffers. In particular, guest realloc must not resize one in place.
    if engine.java_arrays.owns_elements(pointer) {
        return Err(invalid("guest heap pointer belongs to JNI array elements"));
    }
    if engine.pthreads.dtors.owns(pointer) {
        return Err(invalid(
            "guest heap pointer belongs to a thread-local destructor",
        ));
    }
    index(engine, pointer)
}
pub(crate) fn allocate(engine: &mut Engine, size: u64) -> Result<Option<u64>, Error> {
    let Some(capacity) = size
        .max(1)
        .checked_add(15)
        .map(|n| n & !15)
        .filter(|&n| n <= LIMIT - BASE)
    else {
        return Ok(None);
    };
    let slot = engine
        .heap
        .blocks
        .iter()
        .position(|block| block.requested.is_none() && block.capacity >= capacity);
    let address = slot.map_or(engine.heap.next, |i| engine.heap.blocks[i].address);
    let Some(end) = address.checked_add(capacity).filter(|&n| n <= LIMIT) else {
        return Ok(None);
    };
    let extra = slot.is_none_or(|i| engine.heap.blocks[i].capacity != capacity);
    if extra
        && (engine.heap.blocks.len() >= MAX_BLOCKS || engine.heap.blocks.try_reserve(1).is_err())
    {
        return Ok(None);
    }
    let mapped = (end + crate::PAGE - 1) & !(crate::PAGE - 1);
    if mapped > engine.heap.mapped {
        match engine.uc.mem_map(
            engine.heap.mapped,
            mapped - engine.heap.mapped,
            Prot::READ | Prot::WRITE,
        ) {
            Ok(()) => {}
            Err(unicorn_engine::uc_error::NOMEM) => return Ok(None),
            Err(error) => return Err(error.into()),
        }
        engine.heap.mapped = mapped;
    }
    let block = Block {
        address,
        capacity,
        requested: Some(size),
    };
    if let Some(i) = slot {
        let remaining = engine.heap.blocks[i].capacity - capacity;
        engine.heap.blocks[i] = block;
        if remaining != 0 {
            engine.heap.blocks.insert(
                i + 1,
                Block {
                    address: end,
                    capacity: remaining,
                    requested: None,
                },
            );
        }
    } else {
        engine.heap.blocks.push(block);
        engine.heap.next = end;
    }
    Ok(Some(address))
}
pub(crate) fn release(engine: &mut Engine, pointer: u64) -> Result<(), Error> {
    if pointer == 0 {
        return Ok(());
    }
    let mut i = releasable_index(engine, pointer)?;
    engine.heap.blocks[i].requested = None;
    if i + 1 < engine.heap.blocks.len() && engine.heap.blocks[i + 1].requested.is_none() {
        let next = engine.heap.blocks.remove(i + 1);
        engine.heap.blocks[i].capacity += next.capacity;
    }
    if i > 0 && engine.heap.blocks[i - 1].requested.is_none() {
        let current = engine.heap.blocks.remove(i);
        i -= 1;
        engine.heap.blocks[i].capacity += current.capacity;
    }
    if i + 1 == engine.heap.blocks.len() {
        engine.heap.next = engine.heap.blocks.pop().unwrap().address;
    }
    Ok(())
}
fn allocation_result(
    engine: &mut Engine,
    pointer: Option<u64>,
    throwing: bool,
) -> Result<(), Error> {
    if let Some(pointer) = pointer {
        return engine.set_ret(pointer);
    }
    crate::clocks::set_errno(engine, 12)?; // Android ENOMEM
    if throwing {
        return Err(invalid(
            "C++ new allocation failure requires new_handler/bad_alloc execution",
        ));
    }
    engine.set_ret(0)
}
fn zero(engine: &mut Engine, pointer: u64, size: u64) -> Result<(), Error> {
    let zeros = [0_u8; crate::PAGE as usize];
    let mut offset = 0;
    while offset < size {
        let count = (size - offset).min(crate::PAGE);
        engine.write(pointer + offset, &zeros[..count as usize])?;
        offset += count;
    }
    Ok(())
}
fn resize(engine: &mut Engine, pointer: u64, size: u64) -> Result<Option<u64>, Error> {
    if pointer == 0 {
        return allocate(engine, size);
    }
    let i = releasable_index(engine, pointer)?;
    if size == 0 {
        release(engine, pointer)?;
        return Ok(None);
    }
    if size <= engine.heap.blocks[i].capacity {
        engine.heap.blocks[i].requested = Some(size);
        return Ok(Some(pointer));
    }
    let old_size = engine.heap.blocks[i].capacity;
    let Some(next) = allocate(engine, size)? else {
        return Ok(None);
    };
    let copied = (|| {
        let mut offset = 0;
        while offset < old_size {
            let count = (old_size - offset).min(crate::PAGE);
            let bytes = engine.read(pointer + offset, count as usize)?;
            engine.write(next + offset, &bytes)?;
            offset += count;
        }
        Ok::<_, Error>(())
    })();
    if let Err(error) = copied {
        release(engine, next)?;
        return Err(error);
    }
    release(engine, pointer)?;
    Ok(Some(next))
}
pub(crate) fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let first = engine.reg(0)?;
    match name {
        "malloc" | "_Znwm" | "_Znam" => {
            let pointer = allocate(engine, first)?;
            allocation_result(engine, pointer, name != "malloc")
        }
        "calloc" => {
            let size = first.checked_mul(engine.reg(1)?);
            let pointer = match size {
                Some(size) => allocate(engine, size)?,
                None => None,
            };
            if let Some(pointer) = pointer {
                if let Err(error) = zero(engine, pointer, size.unwrap()) {
                    release(engine, pointer)?;
                    return Err(error);
                }
            }
            allocation_result(engine, pointer, false)
        }
        "realloc" => {
            let size = engine.reg(1)?;
            let pointer = resize(engine, first, size)?;
            // Bionic/Scudo realloc(nonnull,0) frees and returns null without ENOMEM.
            if first != 0 && size == 0 {
                return engine.set_ret(0);
            }
            allocation_result(engine, pointer, false)
        }
        "free" | "_ZdlPv" | "_ZdaPv" | "_ZdlPvm" | "_ZdaPvm" => release(engine, first),
        // Bionic strdup: allocate length + 1 and copy the terminator too.
        // A null result leaves errno to the caller's allocator contract.
        "strdup" => {
            let count = crate::libc_memory::length(engine, first)? + 1;
            let Some(pointer) = allocate(engine, count)? else {
                return engine.set_ret(0);
            };
            if let Err(error) = crate::libc_memory::copy(engine, pointer, first, count) {
                release(engine, pointer)?;
                return Err(error);
            }
            engine.set_ret(pointer)
        }
        "malloc_usable_size" => {
            let size = if first == 0 {
                0
            } else {
                engine.heap.blocks[index(engine, first)?].capacity
            };
            engine.set_ret(size)
        }
        _ => Err(Error::UnsupportedImport(name.into())),
    }
}

#[cfg(test)]
mod strdup_tests {
    use super::*;
    use crate::RegisterARM64;

    #[test]
    fn strdup_copies_the_terminator_and_frees_cleanly() {
        let mut e = Engine::new().unwrap();
        let source = e.alloc_data(16, 1).unwrap();
        e.write(source, b"payload\0").unwrap();
        e.uc.reg_write(RegisterARM64::X0, source).unwrap();
        call(&mut e, "strdup").unwrap();
        let copy = e.reg(0).unwrap();
        assert_ne!(copy, 0);
        assert_ne!(copy, source);
        assert_eq!(e.read(copy, 8).unwrap(), b"payload\0");
        // The duplicate is an independent heap block.
        e.write(source, b"changed\0").unwrap();
        assert_eq!(e.read(copy, 8).unwrap(), b"payload\0");
        release(&mut e, copy).unwrap();
    }

    #[test]
    fn strdup_of_an_empty_string_still_allocates_one_byte() {
        let mut e = Engine::new().unwrap();
        let source = e.alloc_data(4, 1).unwrap();
        e.write(source, b"\0").unwrap();
        e.uc.reg_write(RegisterARM64::X0, source).unwrap();
        call(&mut e, "strdup").unwrap();
        let copy = e.reg(0).unwrap();
        assert_ne!(copy, 0);
        assert_eq!(e.read(copy, 1).unwrap(), b"\0");
        release(&mut e, copy).unwrap();
    }

    #[test]
    fn strdup_of_a_null_pointer_is_a_host_error_not_a_silent_success() {
        let mut e = Engine::new().unwrap();
        e.uc.reg_write(RegisterARM64::X0, 0).unwrap();
        // length() rejects an unmapped source; strdup must not fabricate a copy.
        assert!(call(&mut e, "strdup").is_err());
        assert!(e.heap.blocks.iter().all(|block| block.requested.is_none()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};
    fn invoke(engine: &mut Engine, name: &str, first: u64, second: u64) -> Result<u64, Error> {
        engine.uc.reg_write(RegisterARM64::X0, first).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, second).unwrap();
        call(engine, name)?;
        engine.reg(0)
    }
    #[test]
    fn allocations_are_aligned_disjoint_and_separate_from_vm_data_and_objects() {
        let mut engine = Engine::new().unwrap();
        let data = engine.alloc_data(32, 16).unwrap();
        let object = engine.new_object(32).unwrap();
        let mut end = BASE;
        for size in [0, 1, 15, 16, 17, 4097] {
            let pointer = invoke(&mut engine, "malloc", size, 0).unwrap();
            assert_eq!(pointer % 16, 0);
            assert!(pointer >= end);
            assert!((BASE..LIMIT).contains(&pointer));
            assert!(pointer > data && pointer > object);
            let capacity = invoke(&mut engine, "malloc_usable_size", pointer, 0).unwrap();
            assert!(capacity >= size.max(1));
            end = pointer + capacity;
        }
        assert_eq!(engine.heap.blocks.len(), 6);
    }
    #[test]
    fn release_coalesces_adjacent_blocks_and_reuse_splits_without_aliasing_live_neighbors() {
        let mut engine = Engine::new().unwrap();
        let a = invoke(&mut engine, "malloc", 32, 0).unwrap();
        let b = invoke(&mut engine, "malloc", 48, 0).unwrap();
        let c = invoke(&mut engine, "malloc", 16, 0).unwrap();
        engine.write(c, &[0xcc; 16]).unwrap();
        invoke(&mut engine, "free", b, 0).unwrap();
        invoke(&mut engine, "free", a, 0).unwrap();
        assert_eq!(invoke(&mut engine, "malloc", 64, 0).unwrap(), a);
        assert_eq!(invoke(&mut engine, "malloc", 16, 0).unwrap(), a + 64);
        assert_eq!(engine.read(c, 16).unwrap(), [0xcc; 16]);
        invoke(&mut engine, "free", a + 64, 0).unwrap();
        invoke(&mut engine, "free", c, 0).unwrap();
        invoke(&mut engine, "free", a, 0).unwrap();
        assert!(engine.heap.blocks.is_empty());
        assert_eq!(engine.heap.next, BASE);
        assert_eq!(invoke(&mut engine, "malloc", 96, 0).unwrap(), BASE);
    }
    #[test]
    fn calloc_clears_reused_storage_and_never_wraps_a_product() {
        let mut engine = Engine::new().unwrap();
        let pointer = invoke(&mut engine, "malloc", 32, 0).unwrap();
        engine.write(pointer, &[0xab; 32]).unwrap();
        let neighbor = invoke(&mut engine, "malloc", 16, 0).unwrap();
        engine.write(neighbor, &[0xcc; 16]).unwrap();
        invoke(&mut engine, "free", pointer, 0).unwrap();
        assert_eq!(invoke(&mut engine, "calloc", 4, 8).unwrap(), pointer);
        assert_eq!(engine.read(pointer, 32).unwrap(), [0; 32]);
        assert_eq!(engine.read(neighbor, 16).unwrap(), [0xcc; 16]);
        let count = engine.heap.blocks.len();
        assert_eq!(invoke(&mut engine, "calloc", 1 << 63, 2).unwrap(), 0);
        assert_eq!(engine.heap.blocks.len(), count);
        assert_eq!(engine.read(pointer, 32).unwrap(), [0; 32]);
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 12_u32.to_le_bytes());
    }
    #[test]
    fn realloc_preserves_only_owned_storage_and_failure_keeps_the_old_allocation() {
        let mut engine = Engine::new().unwrap();
        let pointer = invoke(&mut engine, "malloc", 17, 0).unwrap();
        engine.write(pointer, &[0xab; 32]).unwrap();
        let neighbor = invoke(&mut engine, "malloc", 32, 0).unwrap();
        engine.write(neighbor, &[0xcc; 32]).unwrap();
        let next = invoke(&mut engine, "realloc", pointer, 100).unwrap();
        assert_ne!(next, pointer);
        assert_eq!(engine.read(next, 32).unwrap(), [0xab; 32]);
        assert_eq!(engine.read(next + 32, 32).unwrap(), [0; 32]);
        assert_eq!(engine.read(neighbor, 32).unwrap(), [0xcc; 32]);
        assert!(invoke(&mut engine, "free", pointer, 0).is_err());
        assert_eq!(invoke(&mut engine, "realloc", next, u64::MAX).unwrap(), 0);
        assert_eq!(engine.read(next, 32).unwrap(), [0xab; 32]);
        assert!(index(&engine, next).is_ok());
        assert_eq!(invoke(&mut engine, "realloc", next, 3).unwrap(), next);
        assert_eq!(engine.read(next, 3).unwrap(), [0xab; 3]);
    }
    #[test]
    fn zero_size_null_pointer_errno_and_guest_thread_semantics_are_preserved() {
        let mut engine = Engine::new().unwrap();
        crate::clocks::set_errno(&mut engine, 77).unwrap();
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        let pointer = invoke(&mut engine, "realloc", 0, 0).unwrap();
        assert_ne!(pointer, 0);
        assert_eq!(invoke(&mut engine, "realloc", pointer, 0).unwrap(), 0);
        assert!(index(&engine, pointer).is_err());
        invoke(&mut engine, "free", 0, 0).unwrap();
        assert_eq!(invoke(&mut engine, "malloc_usable_size", 0, 0).unwrap(), 0);
        assert_eq!(engine.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
        crate::tls::install_test_context(&mut engine, 2);
        assert_eq!(invoke(&mut engine, "malloc", u64::MAX, 0).unwrap(), 0);
        let other = crate::clocks::errno_cell(&engine).unwrap();
        assert_ne!(errno, other);
        assert_eq!(engine.read(other, 4).unwrap(), 12_u32.to_le_bytes());
        assert_eq!(engine.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
    }
    #[test]
    fn invalid_frees_and_failed_mapping_do_not_publish_or_drop_live_allocations() {
        let mut engine = Engine::new().unwrap();
        let pointer = invoke(&mut engine, "malloc", 16, 0).unwrap();
        let data = engine.alloc_data(16, 16).unwrap();
        for bad in [pointer + 1, data, 17] {
            assert!(invoke(&mut engine, "free", bad, 0).is_err());
            assert!(index(&engine, pointer).is_ok());
        }
        invoke(&mut engine, "free", pointer, 0).unwrap();
        assert!(invoke(&mut engine, "free", pointer, 0).is_err());
        let mut engine = Engine::new().unwrap();
        engine
            .uc
            .mem_map(BASE, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        assert!(invoke(&mut engine, "malloc", 1, 0).is_err());
        assert_eq!(engine.heap.next, BASE);
        assert_eq!(engine.heap.mapped, BASE);
        assert!(engine.heap.blocks.is_empty());
    }
    #[test]
    fn exhausted_heap_does_not_publish_an_array_copy() {
        let mut engine = Engine::new().unwrap();
        engine.uc.reg_write(RegisterARM64::X1, 1).unwrap();
        crate::jni::call(&mut engine, 176).unwrap();
        let array = engine.reg(0).unwrap();
        let flag = engine.alloc_data(1, 1).unwrap();
        engine.write(flag, &[0xaa]).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, array).unwrap();
        engine.uc.reg_write(RegisterARM64::X2, flag).unwrap();
        // Reach the upper bound without committing a 128 MiB test mapping.
        engine.heap.next = LIMIT;
        assert!(matches!(
            crate::jni::call(&mut engine, 184),
            Err(Error::Allocation(_))
        ));
        assert_eq!(engine.read(flag, 1).unwrap(), [0xaa]);
        assert!(engine.heap.blocks.is_empty());
        engine.heap.next = BASE;
        crate::jni::call(&mut engine, 184).unwrap();
        let pointer = engine.reg(0).unwrap();
        assert_eq!(pointer, BASE);
        assert!(engine.java_arrays.owns_elements(pointer));
        assert_eq!(engine.read(flag, 1).unwrap(), [1]);
        engine.uc.reg_write(RegisterARM64::X2, pointer).unwrap();
        engine.uc.reg_write(RegisterARM64::X3, 2).unwrap();
        crate::jni::call(&mut engine, 192).unwrap();
        assert!(!engine.java_arrays.owns_elements(pointer));
        assert!(engine.heap.blocks.is_empty());
    }
    #[test]
    fn exact_cpp_new_delete_share_the_heap_and_unknown_abis_do_not_get_empty_stubs() {
        let mut engine = Engine::new().unwrap();
        let pointer = invoke(&mut engine, "_Znwm", 0, 0).unwrap();
        assert_ne!(pointer, 0);
        assert_eq!(
            invoke(&mut engine, "_ZdlPvm", pointer, 99).unwrap(),
            pointer
        );
        assert!(index(&engine, pointer).is_err());
        let array = invoke(&mut engine, "_Znam", 20, 0).unwrap();
        invoke(&mut engine, "_ZdaPv", array, 0).unwrap();
        assert!(matches!(
            invoke(&mut engine, "_Znwm", u64::MAX, 0),
            Err(Error::Allocation(_))
        ));
        for name in [
            "_ZnwmSt11align_val_t",
            "_ZdlPvSt11align_val_t",
            "__cxa_allocate_exception",
            "_Zdummy",
        ] {
            assert!(!supports(name));
            let address = engine.import_stub(name).unwrap();
            assert_eq!(engine.unsupported_imports[&address], name);
        }
    }
    #[test]
    fn real_arm64_import_dispatch_returns_live_aligned_blocks_and_reuses_a_freed_block() {
        let mut engine = Engine::new().unwrap();
        let malloc = engine.import_stub("malloc").unwrap();
        let free = engine.import_stub("free").unwrap();
        engine.uc.reg_write(RegisterARM64::X20, malloc).unwrap();
        engine.uc.reg_write(RegisterARM64::X21, free).unwrap();
        let words = [
            0xa9bf_7bfd,
            0xd280_0220,
            0xd63f_0280,
            0xaa00_03f3,
            0xd280_0420,
            0xd63f_0280,
            0xaa00_03f6,
            0xaa13_03e0,
            0xd63f_02a0,
            0xd280_0220,
            0xd63f_0280,
            0xaa00_03f7,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        engine
            .run_onload(&Module {
                name: "heap.so".into(),
                base,
                size: 64,
            })
            .unwrap();
        let first = engine.uc.reg_read(RegisterARM64::X19).unwrap();
        let second = engine.uc.reg_read(RegisterARM64::X22).unwrap();
        assert_eq!(first, engine.uc.reg_read(RegisterARM64::X23).unwrap());
        assert_ne!(first, second);
        assert_eq!(first % 16, 0);
        assert_eq!(
            engine
                .heap
                .blocks
                .iter()
                .filter(|block| block.requested.is_some())
                .count(),
            2
        );
    }
    #[test]
    fn interleaved_allocate_resize_and_free_preserve_all_live_contents_and_nonoverlap() {
        let mut engine = Engine::new().unwrap();
        let mut live: Vec<(u64, Vec<u8>)> = vec![];
        let mut seed = 0x1234_5678_u64;
        for step in 0..1000_u32 {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            let size = (seed >> 32) % 128;
            if live.is_empty() || (seed % 3 == 0 && live.len() < 16) {
                let pointer = invoke(&mut engine, "malloc", size, 0).unwrap();
                assert_ne!(pointer, 0);
                let contents = vec![step as u8; size as usize];
                engine.write(pointer, &contents).unwrap();
                live.push((pointer, contents));
            } else {
                let selected = (seed as usize) % live.len();
                let (pointer, contents) = &live[selected];
                if seed % 3 == 1 {
                    invoke(&mut engine, "free", *pointer, 0).unwrap();
                    live.remove(selected);
                } else {
                    let next = invoke(&mut engine, "realloc", *pointer, size).unwrap();
                    if size == 0 {
                        assert_eq!(next, 0);
                        live.remove(selected);
                    } else {
                        assert_ne!(next, 0);
                        let preserved = contents.len().min(size as usize);
                        assert_eq!(engine.read(next, preserved).unwrap(), contents[..preserved]);
                        let contents = vec![step as u8; size as usize];
                        engine.write(next, &contents).unwrap();
                        live[selected] = (next, contents);
                    }
                }
            }
            for (i, (pointer, contents)) in live.iter().enumerate() {
                assert_eq!(engine.read(*pointer, contents.len()).unwrap(), *contents);
                let capacity = engine.heap.blocks[index(&engine, *pointer).unwrap()].capacity;
                for (other, _) in &live[i + 1..] {
                    let other_capacity =
                        engine.heap.blocks[index(&engine, *other).unwrap()].capacity;
                    assert!(*pointer + capacity <= *other || *other + other_capacity <= *pointer);
                }
            }
        }
        for (pointer, _) in live {
            invoke(&mut engine, "free", pointer, 0).unwrap();
        }
        assert!(engine.heap.blocks.is_empty());
        assert_eq!(engine.heap.next, BASE);
    }
}
