// Android 16 bionic linker_phdr.cpp: 4 KiB page mappings, file offsets,
// writable segment tail zeroing, and post-relocation GNU RELRO.
use crate::{Engine, Error, PAGE};
use goblin::elf::{
    program_header::{PF_R, PF_W, PF_X, PT_GNU_RELRO, PT_LOAD},
    Elf,
};
use std::ops::Range;
use unicorn_engine::unicorn_const::Prot;

// For each page, remember the executable segment file range that supplied
// its final contents. A page may include file padding outside that range.
// This evidence is independent of later mprotect calls.
#[derive(Default)]
pub(crate) struct CodePages(Vec<Range<u64>>);

impl CodePages {
    #[cfg(test)]
    pub(crate) fn synthetic(pages: Vec<Range<u64>>) -> Self {
        Self(pages)
    }

    pub(crate) fn instruction(&self, offset: u64) -> bool {
        // A naturally aligned AArch64 instruction cannot span two 4 KiB pages.
        offset % 4 == 0
            && self
                .0
                .get((offset / PAGE) as usize)
                .is_some_and(|range| range.contains(&offset) && range.end - offset >= 4)
    }
}

pub(super) struct Layout {
    memory: Vec<u8>,
    writable: Vec<Range<u64>>,
    writable_pages: Vec<bool>,
    permissions: Vec<Prot>,
}

fn pages(start: u64, size: u64, count: usize) -> Result<Range<usize>, Error> {
    let end = start
        .checked_add(size)
        .filter(|&n| n <= count as u64 * PAGE)
        .ok_or_else(|| Error::Elf("segment exceeds reserved pages".into()))?;
    Ok((start / PAGE) as usize..end.div_ceil(PAGE) as usize)
}

fn mode(flags: u32) -> Result<Prot, Error> {
    if flags & PF_W != 0 && flags & PF_X != 0 {
        return Err(Error::Elf("writable executable PT_LOAD".into()));
    }
    let mut out = Prot::NONE;
    if flags & PF_R != 0 {
        out |= Prot::READ;
    }
    if flags & PF_W != 0 {
        out |= Prot::READ | Prot::WRITE;
    }
    if flags & PF_X != 0 {
        out |= Prot::EXEC;
    }
    Ok(out)
}

impl Layout {
    // The caller has checked all file spans and the module size limit.
    pub(super) fn build(
        elf: &Elf<'_>,
        bytes: &[u8],
        span: u64,
    ) -> Result<(Self, CodePages), Error> {
        let count = span.div_ceil(PAGE) as usize;
        let mut permissions = vec![Prot::NONE; count];
        let mut loaded = vec![false; count];
        let mut code = vec![0..0; count];
        let mut memory = vec![0; count * PAGE as usize];
        let mut writable = vec![];
        for p in elf
            .program_headers
            .iter()
            .filter(|p| p.p_type == PT_LOAD && p.p_memsz != 0)
        {
            if p.p_vaddr % PAGE != p.p_offset % PAGE {
                return Err(Error::Elf("incongruent PT_LOAD page offsets".into()));
            }
            let range = pages(p.p_vaddr, p.p_memsz, count)?;
            let start = range.start * PAGE as usize;
            let limit = range.end * PAGE as usize;
            // An overlapping page takes the later segment's file contents
            // and flags, like MAP_FIXED. Clear any previous anonymous tail.
            memory[start..limit].fill(0);
            let file_start = (p.p_offset / PAGE * PAGE) as usize;
            let mut file_end = p.p_offset + p.p_filesz;
            if p.p_flags & PF_W == 0 {
                file_end = (file_end.div_ceil(PAGE) * PAGE).min(bytes.len() as u64);
            } else {
                writable.push(p.p_vaddr..p.p_vaddr + p.p_memsz);
            }
            let file = &bytes[file_start..file_end as usize];
            memory[start..start + file.len()].copy_from_slice(file);
            permissions[range.clone()].fill(mode(p.p_flags)?);
            code[range.clone()].fill(if p.p_flags & PF_X != 0 {
                p.p_vaddr..p.p_vaddr + p.p_filesz
            } else {
                0..0
            });
            loaded[range].fill(true);
        }
        let writable_pages = permissions
            .iter()
            .map(|mode| mode.0 & Prot::WRITE.0 != 0)
            .collect();
        for p in elf
            .program_headers
            .iter()
            .filter(|p| p.p_type == PT_GNU_RELRO && p.p_memsz != 0)
        {
            let range = pages(p.p_vaddr, p.p_memsz, count)?;
            if loaded[range.clone()].contains(&false) {
                return Err(Error::Elf("GNU RELRO covers unloaded pages".into()));
            }
            code[range.clone()].fill(0..0);
            permissions[range].fill(Prot::READ);
        }
        Ok((
            Self {
                memory,
                writable,
                writable_pages,
                permissions,
            },
            CodePages(code),
        ))
    }

    pub(super) fn relocate(&mut self, offset: u64, value: u64) -> Result<(), Error> {
        let end = offset
            .checked_add(8)
            .filter(|&end| {
                self.writable
                    .iter()
                    .any(|r| r.start <= offset && end <= r.end)
            })
            .ok_or_else(|| Error::Elf("relocation outside writable PT_LOAD".into()))?;
        let range = pages(offset, 8, self.writable_pages.len())?;
        if self.writable_pages[range].contains(&false) {
            return Err(Error::Elf(
                "relocation page overwritten by a read-only segment".into(),
            ));
        }
        self.memory[offset as usize..end as usize].copy_from_slice(&value.to_le_bytes());
        Ok(())
    }

    pub(super) fn install(self, e: &mut Engine, base: u64) -> Result<(), Error> {
        let length = self.memory.len() as u64;
        e.uc.mem_map(base, length, Prot::READ | Prot::WRITE)?;
        let result: Result<(), Error> = (|| {
            e.uc.mem_write(base, &self.memory)?;
            let mut start = base;
            for run in self.permissions.chunk_by(|a, b| a == b) {
                let len = run.len() as u64 * PAGE;
                if run[0] != (Prot::READ | Prot::WRITE) {
                    e.uc.mem_protect(start, len, run[0])?;
                }
                start += len;
            }
            Ok(())
        })();
        if result.is_err() {
            e.uc.mem_unmap(base, length)?;
        }
        result
    }
}
