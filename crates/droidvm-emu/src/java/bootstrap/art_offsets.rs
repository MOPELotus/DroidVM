//! Android 16 ART instance fields, per `class_linker.cc:9328–9735`.
//! Offsets are relative to a guest object, independent of JNI handles.
use crate::{Engine, Error};
use droidvm_apk::dex::{Class, Field};
use std::{
    collections::HashMap,
    sync::{Arc, OnceLock},
};

const OBJECT: &str = "java/lang/Object";
const INPUT: &str = "java/io/InputStream";
const FILTER: &str = "java/io/FilterInputStream";
const BUFFERED: &str = "java/io/BufferedInputStream";
const OWNABLE: &str = "java/util/concurrent/locks/AbstractOwnableSynchronizer";
const QUEUED: &str = "java/util/concurrent/locks/AbstractQueuedSynchronizer";
const RANDOM: &str = "java/util/Random";
const FILE: &str = "java/io/File";
const ABSTRACT_MAP: &str = "java/util/AbstractMap";
const MAP: &str = "java/util/concurrent/ConcurrentHashMap";
const CELL: &str = "java/util/concurrent/ConcurrentHashMap$CounterCell";

fn unsupported() -> Error {
    Error::JavaLinkingUnavailable("unsupported Android 16 instance field layout".into())
}

// Only these chains have a verified, complete set of instance fields.
// In particular, absence of fields in a lookup-only profile proves no size.
fn chain(owner: &str) -> Option<&'static [&'static str]> {
    match owner {
        OBJECT => Some(&[OBJECT]),
        FILE => Some(&[OBJECT, FILE]),
        OWNABLE => Some(&[OBJECT, OWNABLE]),
        QUEUED => Some(&[OBJECT, OWNABLE, QUEUED]),
        RANDOM => Some(&[OBJECT, RANDOM]),
        INPUT => Some(&[OBJECT, INPUT]),
        FILTER => Some(&[OBJECT, INPUT, FILTER]),
        BUFFERED => Some(&[OBJECT, INPUT, FILTER, BUFFERED]),
        ABSTRACT_MAP => Some(&[OBJECT, ABSTRACT_MAP]),
        MAP => Some(&[OBJECT, ABSTRACT_MAP, MAP]),
        CELL => Some(&[OBJECT, CELL]),
        _ => None,
    }
}

fn checked_class<'a>(e: &'a Engine, name: &str) -> Result<&'a Class, Error> {
    // Pin the declarations independently of any engine's mutable class table.
    static PINNED: OnceLock<HashMap<String, Arc<Class>>> = OnceLock::new();
    let classes = PINNED.get_or_init(|| {
        super::initial_classes()
            .into_iter()
            .filter(|(owner, _)| chain(owner).is_some())
            .map(|(owner, class)| (owner, class.definition))
            .collect()
    });
    let expected = classes.get(name).ok_or_else(unsupported)?;
    let class = e.java_methods.classes.get(name).ok_or_else(unsupported)?;
    let actual = &class.definition;
    if class.source.is_some()
        || class.bootstrap_shape.is_some() != (name != OBJECT)
        || actual.name != expected.name
        || actual.parent != expected.parent
        || actual.interfaces != expected.interfaces
        || actual.access_flags != expected.access_flags
        || actual.fields.len() != expected.fields.len()
        || !expected.fields.iter().all(|f| {
            actual.fields.iter().any(|g| {
                f.name == g.name
                    && f.descriptor == g.descriptor
                    && f.access_flags == g.access_flags
                    && f.is_static == g.is_static
            })
        })
    {
        return Err(unsupported());
    }
    Ok(actual)
}

// ART keeps at most one available aligned gap of each width per class.
// Taking a smaller slot from a larger gap leaves its suffix available.
#[derive(Default)]
struct Gaps([Option<u64>; 3]);

impl Gaps {
    fn add(&mut self, mut start: u64, end: u64) {
        for (slot, width) in self.0.iter_mut().zip([1, 2, 4]) {
            if start < end && start & width != 0 {
                debug_assert!(slot.is_none());
                *slot = Some(start);
                start += width;
            }
        }
        debug_assert_eq!(start, end);
    }

    fn place(&mut self, end: &mut u64, width: u64) -> u64 {
        for (index, size) in [1, 2, 4].into_iter().enumerate() {
            if size < width {
                continue;
            }
            if let Some(start) = self.0[index].take() {
                self.add(start + width, start + size);
                return start;
            }
        }
        let start = end.next_multiple_of(width);
        self.add(*end, start);
        *end = start + width;
        start
    }
}

