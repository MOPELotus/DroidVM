//! Android common kernel android16-6.12 mm/madvise.c, `do_madvise` and
//! `madvise_walk_vmas`. Guest addresses never reach the host madvise syscall.
use super::Abi;
use crate::{Engine, Error, PAGE, STACK_SIZE, STACK_TOP};

const EINVAL: u32 = 22;
const ENOMEM: u32 = 12;
const DONTNEED: i32 = 4;
const DONTNEED_LOCKED: i32 = 24;

pub(super) fn call(e: &mut Engine, base: u32, abi: Abi) -> Result<(), Error> {
    let start = e.reg(base)?;
    let len = e.reg(base + 1)?;
    let advice = e.reg(base + 2)? as i32;
    // asm-generic/mman-common.h. KSM and memory failure injection depend
    // on the kernel build. Do not infer those capabilities from a UAPI ID.
    match advice {
        0..=4 | 8..=11 | 14..=25 | 102..=103 => {}
        12 | 13 | 100 | 101 => return Err(unsupported(advice)),
        _ => return abi.failure(e, EINVAL),
    }
    if start & (PAGE - 1) != 0 {
        return abi.failure(e, EINVAL);
    }
    let Some(end) = len
        .checked_add(PAGE - 1)
        .and_then(|n| start.checked_add(n & !(PAGE - 1)))
    else {
        return abi.failure(e, EINVAL);
    };
    if end == start {
        return e.set_ret(0);
    }
    if !matches!(advice, DONTNEED | DONTNEED_LOCKED) {
        return Err(unsupported(advice));
    }
    discard(e, start, end, abi)
}

fn unsupported(advice: i32) -> Error {
    Error::UnsupportedImport(format!("madvise(advice={advice})"))
}

fn discard(e: &mut Engine, start: u64, end: u64, abi: Abi) -> Result<(), Error> {
    // Unicorn uses inclusive region ends. Enumerate mapped intersections
    // instead of scanning a potentially huge span of unmapped pages.
    let mut ranges = Vec::new();
    let mut covered = 0;
    for region in e.uc.mem_regions()? {
        let lo = start.max(region.begin);
        let hi = end.min(region.end.saturating_add(1));
        if lo >= hi {
            continue;
        }
        // Only guest-owned mappings have known discard semantics.
        let main_stack = lo >= STACK_TOP - STACK_SIZE && hi <= STACK_TOP;
        if !main_stack && !e.heap.contains_mapping(lo, hi) && !super::mappings::in_arena(lo, hi) {
            return Err(Error::UnsupportedImport(
                "madvise discard on unmodeled backing".into(),
            ));
        }
        covered += hi - lo;
        ranges.push(lo..hi);
    }
    // Kernel discard is independent of user access permissions. Preserve
    // page protections and the lifetime of allocations spanning these pages.
    let zero = [0_u8; PAGE as usize];
    for range in ranges {
        for page in range.step_by(PAGE as usize) {
            if let Some(super::FilePage { bytes, offset, .. }) = e.file_pages.get(&page) {
                let mut restored = zero;
                let source = &bytes[*offset..bytes.len().min(*offset + PAGE as usize)];
                restored[..source.len()].copy_from_slice(source);
                e.uc.mem_write(page, &restored)?;
            } else {
                e.uc.mem_write(page, &zero)?;
            }
        }
    }
    if covered < end - start {
        abi.failure(e, ENOMEM)
    } else {
        e.set_ret(0)
    }
}

#[cfg(test)]
mod tests;
