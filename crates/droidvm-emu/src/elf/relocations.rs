//! Android 16 bionic linker.cpp, `soinfo::prelink_image` (`AArch64`, `USE_RELA`).
//! Goblin does not decode Android packed tables or RELR. Reject those inputs
//! until the loader can apply them, even if a regular RELA table also exists.
use crate::Error;
use goblin::elf::{
    dynamic::{
        DT_JMPREL, DT_NULL, DT_PLTREL, DT_PLTRELSZ, DT_REL, DT_RELA, DT_RELAENT, DT_RELASZ,
        DT_RELENT, DT_RELSZ,
    },
    Elf,
};

const RELA_SIZE: u64 = 24;

// Android 16 libc/include/elf.h and the generic ELF ABI.
const ANDROID_REL: u64 = 0x6000_000f;
const ANDROID_RELSZ: u64 = 0x6000_0010;
const ANDROID_RELA: u64 = 0x6000_0011;
const ANDROID_RELASZ: u64 = 0x6000_0012;
const ANDROID_RELR: u64 = 0x6fff_e000;
const ANDROID_RELRSZ: u64 = 0x6fff_e001;
const ANDROID_RELRENT: u64 = 0x6fff_e003;
const ANDROID_RELRCOUNT: u64 = 0x6fff_e005;
const RELRSZ: u64 = 35;
const RELR: u64 = 36;
const RELRENT: u64 = 37;

#[derive(Default)]
struct Table {
    address: Option<u64>,
    size: Option<u64>,
    format: Option<u64>,
}

impl Table {
    fn check(&self, elf: &Elf<'_>, count: usize, plt: bool, file: usize) -> Result<(), Error> {
        if let Some(value) = self.format {
            if value != if plt { DT_RELA } else { RELA_SIZE } {
                return Err(Error::Elf("invalid AArch64 DT_PLTREL or DT_RELAENT".into()));
            }
        }
        let size = self.size.unwrap_or(0);
        if self.address.is_some() != self.size.is_some()
            || (plt && size != 0 && self.format.is_none())
            || size % RELA_SIZE != 0
            || size / RELA_SIZE != count as u64
        {
            return Err(Error::Elf("incomplete AArch64 RELA table".into()));
        }
        if let Some(start) = self.address.filter(|_| size != 0) {
            check_file_span(elf, start, size, file as u64)?;
        }
        Ok(())
    }
}

// Goblin converts addresses using the first PT_LOAD's memory size, with
// offset zero on failure. Require a single file-backed range that agrees
// with the actual last mapping of every page touched by the table.
fn check_file_span(elf: &Elf<'_>, start: u64, size: u64, file: u64) -> Result<(), Error> {
    use crate::PAGE;
    use goblin::elf::program_header::{PF_R, PT_LOAD};
    let end = start
        .checked_add(size)
        .ok_or_else(|| Error::Elf("RELA address range overflow".into()))?;
    let pages = start / PAGE..end.div_ceil(PAGE);
    for segment in elf.program_headers.iter().rev() {
        if segment.p_type != PT_LOAD || segment.p_memsz == 0 {
            continue;
        }
        // validate_image has checked the segment's file and memory ends.
        let base = segment.p_vaddr;
        if base / PAGE >= pages.end || (base + segment.p_memsz).div_ceil(PAGE) <= pages.start {
            continue;
        }
        if segment.p_flags & PF_R != 0
            && start >= base
            && end <= base + segment.p_filesz
            && segment.p_offset + (start - base) == file
        {
            return Ok(());
        }
        break;
    }
    Err(Error::Elf(
        "RELA table outside a contiguous readable file mapping".into(),
    ))
}

pub(super) fn validate(elf: &Elf<'_>) -> Result<(), Error> {
    let Some(dynamic) = &elf.dynamic else {
        return Ok(());
    };
    let mut main = Table::default();
    let mut plt = Table::default();
    for entry in &dynamic.dyns {
        let slot = match entry.d_tag {
            DT_NULL => break,
            DT_RELA => &mut main.address,
            DT_RELASZ => &mut main.size,
            DT_RELAENT => &mut main.format,
            DT_JMPREL => &mut plt.address,
            DT_PLTRELSZ => &mut plt.size,
            DT_PLTREL => &mut plt.format,
            DT_REL | DT_RELSZ | DT_RELENT | ANDROID_REL | ANDROID_RELSZ => {
                return Err(Error::Elf("unsupported AArch64 REL table".into()));
            }
            ANDROID_RELA | ANDROID_RELASZ | RELR | RELRSZ | RELRENT | ANDROID_RELR
            | ANDROID_RELRSZ | ANDROID_RELRENT | ANDROID_RELRCOUNT => {
                return Err(Error::Elf(
                    "packed Android RELA or RELR decoding is not implemented".into(),
                ));
            }
            _ => continue,
        };
        if slot.replace(entry.d_val).is_some() {
            return Err(Error::Elf(format!(
                "duplicate relocation tag {}",
                entry.d_tag
            )));
        }
    }
    main.check(elf, elf.dynrelas.len(), false, dynamic.info.rela)?;
    plt.check(elf, elf.pltrelocs.len(), true, dynamic.info.jmprel)
}