fn layout(
    mut end: u64,
    fields: &[Field],
    field: &str,
    descriptor: &str,
) -> Result<(u64, Option<u64>), Error> {
    let mut ordered = Vec::new();
    for f in fields {
        if f.is_static != (f.access_flags & 8 != 0) {
            return Err(unsupported());
        }
        if f.is_static {
            continue;
        }
        // HeapReference is four bytes even on the ARM64 guest.
        let (rank, width) = match f.descriptor.as_str() {
            s if s.starts_with(['L', '[']) => (0, 4),
            "J" => (1, 8),
            "D" => (2, 8),
            "I" => (3, 4),
            "F" => (4, 4),
            "C" => (5, 2),
            "S" => (6, 2),
            "Z" => (7, 1),
            "B" => (8, 1),
            _ => return Err(unsupported()),
        };
        ordered.push((rank, width, f));
    }
    // Reconstruct DEX field index order within each type group. Source
    // declaration order and UTF-8 byte order can both differ from DEX.
    ordered.sort_unstable_by(|(a, _, x), (b, _, y)| {
        a.cmp(b)
            .then_with(|| x.name.encode_utf16().cmp(y.name.encode_utf16()))
            .then_with(|| x.descriptor.encode_utf16().cmp(y.descriptor.encode_utf16()))
    });
    let mut gaps = Gaps::default();
    let mut result = None;
    for (_, width, f) in ordered {
        let start = gaps.place(&mut end, width);
        if f.name == field && f.descriptor == descriptor {
            result = Some(start);
        }
    }
    Ok((end, result))
}

