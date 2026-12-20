// Linux AArch64 anonymous and regular-file mmap/munmap and mprotect on guest
// pages or loaded ELF reservations. Unicorn tracks region splits.
use super::Abi;
use crate::{Engine, Error, PAGE};
use std::ops::Range;
use unicorn_engine::{uc_error, unicorn_const::Prot};

// This guest-only window is disjoint from all module, runtime, process
// and thread arenas. It bounds resource use without reserving host pages.
const BASE: u64 = 0x4_0000_0000;
const LIMIT: u64 = BASE + 256 * 1024 * 1024;
const EINVAL: u32 = 22;
const ENOMEM: u32 = 12;
const EEXIST: u32 = 17;
const EBADF: u32 = 9;
const EACCES: u32 = 13;
const PRIVATE: u32 = 2;
const ANON: u32 = 0x20;
const NOREPLACE: u32 = 0x10_0000;
const NORESERVE: u32 = 0x4000;
const STACK: u32 = 0x2_0000;

pub(super) fn in_arena(start: u64, end: u64) -> bool {
    start >= BASE && end <= LIMIT && start < end
}

fn regions(e: &Engine) -> Result<Vec<Range<u64>>, Error> {
    let mut ranges: Vec<_> =
        e.uc.mem_regions()?
            .into_iter()
            .filter_map(|region| {
                let start = region.begin.max(BASE);
                let end = region.end.saturating_add(1).min(LIMIT);
                (start < end).then_some(start..end)
            })
            .collect();
    ranges.sort_unstable_by_key(|r| r.start);
    Ok(ranges)
}

fn round(len: u64) -> Option<u64> {
    len.checked_add(PAGE - 1).map(|n| n & !(PAGE - 1))
}

fn hole(occupied: &[Range<u64>], hint: u64, size: u64, fixed: bool) -> Option<u64> {
    if hint >= BASE
        && hint <= LIMIT - size
        && occupied
            .iter()
            .all(|r| r.end <= hint || r.start >= hint + size)
    {
        return Some(hint);
    }
    if fixed {
        return None;
    }
    let mut cursor = BASE;
    for span in occupied {
        if cursor + size <= span.start {
            return Some(cursor);
        }
        cursor = cursor.max(span.end);
    }
    (cursor + size <= LIMIT).then_some(cursor)
}

// AArch64 stage-1 pages are readable when writable. No emulation of
// tagged memory, protection keys or branch target identification yet.
fn protection(prot: u32) -> Option<Prot> {
    if prot & !15 != 0 {
        return None;
    }
    let mut bits = prot & 7;
    if bits & 2 != 0 {
        bits |= 1;
    }
    Some(Prot(bits as _))
}

pub(super) fn map(e: &mut Engine, base: u32, abi: Abi) -> Result<(), Error> {
    let hint = e.reg(base)?;
    let len = e.reg(base + 1)?;
    let prot = e.reg(base + 2)? as u32;
    let flags = e.reg(base + 3)? as u32;
    let fd = e.reg(base + 4)? as i32;
    let offset = e.reg(base + 5)?;
    let fixed = flags & NOREPLACE != 0;
    if len == 0 || offset % PAGE != 0 || (fixed && hint % PAGE != 0) {
        return abi.failure(e, EINVAL);
    }
    let Some(size) = round(len).filter(|&size| size <= LIMIT - BASE) else {
        return abi.failure(e, ENOMEM);
    };
    let Some(perms) = protection(prot) else {
        return abi.failure(e, EINVAL);
    };
    if flags & ANON == 0 && e.descriptors.get(fd).is_none() {
        return abi.failure(e, EBADF);
    }
    if !matches!(flags & 0xf, 1..=3) {
        return abi.failure(e, EINVAL);
    }
    let shared = flags & 0xf != PRIVATE;
    if (shared && flags & ANON != 0) || flags & !(0xf | ANON | NOREPLACE | NORESERVE | STACK) != 0 {
        return Err(Error::UnsupportedImport(format!("mmap flags {flags:#x}")));
    }
    let backing = if flags & ANON == 0 {
        let Some(bytes) = e.descriptors.regular_bytes(fd) else {
            return Err(Error::UnsupportedImport(
                "mmap on non-regular descriptor".into(),
            ));
        };
        // A whole page beyond EOF needs a guest SIGBUS on access. Never
        // silently substitute readable zero pages for that fault.
        if offset > i64::MAX as u64 - size {
            return abi.failure(e, 75);
        }
        // Android common mm/mmap.c clears VM_MAYWRITE on shared mappings
        // of read-only files. Immutable bytes cannot diverge across readers.
        if shared && prot & 2 != 0 {
            return abi.failure(e, EACCES);
        }
        if offset + size > round(bytes.len() as u64).unwrap() {
            return Err(Error::UnsupportedImport(
                "file mapping requires SIGBUS beyond EOF".into(),
            ));
        }
        Some(bytes)
    } else {
        None
    };
    if fixed && !(BASE..=LIMIT - size).contains(&hint) {
        if let Some(end) = hint.checked_add(size) {
            if e.uc
                .mem_regions()?
                .iter()
                .any(|r| r.begin < end && r.end >= hint)
            {
                return abi.failure(e, EEXIST);
            }
        }
        return Err(Error::UnsupportedImport(
            "fixed mapping outside anonymous arena".into(),
        ));
    }
    let Some(start) = hole(&regions(e)?, hint & !(PAGE - 1), size, fixed) else {
        return abi.failure(e, if fixed { EEXIST } else { ENOMEM });
    };
    if backing.is_some() && e.file_pages.try_reserve((size / PAGE) as usize).is_err() {
        return abi.failure(e, ENOMEM);
    }
    match e.uc.mem_map(start, size, perms) {
        Ok(()) => {}
        Err(uc_error::NOMEM) => return abi.failure(e, ENOMEM),
        Err(err) => return Err(err.into()),
    }
    if let Some(bytes) = backing {
        // Unicorn initializes new RAM to zero. Copy the available portion
        // of the rounded mapping, including bytes past the requested length.
        let end = (offset + size).min(bytes.len() as u64);
        if let Err(error) = e.uc.mem_write(start, &bytes[offset as usize..end as usize]) {
            e.uc.mem_unmap(start, size)?;
            return Err(error.into());
        }
        for delta in (0..size).step_by(PAGE as usize) {
            e.file_pages.insert(
                start + delta,
                super::FilePage {
                    bytes: bytes.clone(),
                    offset: (offset + delta) as usize,
                    shared,
                },
            );
        }
    }
    e.set_ret(start)
}

