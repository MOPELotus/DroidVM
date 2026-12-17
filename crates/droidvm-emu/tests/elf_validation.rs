use droidvm_emu::{elf, Engine, Error};

fn image() -> Vec<u8> {
    let mut bytes = vec![0; 120];
    bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
    bytes[16..18].copy_from_slice(&3_u16.to_le_bytes());
    bytes[18..20].copy_from_slice(&183_u16.to_le_bytes());
    bytes[20..24].copy_from_slice(&1_u32.to_le_bytes());
    bytes[32..40].copy_from_slice(&64_u64.to_le_bytes());
    bytes[52..54].copy_from_slice(&64_u16.to_le_bytes());
    bytes[54..56].copy_from_slice(&56_u16.to_le_bytes());
    bytes[56..58].copy_from_slice(&1_u16.to_le_bytes());
    bytes[64..68].copy_from_slice(&1_u32.to_le_bytes());
    bytes[68..72].copy_from_slice(&5_u32.to_le_bytes());
    bytes[96..104].copy_from_slice(&120_u64.to_le_bytes());
    bytes[104..112].copy_from_slice(&4096_u64.to_le_bytes());
    bytes[112..120].copy_from_slice(&4096_u64.to_le_bytes());
    bytes
}

#[test]
fn maps_file_and_zero_fills_bss() {
    let mut engine = Engine::new().unwrap();
    elf::load(&mut engine, "fixture.so", &image()).unwrap();
    assert_eq!(engine.read(0x4000_0000, 4).unwrap(), b"\x7fELF");
    assert_eq!(engine.read(0x4000_0080, 16).unwrap(), vec![0; 16]);
}

#[test]
fn rejects_wrong_architecture_and_executable_type_before_mapping() {
    for (offset, value) in [(18, 62_u16), (16, 2)] {
        let mut bytes = image();
        bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
        reject_then_load(&bytes);
    }
    let mut bytes = image();
    bytes[5] = 2;
    reject_then_load(&bytes);
}

fn reject_then_load(bytes: &[u8]) {
    let mut engine = Engine::new().unwrap();
    assert!(matches!(
        elf::load(&mut engine, "bad.so", bytes),
        Err(Error::Elf(_))
    ));
    // A rejected image must not occupy the module slot.
    assert!(engine.read(0x4000_0000, 1).is_err());
    elf::load(&mut engine, "good.so", &image()).unwrap();
    assert_eq!(engine.read(0x4000_0000, 4).unwrap(), b"\x7fELF");
}

#[test]
fn rejects_truncated_overflowing_and_misaligned_segments() {
    for (offset, value) in [
        (72, u64::MAX), // file offset overflow
        (96, 121),      // truncated file
        (104, 119),     // filesz > memsz
        (80, u64::MAX), // virtual address overflow
        (112, 3),       // invalid alignment
        (80, 1),        // incongruent file/virtual offsets
    ] {
        let mut bytes = image();
        bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        reject_then_load(&bytes);
    }
}

#[test]
fn rejects_tls_segments_without_relocations_before_mapping_or_consuming_a_module_slot() {
    // No TLS relocation/symbol is needed to expose this gap: a PT_TLS template
    // itself requires linker TLS module registration and per-thread initialization.
    for initialized_bytes in [0_u64, 16] {
        let mut bytes = image();
        bytes.resize(176 + initialized_bytes as usize, 0x55);
        bytes[56..58].copy_from_slice(&2_u16.to_le_bytes());
        let file_size = bytes.len() as u64;
        bytes[96..104].copy_from_slice(&file_size.to_le_bytes());
        bytes[120..176].fill(0);
        bytes[120..124].copy_from_slice(&7_u32.to_le_bytes());
        bytes[124..128].copy_from_slice(&4_u32.to_le_bytes());
        bytes[128..136].copy_from_slice(&176_u64.to_le_bytes());
        bytes[136..144].copy_from_slice(&256_u64.to_le_bytes());
        bytes[152..160].copy_from_slice(&initialized_bytes.to_le_bytes());
        bytes[160..168].copy_from_slice(&32_u64.to_le_bytes());
        bytes[168..176].copy_from_slice(&16_u64.to_le_bytes());
        let mut engine = Engine::new().unwrap();
        assert!(
            matches!(elf::load(&mut engine, "tls.so", &bytes), Err(Error::Elf(message)) if message.contains("PT_TLS"))
        );
        assert!(engine.read(0x4000_0000, 1).is_err());
        elf::load(&mut engine, "good.so", &image()).unwrap();
        assert_eq!(engine.read(0x4000_0000, 4).unwrap(), b"\x7fELF");
    }
}

