//! Observable class-path ordering, error boundaries and DEX ownership.
use super::super::tests::minimal_dex;
use super::{tests::apk, Archive};
use std::sync::Arc;

const CLASS: &str = "Ltest/Class;";
const OTHER: &str = "Ltest/Other;";
const MISSING: &str = "Ltest/Missing;";

fn snapshot(entries: &[(&str, Vec<u8>)]) -> Archive {
    let (_dir, path, hash) = apk(entries);
    Archive::open(&path, &hash).unwrap()
}

fn other_dex() -> Vec<u8> {
    let mut dex = minimal_dex();
    let offset = u32::from_le_bytes(dex[112..116].try_into().unwrap()) as usize;
    // Both names are 12 ASCII bytes with a one-byte length prefix.
    let name = &mut dex[offset + 1..offset + 1 + CLASS.len()];
    assert_eq!(name, CLASS.as_bytes());
    name.copy_from_slice(OTHER.as_bytes());
    dex
}

#[test]
fn missing_primary_or_middle_dex_ends_the_android_class_path() {
    let orphan = snapshot(&[("classes2.dex", minimal_dex())]);
    assert!(orphan.source("classes2.dex").is_err());
    assert!(orphan.find_class(CLASS).unwrap().is_none());
    let gap = snapshot(&[
        ("classes3.dex", minimal_dex()),
        ("classes.dex", other_dex()),
    ]);
    assert!(gap.source("classes3.dex").is_err());
    assert!(gap.find_class(CLASS).unwrap().is_none());
    assert!(gap.find_class(OTHER).unwrap().is_some());
}

#[test]
fn a_full_miss_preserves_the_first_numeric_definition_on_later_hits() {
    let mut first = minimal_dex();
    first[164..168].copy_from_slice(&0x11u32.to_le_bytes());
    let archive = snapshot(&[
        ("classes3.dex", minimal_dex()),
        ("classes2.dex", first),
        ("classes.dex", other_dex()),
    ]);
    for _ in 0..2 {
        assert!(archive.find_class(MISSING).unwrap().is_none());
        let (class, source) = archive.find_class(CLASS).unwrap().unwrap();
        assert_eq!(source.entry, "classes2.dex");
        assert_eq!(class.name, CLASS);
        assert_eq!(class.access_flags, 0x11);
        let (_, other) = archive.find_class(OTHER).unwrap().unwrap();
        assert_eq!(other.entry, "classes.dex");
    }
}

#[test]
fn a_bad_descriptor_blocks_later_entries_but_not_earlier_hits_in_the_same_dex() {
    let mut dex = minimal_dex();
    // Relocate the class table to aligned space and append an invalid type index.
    let offset = dex.len().next_multiple_of(4);
    dex.resize(offset + 64, 0);
    dex.copy_within(160..192, offset);
    dex[offset + 32..offset + 36].copy_from_slice(&u32::MAX.to_le_bytes());
    dex[96..100].copy_from_slice(&2u32.to_le_bytes());
    dex[100..104].copy_from_slice(&(offset as u32).to_le_bytes());
    let size = dex.len() as u32;
    dex[32..36].copy_from_slice(&size.to_le_bytes());
    let archive = snapshot(&[("classes.dex", dex), ("classes2.dex", other_dex())]);
    for _ in 0..2 {
        assert!(archive.find_class(OTHER).is_err());
        assert!(archive.find_class(MISSING).is_err());
        let (class, source) = archive.find_class(CLASS).unwrap().unwrap();
        assert_eq!(class.name, CLASS);
        assert_eq!(source.entry, "classes.dex");
    }
}

#[test]
fn bad_members_fail_only_the_selected_class_and_never_fall_back_to_a_duplicate() {
    let mut dex = minimal_dex();
    // The header and descriptor are valid; only class_data_off is out of range.
    dex[184..188].copy_from_slice(&u32::MAX.to_le_bytes());
    let archive = snapshot(&[
        ("classes.dex", dex),
        ("classes2.dex", other_dex()),
        ("classes3.dex", minimal_dex()),
    ]);
    assert!(archive.find_class(MISSING).unwrap().is_none());
    assert!(archive.find_class(CLASS).is_err());
    let (class, source) = archive.find_class(OTHER).unwrap().unwrap();
    assert_eq!(class.name, OTHER);
    assert_eq!(source.entry, "classes2.dex");
    assert!(archive.find_class(CLASS).is_err());
}

#[test]
fn indexing_shares_live_sources_without_pinning_decompressed_dex_bytes() {
    let archive = snapshot(&[("classes.dex", minimal_dex())]);
    let source = archive.source("classes.dex").unwrap();
    let weak = Arc::downgrade(&source);
    let digest = source.sha256.clone();
    assert!(archive.find_class(MISSING).unwrap().is_none());
    let (_, hit) = archive.find_class(CLASS).unwrap().unwrap();
    assert!(Arc::ptr_eq(&source, &hit));
    drop(source);
    assert!(weak.upgrade().is_some());
    drop(hit);
    assert!(weak.upgrade().is_none());
    let (class, reloaded) = archive.find_class(CLASS).unwrap().unwrap();
    assert_eq!(class.name, CLASS);
    assert_eq!(reloaded.sha256, digest);
    assert!(weak.upgrade().is_none());
}

#[test]
fn an_exhausted_name_budget_keeps_searching_the_unindexed_suffix() {
    let archive = snapshot(&[
        ("classes.dex", minimal_dex()),
        ("classes2.dex", other_dex()),
    ]);
    archive.index.lock().name_bytes = super::MAX_NAME_BYTES - CLASS.len();
    for _ in 0..2 {
        let (_, hit) = archive.find_class(OTHER).unwrap().unwrap();
        assert_eq!(hit.entry, "classes2.dex");
        assert!(archive.find_class(MISSING).unwrap().is_none());
        assert_eq!(
            archive.find_class(CLASS).unwrap().unwrap().1.entry,
            "classes.dex"
        );
        let index = archive.index.lock();
        assert_eq!(index.name_bytes, super::MAX_NAME_BYTES);
        assert_eq!(index.first.len(), 1);
        assert_eq!(index.entry, 1);
        assert_eq!(index.next, 0);
    }
}

#[test]
fn a_completed_index_skips_archive_reads_for_new_misses() {
    let archive = snapshot(&[
        ("classes.dex", minimal_dex()),
        ("classes2.dex", other_dex()),
    ]);
    assert!(archive.find_class(MISSING).unwrap().is_none());
    archive.contents.lock().cached.clear();
    assert!(archive.find_class("Ltest/Another;").unwrap().is_none());
    assert!(archive.contents.lock().cached.is_empty());
    assert!(archive.find_class(OTHER).unwrap().is_some());
    let contents = archive.contents.lock();
    assert_eq!(contents.cached.len(), 1);
    assert!(contents.cached.contains_key("classes2.dex"));
}
