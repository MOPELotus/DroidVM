//! Android 16 Charset.java 323–331, 402–403 and ThreadLocal.java 87–107.
mod lookup;
pub(in crate::java) mod table;
use super::class_value::{new_default, store};
use crate::java::{atomic, classes, constructors, fields::Operand, instances, values::Value};
use crate::{Engine, Error};
pub(in crate::java) use lookup::{declared, default_charset, definitions, for_name};

const CHARSET: &str = "java/nio/charset/Charset";
const LOCAL: &str = "java/lang/ThreadLocal";
const LOCAL_TYPE: &str = "Ljava/lang/ThreadLocal;";
const COUNTER: &str = "Ljava/util/concurrent/atomic/AtomicInteger;";
const MAP: &str = "Ljava/util/HashMap;";

pub(super) fn initialize_hash_set(e: &mut Engine) -> Result<(), Error> {
    let owner = "java/util/HashSet";
    let ty = "Ljava/lang/Object;";
    let present = new_default(e, owner, ty)?;
    store(e, owner, "PRESENT", ty, Operand::Reference(present))
}

pub(super) fn initialize_thread_local(e: &mut Engine) -> Result<(), Error> {
    let counter = new_default(e, LOCAL, COUNTER)?;
    store(
        e,
        LOCAL,
        "nextHashCode",
        COUNTER,
        Operand::Reference(counter),
    )
}

pub(in crate::java) fn next_thread_local_hash(e: &mut Engine) -> Result<i32, Error> {
    let fields = &e.java_methods.classes[LOCAL].fields;
    let (Some(Value::Reference(counter)), Some(Value::Int(step))) = (
        fields.get(&("nextHashCode".into(), COUNTER.into())),
        fields.get(&("HASH_INCREMENT".into(), "I".into())),
    ) else {
        return Err(Error::InvalidJavaObject(
            "missing ThreadLocal hash counter".into(),
        ));
    };
    atomic::get_and_add(e, *counter, *step)
}

fn new_gate(e: &mut Engine) -> Result<u64, Error> {
    let gate = instances::allocate(e, CHARSET, LOCAL_TYPE)?;
    let hash = next_thread_local_hash(e)?;
    constructors::bootstrap(
        e,
        gate,
        LOCAL,
        &[("threadLocalHashCode", "I", Value::Int(hash))],
    )?;
    Ok(gate)
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    super::shapes::set_array(e, CHARSET, "zeroAliases", "[Ljava/lang/String;", 0)?;
    let map = new_default(e, CHARSET, MAP)?;
    store(e, CHARSET, "cache2", MAP, Operand::Reference(map))?;
    let gate = new_gate(e)?;
    store(e, CHARSET, "gate", LOCAL_TYPE, Operand::Reference(gate))
}