// Four guest pages: RX, a hole, RW becoming RELRO, and ordinary RW.
// The data segment has a different virtual address and file offset.
fn segmented_image(relro: u64, size: u64) -> Vec<u8> {
    use goblin::elf::{
        dynamic::{DT_NULL, DT_RELA, DT_RELAENT, DT_RELASZ},
        program_header::{PF_R, PF_W, PT_DYNAMIC, PT_GNU_RELRO, PT_LOAD},
        reloc::R_AARCH64_RELATIVE,
    };

    let mut bytes = image();
    bytes.resize(0x3000, 0);
    bytes[56..58].copy_from_slice(&4_u16.to_le_bytes());
    bytes[96..104].copy_from_slice(&0x1000_u64.to_le_bytes());
    // The original image already contains the first (RX) program header.
    let headers = [
        (
            PT_LOAD,
            PF_R | PF_W,
            0x1000_u64,
            0x2000_u64,
            0x2000_u64,
            4096_u64,
        ),
        (PT_DYNAMIC, PF_R | PF_W, 0x1100, 0x2100, 64, 8),
        // Keep the file range valid even when testing invalid virtual spans.
        (PT_GNU_RELRO, PF_R, relro.min(0x1000), relro, size, 1),
    ];
    for (ph, (kind, flags, offset, address, len, align)) in
        bytes[120..].chunks_exact_mut(56).zip(headers)
    {
        ph[..4].copy_from_slice(&kind.to_le_bytes());
        ph[4..8].copy_from_slice(&flags.to_le_bytes());
        ph[8..16].copy_from_slice(&offset.to_le_bytes());
        ph[16..24].copy_from_slice(&address.to_le_bytes());
        ph[32..40].copy_from_slice(&len.to_le_bytes());
        ph[40..48].copy_from_slice(&len.to_le_bytes());
        ph[48..56].copy_from_slice(&align.to_le_bytes());
    }
    let tags = [DT_RELA, 0x2180, DT_RELASZ, 24, DT_RELAENT, 24, DT_NULL, 0];
    let relocation = [0x2000, u64::from(R_AARCH64_RELATIVE), 0x30];
    for (at, words) in [(0x1100, tags.as_slice()), (0x1180, relocation.as_slice())] {
        for (slot, word) in bytes[at..].chunks_exact_mut(8).zip(words) {
            slot.copy_from_slice(&word.to_le_bytes());
        }
    }
    bytes
}

