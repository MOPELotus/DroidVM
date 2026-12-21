//! Startup writes to a private `ConcurrentHashMap`, checked through its normal get.
use super::super::{get, MAP, NODE};
use super::change;
use crate::java::{
    arrays,
    bootstrap::{concurrent_map::tests::fixture, new_default},
    instances::Construction,
    values::Value,
};
use crate::Engine;

const OBJECT: &str = "Ljava/lang/Object;";
const LINK: &str = "Ljava/util/concurrent/ConcurrentHashMap$Node;";
const TABLE: &str = "[Ljava/util/concurrent/ConcurrentHashMap$Node;";
const FORWARD: &str = "java/util/concurrent/ConcurrentHashMap$ForwardingNode";

fn new_map(e: &mut Engine) -> u64 {
    new_default(e, MAP, "Ljava/util/concurrent/ConcurrentHashMap;").unwrap()
}

fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Value {
    e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())].clone()
}

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> u64 {
    let Value::Reference(value) = field(e, id, owner, name, ty) else {
        panic!("expected {owner}.{name} reference");
    };
    value
}

fn check_map(e: &Engine, map: u64, count: usize, capacity: usize) -> u64 {
    assert_eq!(
        field(e, map, MAP, "baseCount", "J"),
        Value::Long(count as i64)
    );
    assert_eq!(
        field(e, map, MAP, "sizeCtl", "I"),
        Value::Int((capacity * 3 / 4) as i32)
    );
    assert_eq!(field(e, map, MAP, "transferIndex", "I"), Value::Int(0));
    assert_eq!(reference(e, map, MAP, "nextTable", TABLE), 0);
    let table = reference(e, map, MAP, "table", TABLE);
    if capacity == 0 {
        assert_eq!(table, 0);
    } else {
        assert_eq!(arrays::descriptor(e, table), Some(TABLE));
        assert_eq!(arrays::length(e, table).unwrap(), capacity);
    }
    table
}

#[test]
fn equal_string_replaces_only_the_value_and_colliding_keys_can_be_removed_independently() {
    let mut e = fixture();
    let map = new_map(&mut e);
    let [a, b, equal_a, equal_b, first, second, replacement] =
        ["Aa", "BB", "Aa", "BB", "first", "second", "replacement"]
            .map(|s| e.new_string(s).unwrap());
    assert_ne!(a, equal_a);
    assert_ne!(b, equal_b);
    assert_eq!(change(&mut e, map, a, None).unwrap(), 0);
    check_map(&e, map, 0, 0);
    assert_eq!(change(&mut e, map, a, Some(first)).unwrap(), 0);
    assert_eq!(change(&mut e, map, b, Some(second)).unwrap(), 0);
    let table = check_map(&e, map, 2, 16);
    // Both hash codes are 2112, hence both keys reside in bin zero.
    let head = arrays::get_reference(&e, table, 0).unwrap();
    let tail = reference(&e, head, NODE, "next", LINK);
    for (node, key) in [(head, a), (tail, b)] {
        assert_eq!(field(&e, node, NODE, "hash", "I"), Value::Int(2112));
        assert_eq!(reference(&e, node, NODE, "key", OBJECT), key);
    }
    assert_eq!(reference(&e, tail, NODE, "next", LINK), 0);
    assert_eq!(
        change(&mut e, map, equal_b, Some(replacement)).unwrap(),
        second
    );
    assert_eq!(check_map(&e, map, 2, 16), table);
    assert_eq!(reference(&e, head, NODE, "next", LINK), tail);
    assert_eq!(reference(&e, tail, NODE, "key", OBJECT), b);
    assert_eq!(reference(&e, tail, NODE, "val", OBJECT), replacement);
    assert_eq!(get(&mut e, map, equal_a).unwrap(), first);
    assert_eq!(get(&mut e, map, b).unwrap(), replacement);
    assert_eq!(get(&mut e, map, equal_b).unwrap(), replacement);

    assert_eq!(change(&mut e, map, equal_b, None).unwrap(), replacement);
    assert_eq!(change(&mut e, map, b, None).unwrap(), 0);
    assert_eq!(reference(&e, head, NODE, "next", LINK), 0);
    assert_eq!(get(&mut e, map, b).unwrap(), 0);
    assert_eq!(check_map(&e, map, 1, 16), table);
    assert_eq!(change(&mut e, map, b, Some(second)).unwrap(), 0);
    assert_eq!(change(&mut e, map, equal_a, None).unwrap(), first);
    assert_eq!(get(&mut e, map, a).unwrap(), 0);
    assert_eq!(get(&mut e, map, equal_b).unwrap(), second);
    assert_eq!(change(&mut e, map, b, None).unwrap(), second);
    assert_eq!(check_map(&e, map, 0, 16), table);
    assert_eq!(arrays::get_reference(&e, table, 0).unwrap(), 0);
}

