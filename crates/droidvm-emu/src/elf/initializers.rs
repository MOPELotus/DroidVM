// Android 16 bionic linker.cpp (DT_INIT, DT_INIT_ARRAY, DT_INIT_ARRAYSZ)
// and linker_soinfo.cpp (call_constructors). The array lives in guest memory:
// relocations and earlier constructors may change the next pointer to call.

use crate::Error;
use goblin::elf::{
    dynamic::{DT_INIT, DT_INIT_ARRAY, DT_INIT_ARRAYSZ, DT_NULL},
    program_header::{PF_R, PF_X, PT_DYNAMIC, PT_LOAD},
    Elf,
};

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Plan {
    pub(crate) init: Option<u64>,
    /// Absolute guest address of the table and number of `AArch64` pointers.
    pub(crate) array: Option<(u64, usize)>,
}

// A reserved module span can include unmapped holes. Require the entire range
// to be covered by loadable segments, including any zero-filled tail.
fn address(elf: &Elf<'_>, base: u64, offset: u64, size: u64, flags: u32) -> Result<u64, Error> {
    let end = offset
        .checked_add(size)
        .filter(|end| base.checked_add(*end).is_some())
        .ok_or_else(|| Error::Elf("initializer address range overflow".into()))?;
    let mut cursor = offset;
    // ELF requires PT_LOAD entries in ascending virtual address order.
    for ph in &elf.program_headers {
        if ph.p_type == PT_LOAD && ph.p_flags & flags == flags && ph.p_vaddr <= cursor {
            let limit = ph
                .p_vaddr
                .checked_add(ph.p_memsz)
                .ok_or_else(|| Error::Elf("initializer PT_LOAD range overflow".into()))?;
            cursor = cursor.max(limit);
            if cursor >= end {
                return Ok(base + offset);
            }
        }
    }
    Err(Error::Elf(
        "initializer outside an accessible PT_LOAD range".into(),
    ))
}

// The caller has already checked the architecture and segment sizes. Use raw
// dynamic entries: goblin's DynamicInfo uses file offsets and folds missing
// tags and valid virtual address zero into the same value.
pub(super) fn parse(elf: &Elf<'_>, base: u64) -> Result<Plan, Error> {
    let Some(dynamic) = &elf.dynamic else {
        return Ok(Plan::default());
    };
    if elf
        .program_headers
        .iter()
        .filter(|p| p.p_type == PT_DYNAMIC)
        .count()
        > 1
    {
        return Err(Error::Elf("multiple PT_DYNAMIC segments".into()));
    }
    let mut init = None;
    let mut array = None;
    let mut size = None;
    if dynamic.dyns.last().map(|d| d.d_tag) != Some(DT_NULL) {
        return Err(Error::Elf("unterminated PT_DYNAMIC".into()));
    }
    for entry in &dynamic.dyns {
        let slot = match entry.d_tag {
            DT_INIT => &mut init,
            DT_INIT_ARRAY => &mut array,
            DT_INIT_ARRAYSZ => &mut size,
            DT_NULL => break,
            _ => continue,
        };
        if slot.replace(entry.d_val).is_some() {
            return Err(Error::Elf(format!(
                "duplicate initializer tag {}",
                entry.d_tag
            )));
        }
    }

    let init = if let Some(offset) = init {
        let pc = address(elf, base, offset, 4, PF_X)?;
        if pc % 4 != 0 {
            return Err(Error::Elf("unaligned DT_INIT instruction".into()));
        }
        Some(pc)
    } else {
        None
    };
    let array = match (array, size) {
        (None, None) | (Some(_), Some(0)) => None,
        (Some(offset), Some(bytes)) => {
            // Bionic narrows d_val to uint32_t before dividing it. Reject
            // values which would silently truncate the number of callbacks.
            if bytes % 8 != 0 || u32::try_from(bytes).is_err() {
                return Err(Error::Elf("invalid DT_INIT_ARRAYSZ".into()));
            }
            let table = address(elf, base, offset, bytes, PF_R)?;
            if table % 8 != 0 {
                return Err(Error::Elf("unaligned DT_INIT_ARRAY".into()));
            }
            Some((table, (bytes / 8) as usize))
        }
        _ => {
            return Err(Error::Elf(
                "incomplete DT_INIT_ARRAY/DT_INIT_ARRAYSZ pair".into(),
            ))
        }
    };
    Ok(Plan { init, array })
}

#[cfg(test)]
mod tests {
    use super::*;
    use goblin::{
        container::Container,
        elf::{
            dynamic::{DynamicInfo, DT_PREINIT_ARRAY},
            Dyn, Dynamic, Header, ProgramHeader,
        },
    };