#[test]
fn load_permissions_keep_the_segment_gap_inaccessible() {
    use unicorn_engine::uc_error;

    let mut e = Engine::new().unwrap();
    elf::load(&mut e, "segments.so", &segmented_image(0x2000, 0x1000)).unwrap();
    let base = 0x4000_0000;
    assert_eq!(e.read(base, 4).unwrap(), b"\x7fELF");
    assert!(matches!(
        e.write(base + 0xfff, &[1]),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    for page_offset in [0x1000, 0x1fff] {
        let address = base + page_offset;
        assert!(matches!(
            e.read(address, 1),
            Err(Error::Unicorn(
                uc_error::READ_PROT | uc_error::READ_UNMAPPED
            ))
        ));
        assert!(matches!(
            e.write(address, &[1]),
            Err(Error::Unicorn(
                uc_error::WRITE_PROT | uc_error::WRITE_UNMAPPED
            ))
        ));
    }
    assert!(e.read(base + 0xfff, 2).is_err());
}

#[test]
fn relative_relocation_is_applied_before_relro_seals_the_page() {
    use unicorn_engine::uc_error;

    let mut e = Engine::new().unwrap();
    elf::load(&mut e, "relro.so", &segmented_image(0x2000, 0x1000)).unwrap();
    let base = 0x4000_0000;
    let slot = base + 0x2000;
    assert_eq!(e.read_u64(slot).unwrap(), base + 0x30);
    assert!(matches!(
        e.write_u64(slot, 0),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
    assert_eq!(e.read_u64(slot).unwrap(), base + 0x30);
    let writable = slot + 0x1000;
    e.write(writable, b"rw").unwrap();
    assert!(e.write(writable - 1, &[1, 2]).is_err());
    assert_eq!(e.read(writable, 2).unwrap(), b"rw");
}

#[test]
fn relro_requires_every_page_to_belong_to_a_load_segment_before_mapping() {
    for (start, len) in [(0x1000, 0x1000), (0, 0x3000), (0x4000, 0x1000)] {
        reject_then_load(&segmented_image(start, len));
    }
}

#[test]
fn invalid_relocation_ranges_cannot_write_outside_the_image_or_into_text() {
    for target in [0x100u64, 0x1000, 0x3fff, u64::MAX] {
        let mut bytes = segmented_image(0x2000, 0x1000);
        bytes[0x1180..0x1188].copy_from_slice(&target.to_le_bytes());
        reject_then_load(&bytes);
    }
}

#[test]
fn writable_executable_file_segment_is_rejected_before_mapping() {
    let mut bytes = image();
    bytes[68..72].copy_from_slice(&7_u32.to_le_bytes());
    reject_then_load(&bytes);
}

fn relocation_image(tags: &[(u64, u64)]) -> Vec<u8> {
    let mut bytes = segmented_image(0x2000, 0x1000);
    assert!(tags.len() < 8);
    let length = (tags.len() as u64 + 1) * 16;
    for offset in [176 + 32, 176 + 40] {
        bytes[offset..offset + 8].copy_from_slice(&length.to_le_bytes());
    }
    let dynamic = &mut bytes[0x1100..0x1180];
    dynamic.fill(0);
    for (entry, &(tag, value)) in dynamic.chunks_exact_mut(16).zip(tags) {
        entry[..8].copy_from_slice(&tag.to_le_bytes());
        entry[8..].copy_from_slice(&value.to_le_bytes());
    }
    bytes
}

#[test]
fn rejects_implicit_or_packed_relocations_even_alongside_valid_rela() {
    use goblin::elf::dynamic::{DT_REL, DT_RELA, DT_RELASZ, DT_RELENT, DT_RELSZ};
    for tag in [
        DT_REL,
        DT_RELSZ,
        DT_RELENT,
        35,
        36,
        37,
        0x6000_000f,
        0x6000_0010,
        0x6000_0011,
        0x6000_0012,
        0x6fff_e000,
        0x6fff_e001,
        0x6fff_e003,
        0x6fff_e005,
    ] {
        reject_then_load(&relocation_image(&[
            (DT_RELA, 0x2180),
            (DT_RELASZ, 24),
            (tag, 0),
        ]));
    }
}

#[test]
fn rejects_ambiguous_rela_and_plt_metadata_before_mapping() {
    use goblin::elf::dynamic::{
        DT_JMPREL, DT_PLTREL, DT_PLTRELSZ, DT_REL, DT_RELA, DT_RELAENT, DT_RELASZ,
    };
    for tags in [
        &[(DT_RELA, 0x2180)][..],
        &[(DT_RELASZ, 24)],
        &[(DT_RELA, 0x2180), (DT_RELASZ, 25)],
        &[(DT_RELA, 0x2180), (DT_RELASZ, 24), (DT_RELAENT, 16)],
        &[(DT_RELA, 0x2180), (DT_RELASZ, 24), (DT_RELASZ, 24)],
        &[(DT_JMPREL, 0x2180), (DT_PLTRELSZ, 24)],
        &[(DT_JMPREL, 0x2180), (DT_PLTRELSZ, 24), (DT_PLTREL, DT_REL)],
    ] {
        reject_then_load(&relocation_image(tags));
    }
}

#[test]
fn relocation_tables_cannot_consume_zero_fill_or_unmapped_file_bytes() {
    use goblin::elf::dynamic::{DT_JMPREL, DT_PLTREL, DT_PLTRELSZ, DT_RELA, DT_RELASZ};
    for tags in [
        &[(DT_RELA, 0x2180), (DT_RELASZ, 24)][..],
        &[(DT_JMPREL, 0x2180), (DT_PLTRELSZ, 24), (DT_PLTREL, DT_RELA)],
    ] {
        // Keep the input bytes present but move part or all of the table
        // past p_filesz. Its virtual address still falls inside p_memsz.
        for file_size in [0x180_u64, 0x197] {
            let mut bytes = relocation_image(tags);
            bytes[152..160].copy_from_slice(&file_size.to_le_bytes());
            reject_then_load(&bytes);
        }
        let mut valid = relocation_image(tags);
        valid[152..160].copy_from_slice(&0x198_u64.to_le_bytes());
        let mut engine = Engine::new().unwrap();
        elf::load(&mut engine, "exact.so", &valid).unwrap();
        assert_eq!(engine.read_u64(0x4000_2000).unwrap(), 0x4000_0030);
    }
}

#[test]
fn later_mapping_cannot_silently_replace_the_relocation_table() {
    use goblin::elf::program_header::{PF_R, PF_W, PT_LOAD};
    let mut bytes = segmented_image(0x2000, 0x1000);
    // Replace the fourth header with another RW load at the same VA.
    // Its file page is zeroed, unlike the first mapping's relocation data.
    let ph = &mut bytes[232..288];
    ph[..4].copy_from_slice(&PT_LOAD.to_le_bytes());
    ph[4..8].copy_from_slice(&(PF_R | PF_W).to_le_bytes());
    ph[8..16].copy_from_slice(&0x2000_u64.to_le_bytes());
    reject_then_load(&bytes);
}