pub(super) fn offset(e: &Engine, owner: &str, field: &str, descriptor: &str) -> Result<u64, Error> {
    // Object's two shadow fields account for the full eight-byte header.
    // Each subclass begins at its parent's actual end and gets fresh gaps.
    let mut end = 0;
    let mut parent = None;
    let mut result = None;
    for &name in chain(owner).ok_or_else(unsupported)? {
        let class = checked_class(e, name)?;
        if class.parent.as_deref() != parent {
            return Err(unsupported());
        }
        (end, result) = layout(end, &class.fields, field, descriptor)?;
        parent = Some(class.name.as_str());
    }
    // Unsafe.objectFieldOffset(Class, String) searches getDeclaredFields().
    result.ok_or_else(unsupported)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bootstrap::instance_field;

    fn definition<'a>(e: &'a mut Engine, name: &str) -> &'a mut Class {
        Arc::get_mut(&mut e.java_methods.classes.get_mut(name).unwrap().definition).unwrap()
    }

    #[test]
    fn buffered_input_offsets_include_the_inherited_volatile_stream() {
        use crate::java::{
            classes::{initialize_engine, State},
            instances,
        };
        let mut e = Engine::new().unwrap();
        assert_eq!(
            offset(&e, FILTER, "in", "Ljava/io/InputStream;").unwrap(),
            8
        );
        assert_eq!(offset(&e, BUFFERED, "buf", "[B").unwrap(), 12);
        assert_eq!(offset(&e, BUFFERED, "count", "I").unwrap(), 16);
        assert!(offset(&e, BUFFERED, "in", "Ljava/io/InputStream;").is_err());
        assert_eq!(e.java_methods.classes[BUFFERED].state, State::Uninitialized);
        initialize_engine(&mut e, "java/io/FileInputStream", 1).unwrap();
        assert_eq!(e.java_methods.classes[INPUT].state, State::Initialized);
        assert_eq!(
            e.java_methods.classes["java/io/FileDescriptor"].state,
            State::Uninitialized
        );
        let object = instances::allocate(&mut e, INPUT, "Ljava/io/FileInputStream;").unwrap();
        assert!(e.java_instances.values[&object].finalizer.is_some());
        definition(&mut e, FILTER).fields.clear();
        assert!(offset(&e, BUFFERED, "buf", "[B").is_err());
    }

    #[test]
    fn map_offsets_include_abstract_map_storage_and_ignore_declaration_order() {
        let mut e = Engine::new().unwrap();
        for reverse in [false, true] {
            if reverse {
                for name in [OBJECT, ABSTRACT_MAP, MAP, CELL] {
                    definition(&mut e, name).fields.reverse();
                }
            }
            for (owner, name, descriptor, expected) in [
                (OBJECT, "shadow$_klass_", "Ljava/lang/Class;", 0),
                (OBJECT, "shadow$_monitor_", "I", 4),
                (ABSTRACT_MAP, "keySet", "Ljava/util/Set;", 8),
                (ABSTRACT_MAP, "values", "Ljava/util/Collection;", 12),
                (
                    MAP,
                    "counterCells",
                    "[Ljava/util/concurrent/ConcurrentHashMap$CounterCell;",
                    16,
                ),
                (
                    MAP,
                    "keySet",
                    "Ljava/util/concurrent/ConcurrentHashMap$KeySetView;",
                    24,
                ),
                (
                    MAP,
                    "table",
                    "[Ljava/util/concurrent/ConcurrentHashMap$Node;",
                    32,
                ),
                (MAP, "baseCount", "J", 40),
                (MAP, "cellsBusy", "I", 48),
                (MAP, "sizeCtl", "I", 52),
                (MAP, "transferIndex", "I", 56),
                (CELL, "value", "J", 8),
                (FILE, "path", "Ljava/lang/String;", 12),
                (FILE, "prefixLength", "I", 20),
            ] {
                assert_eq!(
                    offset(&e, owner, name, descriptor).unwrap(),
                    expected,
                    "{owner}.{name}"
                );
            }
        }
    }

    #[test]
    fn only_declared_instance_fields_on_verified_chains_are_accepted() {
        let mut e = Engine::new().unwrap();
        assert!(offset(&e, MAP, "NCPU", "I").is_err());
        assert!(offset(&e, MAP, "sizeCtl", "J").is_err());
        assert!(offset(&e, MAP, "keySet", "Ljava/util/Set;").is_err());
        assert!(offset(&e, "java/lang/String", "count", "I").is_err());
        definition(&mut e, ABSTRACT_MAP).fields.pop();
        assert!(offset(&e, MAP, "sizeCtl", "I").is_err());
        let mut e = Engine::new().unwrap();
        definition(&mut e, MAP).parent = Some("Ljava/lang/Object;".into());
        assert!(offset(&e, MAP, "sizeCtl", "I").is_err());
        let mut e = Engine::new().unwrap();
        definition(&mut e, CELL).fields[0].descriptor = "D".into();
        assert!(offset(&e, CELL, "value", "D").is_err());
    }

    #[test]
    fn apk_backed_declarations_cannot_supply_the_layout() {
        use crate::java::{source::Source, tests::minimal_dex};
        let dex = Arc::new(Source::from_bytes("classes.dex".into(), minimal_dex()).unwrap());
        for name in [OBJECT, ABSTRACT_MAP, MAP] {
            let mut e = Engine::new().unwrap();
            e.java_methods.classes.get_mut(name).unwrap().source = Some(Arc::clone(&dex));
            assert!(offset(&e, MAP, "baseCount", "J").is_err());
        }
    }

    #[test]
    fn type_order_fills_one_two_and_four_byte_gaps_before_extending_the_object() {
        // A superclass ending at 9 leaves three gaps when the first long aligns to 16.
        let expected = [
            ("a", "B", 38),
            ("z", "Z", 9),
            ("a", "S", 36),
            ("z", "C", 10),
            ("a", "F", 32),
            ("z", "I", 12),
            ("a", "D", 24),
            ("z", "J", 16),
        ];
        let fields = expected.map(|(name, ty, _)| instance_field(name, ty));
        for (name, ty, start) in expected {
            assert_eq!(layout(9, &fields, name, ty).unwrap(), (39, Some(start)));
        }
    }

    #[test]
    fn split_padding_belongs_only_to_the_class_that_created_it() {
        let fields = [
            instance_field("ref", "[B"),
            instance_field("long", "J"),
            instance_field("flag", "Z"),
            instance_field("next", "B"),
            instance_field("last", "B"),
        ];
        let (end, _) = layout(8, &fields[..2], "long", "J").unwrap();
        assert_eq!(end, 24);
        assert_eq!(
            layout(end, &fields[2..], "flag", "Z").unwrap(),
            (27, Some(24))
        );
        assert_eq!(layout(8, &fields, "flag", "Z").unwrap(), (24, Some(12)));
        assert_eq!(layout(8, &fields, "last", "B").unwrap(), (24, Some(13)));
        assert_eq!(layout(8, &fields, "next", "B").unwrap(), (24, Some(14)));
    }

    #[test]
    fn dex_order_uses_utf16_names_then_descriptors_within_the_reference_group() {
        let fields = [
            instance_field("\u{e000}", "Ljava/lang/Object;"),
            instance_field("\u{10000}", "[I"),
            instance_field("\u{10000}", "Ljava/lang/String;"),
        ];
        assert_eq!(
            layout(8, &fields, "\u{10000}", "Ljava/lang/String;").unwrap(),
            (20, Some(8))
        );
        assert_eq!(
            layout(8, &fields, "\u{10000}", "[I").unwrap(),
            (20, Some(12))
        );
    }
}