pub(super) fn unmap(e: &mut Engine, base: u32, abi: Abi) -> Result<(), Error> {
    let start = e.reg(base)?;
    let len = e.reg(base + 1)?;
    if start % PAGE != 0 || len == 0 {
        return abi.failure(e, EINVAL);
    }
    let Some(end) = round(len).and_then(|n| start.checked_add(n)) else {
        return abi.failure(e, EINVAL);
    };
    // A hole is legal. Never pass unrelated engine regions to mem_unmap.
    let mut parts = vec![];
    for region in e.uc.mem_regions()? {
        let lo = start.max(region.begin);
        let hi = end.min(region.end.saturating_add(1));
        if lo >= hi {
            continue;
        }
        if !in_arena(lo, hi) {
            return Err(Error::UnsupportedImport(
                "munmap on unmodeled backing".into(),
            ));
        }
        parts.push(lo..hi);
    }
    for r in parts {
        e.uc.mem_unmap(r.start, r.end - r.start)?;
        if !e.file_pages.is_empty() {
            for page in r.step_by(PAGE as usize) {
                e.file_pages.remove(&page);
            }
        }
    }
    e.set_ret(0)
}

pub(super) fn protect(e: &mut Engine, base: u32, abi: Abi) -> Result<(), Error> {
    let start = e.reg(base)?;
    let length = e.reg(base + 1)?;
    if start % PAGE != 0 {
        return abi.failure(e, EINVAL);
    }
    if length == 0 {
        return e.set_ret(0);
    }
    let Some(end) = round(length).and_then(|n| start.checked_add(n)) else {
        return abi.failure(e, ENOMEM);
    };
    let Some(perms) = protection(e.reg(base + 2)? as u32) else {
        return abi.failure(e, EINVAL);
    };
    if !(BASE..LIMIT).contains(&start) {
        // The ELF loader reserves complete page-rounded slots, including
        // PROT_NONE gaps. The guard at each slot boundary is never mapped.
        // Synthetic test modules and the VM's code/data arenas are separate.
        for module in &e.modules {
            if !e.startup.contains_key(&module.base) || start < module.base {
                continue;
            }
            let limit = module.base + module.size.div_ceil(PAGE) * PAGE;
            if start >= limit {
                continue;
            }
            let next = end.min(limit);
            e.uc.mem_protect(start, next - start, perms)?;
            if next != end {
                return abi.failure(e, ENOMEM);
            }
            return e.set_ret(0);
        }
        if !e
            .uc
            .mem_regions()?
            .iter()
            .any(|r| r.begin <= start && r.end >= start)
        {
            return abi.failure(e, ENOMEM);
        }
        return Err(Error::UnsupportedImport(
            "mprotect on unmodeled backing".into(),
        ));
    }
    // Linux changes earlier VMAs before reporting a later unmapped hole.
    let mut cursor = start;
    for r in regions(e)? {
        if r.end <= cursor {
            continue;
        }
        if r.start > cursor {
            break;
        }
        let next = r.end.min(end);
        // Unicorn can coalesce adjacent ranges regardless of their backing.
        // Preserve permission changes up to the first disallowed Linux VMA.
        if perms.0 & 2 != 0 && !e.file_pages.is_empty() {
            if let Some(denied) = (cursor..next)
                .step_by(PAGE as usize)
                .find(|page| e.file_pages.get(page).is_some_and(|file| file.shared))
            {
                if denied != cursor {
                    e.uc.mem_protect(cursor, denied - cursor, perms)?;
                }
                return abi.failure(e, EACCES);
            }
        }
        e.uc.mem_protect(cursor, next - cursor, perms)?;
        cursor = next;
        if cursor == end {
            return e.set_ret(0);
        }
    }
    abi.failure(e, ENOMEM)
}

#[cfg(test)]
mod file_tests;
#[cfg(test)]
mod tests;