fn check_transfer(e: &Engine, old: u64, new: u64) {
    assert_ne!(old, new);
    let forward = arrays::get_reference(e, old, 0).unwrap();
    let marker = &e.java_instances.values[&forward];
    assert_eq!(marker.class, FORWARD);
    assert_eq!(marker.construction, Construction::Complete);
    assert_eq!(field(e, forward, NODE, "hash", "I"), Value::Int(-1));
    for (name, ty) in [("key", OBJECT), ("val", OBJECT), ("next", LINK)] {
        assert_eq!(reference(e, forward, NODE, name, ty), 0);
    }
    assert_eq!(reference(e, forward, FORWARD, "nextTable", TABLE), new);
    for i in 0..arrays::length(e, old).unwrap() {
        assert_eq!(arrays::get_reference(e, old, i as i32).unwrap(), forward);
    }
}

#[test]
fn growth_at_twelve_twenty_four_and_forty_eight_moves_every_bin_and_preserves_all_entries() {
    let mut e = fixture();
    let map = new_map(&mut e);
    let mut entries = Vec::new();
    let mut table = check_map(&e, map, 0, 0);
    let mut transfers = Vec::new();
    for i in 0..48_u16 {
        // Six distinct hashes per initial bucket. Their 16, 32 and 64 bits
        // force low/high splits at each doubling without requiring a tree bin.
        let unit = 0x100 + (i % 6) * 16 + i / 6;
        let key = e.new_utf16_string(&[unit]).unwrap();
        let value = e.new_string(&format!("value-{i}")).unwrap();
        assert_eq!(change(&mut e, map, key, Some(value)).unwrap(), 0);
        entries.push((key, value));
        let count = entries.len();
        let capacity = match count {
            1..=11 => 16,
            12..=23 => 32,
            24..=47 => 64,
            _ => 128,
        };
        let current = check_map(&e, map, count, capacity);
        if matches!(count, 12 | 24 | 48) {
            check_transfer(&e, table, current);
            transfers.push((table, current));
            for &(query, expected) in &entries {
                assert_eq!(get(&mut e, map, query).unwrap(), expected);
            }
        } else if count > 1 {
            assert_eq!(current, table);
        }
        table = current;
    }
    // Later resizes must not retarget an earlier transfer's shared marker.
    for (old, new) in transfers {
        check_transfer(&e, old, new);
    }
}

#[test]
fn split_reuses_only_the_last_run_and_prepends_earlier_copies() {
    let mut e = fixture();
    let map = new_map(&mut e);
    let keys = ["A", "Q", "a", "q", "1"].map(|k| e.new_string(k).unwrap());
    for k in keys {
        change(&mut e, map, k, Some(k)).unwrap();
    }
    let old = check_map(&e, map, 5, 16);
    let first = arrays::get_reference(&e, old, 1).unwrap();
    let before = super::chain(&mut e, first).unwrap();
    for k in ["B", "C", "D", "E", "F", "G", "H"] {
        let id = e.new_string(k).unwrap();
        change(&mut e, map, id, Some(id)).unwrap();
    }
    let new = check_map(&e, map, 12, 32);
    for (index, order) in [(1, vec![2, 0]), (17, vec![1, 3, 4])] {
        let head = arrays::get_reference(&e, new, index).unwrap();
        let nodes = super::chain(&mut e, head).unwrap();
        assert_eq!(nodes.len(), order.len());
        for (node, prior) in nodes.iter().zip(order) {
            assert_eq!(node.key, keys[prior]);
            assert_eq!(node.id == before[prior].id, prior >= 3);
        }
    }
}