    const BASE: u64 = 0x4000_0000;

    fn load_segment(start: u64, size: u64, flags: u32) -> ProgramHeader {
        ProgramHeader {
            p_type: PT_LOAD,
            p_vaddr: start,
            p_memsz: size,
            p_flags: flags,
            ..ProgramHeader::default()
        }
    }

    fn fixture(tags: &[(u64, u64)]) -> Elf<'static> {
        let mut elf = Elf::lazy_parse(Header::new(Container::Big.into())).unwrap();
        elf.program_headers = vec![
            load_segment(0, 0x100, PF_X | PF_R),
            load_segment(0x200, 0x80, PF_R),
        ];
        let mut dyns: Vec<_> = tags
            .iter()
            .map(|&(d_tag, d_val)| Dyn { d_tag, d_val })
            .collect();
        dyns.push(Dyn::default());
        elf.dynamic = Some(Dynamic {
            dyns,
            info: DynamicInfo::default(),
        });
        elf
    }

    #[test]
    fn keeps_virtual_addresses_and_counts_in_either_tag_order() {
        let elf = fixture(&[(DT_INIT_ARRAYSZ, 16), (DT_INIT, 0), (DT_INIT_ARRAY, 0x270)]);
        assert_eq!(
            parse(&elf, BASE).unwrap(),
            Plan {
                init: Some(BASE),
                array: Some((BASE + 0x270, 2)),
            }
        );
        let elf = fixture(&[(DT_INIT_ARRAY, 0), (DT_INIT_ARRAYSZ, 8)]);
        assert_eq!(parse(&elf, BASE).unwrap().array, Some((BASE, 1)));
    }

    #[test]
    fn empty_tables_and_shared_object_preinit_have_no_callbacks() {
        let mut elf = fixture(&[
            (DT_PREINIT_ARRAY, 0x180),
            (DT_INIT_ARRAY, 0x280),
            (DT_INIT_ARRAYSZ, 0),
        ]);
        assert_eq!(parse(&elf, BASE).unwrap(), Plan::default());
        elf.dynamic = None;
        assert_eq!(parse(&elf, BASE).unwrap(), Plan::default());
    }

    #[test]
    fn rejects_incomplete_ambiguous_or_truncated_dynamic_metadata() {
        for tags in [
            &[(DT_INIT, 4), (DT_INIT, 0)][..],
            &[(DT_INIT_ARRAY, 0x200)],
            &[(DT_INIT_ARRAYSZ, 8)],
            &[(DT_INIT_ARRAY, 0x200), (DT_INIT_ARRAYSZ, 9)],
            &[(DT_INIT_ARRAY, 0x200), (DT_INIT_ARRAYSZ, 1 << 32)],
            &[
                (DT_INIT_ARRAY, 0x200),
                (DT_INIT_ARRAYSZ, 8),
                (DT_INIT_ARRAYSZ, 8),
            ],
        ] {
            assert!(matches!(parse(&fixture(tags), BASE), Err(Error::Elf(_))));
        }
        let mut elf = fixture(&[(DT_INIT, 4)]);
        elf.dynamic.as_mut().unwrap().dyns.truncate(1);
        assert!(matches!(parse(&elf, BASE), Err(Error::Elf(_))));
    }

    #[test]
    fn validates_instruction_size_alignment_permissions_and_guest_arithmetic() {
        for offset in [2, 0x100, 0x200, u64::MAX - 3] {
            assert!(parse(&fixture(&[(DT_INIT, offset)]), BASE).is_err());
        }
        let mut elf = fixture(&[(DT_INIT, 0xfc)]);
        assert!(parse(&elf, BASE).is_ok());
        assert!(parse(&elf, u64::MAX - 0xff).is_err());
        elf.program_headers[0].p_memsz -= 1;
        assert!(parse(&elf, BASE).is_err());
    }

    #[test]
    fn arrays_may_span_adjacent_readable_segments_but_never_holes() {
        let table = |start| fixture(&[(DT_INIT_ARRAY, start), (DT_INIT_ARRAYSZ, 16)]);
        for start in [0xf8, 0x100, 0x204, 0x278, u64::MAX - 7] {
            assert!(parse(&table(start), BASE).is_err());
        }
        let mut elf = table(0x278);
        elf.program_headers.push(load_segment(0x280, 8, PF_X));
        assert!(parse(&elf, BASE).is_err());
        elf.program_headers[2].p_flags = PF_R;
        assert_eq!(parse(&elf, BASE).unwrap().array, Some((BASE + 0x278, 2)));
    }
}