pub(super) fn initialize_standard_charsets(e: &mut Engine) -> Result<(), Error> {
    const OWNER: &str = "java/nio/charset/StandardCharsets";
    const TYPE: &str = "Ljava/nio/charset/Charset;";
    // The first Charset.forName triggers Charset.<clinit> on a real VM.
    classes::initialize_engine(e, CHARSET, e.current_tid)?;
    // Android 16 StandardCharsets.java field declaration order.
    for (field, encoding) in [
        ("US_ASCII", "US-ASCII"),
        ("ISO_8859_1", "ISO-8859-1"),
        ("UTF_8", "UTF-8"),
        ("UTF_16BE", "UTF-16BE"),
        ("UTF_16LE", "UTF-16LE"),
        ("UTF_16", "UTF-16"),
    ] {
        let name = e.new_string(encoding)?;
        let charset = lookup::for_name(e, name)?;
        store(e, OWNER, field, TYPE, Operand::Reference(charset))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, instances::Construction};
    #[test]
    fn set_sentinel_is_a_single_constructed_object() {
        let mut e = Engine::new().unwrap();
        let owner = "java/util/HashSet";
        let key = ("PRESENT".into(), "Ljava/lang/Object;".into());
        classes::initialize_engine(&mut e, owner, 1).unwrap();
        let Value::Reference(id) = e.java_methods.classes[owner].fields[&key] else {
            panic!()
        };
        assert_eq!(e.java_instances.values[&id].class, "java/lang/Object");
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Complete
        );
        classes::initialize_engine(&mut e, owner, 1).unwrap();
        assert_eq!(
            e.java_methods.classes[owner].fields[&key],
            Value::Reference(id)
        );
    }
    #[test]
    fn standard_charsets_are_cached_in_source_order_and_reused() {
        let mut e = Engine::new().unwrap();
        let owner = "java/nio/charset/StandardCharsets";
        classes::initialize_engine(&mut e, owner, 1).unwrap();
        let expected = [
            ("US_ASCII", "US-ASCII"),
            ("ISO_8859_1", "ISO-8859-1"),
            ("UTF_8", "UTF-8"),
            ("UTF_16BE", "UTF-16BE"),
            ("UTF_16LE", "UTF-16LE"),
            ("UTF_16", "UTF-16"),
        ];
        for (field, name) in expected {
            let key = (field.into(), "Ljava/nio/charset/Charset;".into());
            let Value::Reference(id) = e.java_methods.classes[owner].fields[&key] else {
                panic!("missing {field}")
            };
            assert_ne!(id, 0);
            let actual = e.java_instances.values[&id].fields.get(&(
                CHARSET.into(),
                "name".into(),
                "Ljava/lang/String;".into(),
            ));
            let Some(Value::Reference(text)) = actual else {
                panic!("missing canonical name for {field}")
            };
            let units = crate::strings::contents(&e, *text).unwrap();
            assert!(units.iter().copied().eq(name.encode_utf16()));
        }
        let utf8 = e.java_methods.classes[owner]
            .fields
            .get(&("UTF_8".into(), "Ljava/nio/charset/Charset;".into()))
            .map(|value| match value {
                Value::Reference(id) => *id,
                other => panic!("unexpected UTF_8 value {other:?}"),
            })
            .unwrap();
        let requested = e.new_string("UTF-8").unwrap();
        assert_eq!(lookup::for_name(&mut e, requested).unwrap(), utf8);
    }

    #[test]
    fn initializes_empty_cache_and_an_independent_provider_gate() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, CHARSET, 1).unwrap();
        let fields = &e.java_methods.classes[CHARSET].fields;
        let Value::Reference(aliases) =
            fields[&("zeroAliases".into(), "[Ljava/lang/String;".into())]
        else {
            panic!()
        };
        assert_eq!(crate::java::arrays::length(&e, aliases).unwrap(), 0);
        for (key, ty) in [
            ("cache1", "Ljava/util/Map$Entry;"),
            ("defaultCharset", "Ljava/nio/charset/Charset;"),
        ] {
            assert_eq!(fields[&(key.into(), ty.into())], Value::Reference(0));
        }
        let Value::Reference(map) = fields[&("cache2".into(), MAP.into())] else {
            panic!()
        };
        let instance = &e.java_instances.values[&map];
        assert_eq!(instance.construction, Construction::Complete);
        assert_eq!(
            instance.fields[&("java/util/HashMap".into(), "size".into(), "I".into())],
            Value::Int(0)
        );
        let Value::Reference(gate) = fields[&("gate".into(), LOCAL_TYPE.into())] else {
            panic!()
        };
        let key = (LOCAL.into(), "threadLocalHashCode".into(), "I".into());
        assert_eq!(e.java_instances.values[&gate].fields[&key], Value::Int(0));
        classes::initialize_engine(&mut e, CHARSET, 1).unwrap();
        let next = new_gate(&mut e).unwrap();
        assert_ne!(next, gate);
        assert_eq!(
            e.java_instances.values[&next].fields[&key],
            Value::Int(0x61c8_8647)
        );
    }
}