#[test]
fn integer_put_growth_and_exact_replacement_references() {
    use super::super::put;
    use crate::java::boxed::new_integer;
    let mut e = fixture();
    let map = new_map(&mut e);
    check_map(&e, map, 0, 0);
    let mut entries = Vec::new();
    for i in 0..26 {
        let key = new_integer(&mut e, i).unwrap();
        let value = e.new_string(&format!("value-{i}")).unwrap();
        assert_eq!(put(&mut e, map, key, value).unwrap(), 0);
        let capacity = if i < 11 {
            16
        } else if i < 23 {
            32
        } else {
            64
        };
        check_map(&e, map, i as usize + 1, capacity);
        entries.push((key, value));
    }
    let table = check_map(&e, map, 26, 64);
    for (i, &(key, value)) in entries.iter().enumerate() {
        assert_eq!(get(&mut e, map, key).unwrap(), value);
        let node = arrays::get_reference(&e, table, i as i32).unwrap();
        assert_eq!(reference(&e, node, NODE, "key", OBJECT), key);
        assert_eq!(reference(&e, node, NODE, "next", LINK), 0);
    }
    for i in 26..64 {
        assert_eq!(arrays::get_reference(&e, table, i).unwrap(), 0);
    }
    for i in [0, 11, 23, 25] {
        let key = new_integer(&mut e, i as i32).unwrap();
        let value = e.new_string("replacement").unwrap();
        assert_eq!(put(&mut e, map, key, value).unwrap(), entries[i].1);
        assert_eq!(put(&mut e, map, key, value).unwrap(), value);
        assert_eq!(check_map(&e, map, 26, 64), table);
    }
}

#[test]
fn integer_hash_equality_nulls_and_collision() {
    use super::super::{put, spread};
    use crate::java::boxed::new_integer;
    for (input, expected) in [
        (0, 0),
        (25, 0x19),
        (65536, 0x10001),
        (u32::MAX, 0x7fff_0000),
        (0x8000_0000, 0x8000),
    ] {
        assert_eq!(spread(input), expected);
    }
    let mut e = fixture();
    let map = new_map(&mut e);
    let value = e.new_string("value").unwrap();
    let key = new_integer(&mut e, 5).unwrap();
    for (k, v) in [(0, value), (key, 0)] {
        let Err(crate::Error::UncaughtJavaException { object }) = put(&mut e, map, k, v) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        check_map(&e, map, 0, 0);
    }
    assert!(matches!(
        get(&mut e, map, 0),
        Err(crate::Error::UncaughtJavaException { .. })
    ));
    for number in [5, 128, -1, i32::MIN, 65536, 1, 17] {
        let key = new_integer(&mut e, number).unwrap();
        let equal = new_integer(&mut e, number).unwrap();
        assert_ne!(key, equal);
        assert_eq!(put(&mut e, map, key, value).unwrap(), 0);
        assert_eq!(get(&mut e, map, equal).unwrap(), value);
        assert_eq!(put(&mut e, map, equal, value).unwrap(), value);
    }
    let string = e.new_string("1").unwrap();
    assert_eq!(get(&mut e, map, string).unwrap(), 0);
    assert_eq!(put(&mut e, map, string, value).unwrap(), 0);
    let missing = new_integer(&mut e, 999).unwrap();
    assert_eq!(get(&mut e, map, missing).unwrap(), 0);
    let incomplete = new_integer(&mut e, 3).unwrap();
    e.java_instances
        .values
        .get_mut(&incomplete)
        .unwrap()
        .construction = Construction::Failed;
    assert!(put(&mut e, map, incomplete, value).is_err());
    assert!(get(&mut e, map, incomplete).is_err());
    assert!(put(&mut e, map, map, value).is_err());
    check_map(&e, map, 8, 16);
}

// Fixed oracle: Zulu 21, --add-opens java.base/java.util.concurrent=ALL-UNNAMED.
#[test]
#[allow(clippy::too_many_lines)] // Literal JDK insertion and lookup tables.
fn jdk21_map_put_get_growth_overwrite_and_nulls() {
    use super::super::put;
    use crate::java::boxed::new_integer;
    let mut e = fixture();
    let map = new_map(&mut e);
    // (key, size, table.length, sizeCtl); every put returned null.
    let inserts = [
        (0, 1, 16, 12),
        (1, 2, 16, 12),
        (2, 3, 16, 12),
        (3, 4, 16, 12),
        (4, 5, 16, 12),
        (5, 6, 16, 12),
        (6, 7, 16, 12),
        (7, 8, 16, 12),
        (8, 9, 16, 12),
        (9, 10, 16, 12),
        (10, 11, 16, 12),
        (11, 12, 32, 24),
        (12, 13, 32, 24),
        (13, 14, 32, 24),
        (14, 15, 32, 24),
        (15, 16, 32, 24),
        (16, 17, 32, 24),
        (17, 18, 32, 24),
        (18, 19, 32, 24),
        (19, 20, 32, 24),
        (20, 21, 32, 24),
        (21, 22, 32, 24),
        (22, 23, 32, 24),
        (23, 24, 64, 48),
        (24, 25, 64, 48),
        (25, 26, 64, 48),
    ];
    for (i, size, capacity, ctl) in inserts {
        let key = new_integer(&mut e, i).unwrap();
        let value = e.new_string(&format!("v{i}")).unwrap();
        assert_eq!(put(&mut e, map, key, value).unwrap(), 0);
        check_map(&e, map, size, capacity);
        assert_eq!(field(&e, map, MAP, "sizeCtl", "I"), Value::Int(ctl));
    }
    let reads = [
        (0, "v0"),
        (1, "v1"),
        (2, "v2"),
        (3, "v3"),
        (4, "v4"),
        (5, "v5"),
        (6, "v6"),
        (7, "v7"),
        (8, "v8"),
        (9, "v9"),
        (10, "v10"),
        (11, "v11"),
        (12, "v12"),
        (13, "v13"),
        (14, "v14"),
        (15, "v15"),
        (16, "v16"),
        (17, "v17"),
        (18, "v18"),
        (19, "v19"),
        (20, "v20"),
        (21, "v21"),
        (22, "v22"),
        (23, "v23"),
        (24, "v24"),
        (25, "v25"),
    ];
    for (i, expected) in reads {
        let key = new_integer(&mut e, i).unwrap();
        let got = get(&mut e, map, key).unwrap();
        assert_eq!(
            crate::strings::contents(&e, got).unwrap().as_ref(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
    }
    for (i, expected, size) in [
        (0, "v0", 26),
        (11, "v11", 26),
        (23, "v23", 26),
        (25, "v25", 26),
    ] {
        let key = new_integer(&mut e, i).unwrap();
        let value = e.new_string(&format!("w{i}")).unwrap();
        let old = put(&mut e, map, key, value).unwrap();
        assert_eq!(
            crate::strings::contents(&e, old).unwrap().as_ref(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
        check_map(&e, map, size, 64);
        assert_eq!(get(&mut e, map, key).unwrap(), value);
    }
    let k1 = e.new_string("k1").unwrap();
    let k2 = e.new_string("k1").unwrap();
    assert_ne!(k1, k2);
    let a = e.new_string("a").unwrap();
    let b = e.new_string("b").unwrap();
    assert_eq!(put(&mut e, map, k1, a).unwrap(), 0);
    assert_eq!(put(&mut e, map, k2, b).unwrap(), a);
    assert_eq!(get(&mut e, map, k1).unwrap(), b);
    check_map(&e, map, 27, 64);
    for (key, value) in [(0, a), (k1, 0)] {
        assert!(
            matches!(put(&mut e,map,key,value),Err(crate::Error::UncaughtJavaException{object}) if e.java_instances.values[&object].class=="java/lang/NullPointerException")
        );
        check_map(&e, map, 27, 64);
    }
}

#[test]
fn class_mirror_keys_remain_distinct_across_mixed_collisions_and_resize() {
    use super::super::put;
    use crate::java::boxed::new_integer;
    let mut e = fixture();
    let map = new_map(&mut e);
    let first = e.intern_class("java/lang/String").unwrap();
    let second = e.intern_class("[I").unwrap();
    let text = e.new_string("Aa").unwrap();
    let number = new_integer(&mut e, 2112).unwrap();
    // Force identical full hashes for two different mirrors, "Aa" and 2112.
    for id in [first, second] {
        e.java_methods.identity_hashes.insert(id, 2112);
    }
    let keys = [first, second, text, number];
    for key in keys {
        assert_eq!(put(&mut e, map, key, key).unwrap(), 0);
    }
    check_map(&e, map, 4, 16);
    for i in 1..=8 {
        let extra = new_integer(&mut e, i).unwrap();
        assert_eq!(put(&mut e, map, extra, text).unwrap(), 0);
    }
    check_map(&e, map, 12, 32);
    for key in keys {
        assert_eq!(get(&mut e, map, key).unwrap(), key);
    }
    let same = e.intern_class("java/lang/String").unwrap();
    assert_eq!(put(&mut e, map, same, number).unwrap(), first);
    assert_eq!(get(&mut e, map, first).unwrap(), number);
    assert_eq!(get(&mut e, map, second).unwrap(), second);
    check_map(&e, map, 12, 32);
}
