//! Android 16 ResolverStyle.java:77–114 and DecimalStyle.java:84–112,191–196.
use super::class_value::{initialize_enum_constants, store};
use crate::java::{
    constructors::{self, assign, class_value::construct},
    fields::Operand,
    instances,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
const RESOLVER: &str = "java/time/format/ResolverStyle";
const DECIMAL: &str = "java/time/format/DecimalStyle";
const MAP: &str = "Ljava/util/concurrent/ConcurrentHashMap;";
const CACHE: &str = "Ljava/util/concurrent/ConcurrentMap;";

pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    if owner == RESOLVER {
        return initialize_enum_constants(e, RESOLVER, ["STRICT", "SMART", "LENIENT"]);
    }
    if owner != DECIMAL {
        return Err(Error::JavaClassInitializationUnavailable(owner.into()));
    }
    let standard = construct(e, &[DECIMAL], |e, id, c| {
        for (name, unit) in [
            ("zeroDigit", b'0'),
            ("positiveSign", b'+'),
            ("negativeSign", b'-'),
            ("decimalSeparator", b'.'),
        ] {
            assign(e, id, c, name, "C", Value::Char(u16::from(unit)))?;
        }
        Ok(())
    })?;
    store(
        e,
        DECIMAL,
        "STANDARD",
        "Ljava/time/format/DecimalStyle;",
        Operand::Reference(standard),
    )?;
    // ConcurrentHashMap.java:841–843,892–902. For capacity 16, both
    // concurrency levels 1 and 2 leave the size calculation unchanged.
    let map = instances::allocate(e, DECIMAL, MAP)?;
    let target = MemberReference {
        owner: MAP.into(),
        name: "<init>".into(),
        descriptor: "(I)V".into(),
    };
    if !constructors::invoke_with_int(e, &target, map, 16)? {
        return Err(Error::JavaLinkingUnavailable(
            "missing ConcurrentHashMap(int)".into(),
        ));
    }
    store(e, DECIMAL, "CACHE", CACHE, Operand::Reference(map))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, classes};
    #[test]
    fn standard_symbols_cache_capacity_and_resolver_order() {
        let mut e = super::super::concurrent_map::tests::fixture();
        crate::jni::start_main(&mut e).unwrap();
        classes::initialize_engine(&mut e, RESOLVER, 1).unwrap();
        classes::initialize_engine(&mut e, DECIMAL, 1).unwrap();
        let slot = |owner: &str, name: &str, ty: &str| {
            let Value::Reference(id) =
                e.java_methods.classes[owner].fields[&(name.into(), ty.into())]
            else {
                panic!()
            };
            assert_ne!(id, 0);
            id
        };
        let order = slot(RESOLVER, "$VALUES", "[Ljava/time/format/ResolverStyle;");
        for (index, name) in ["STRICT", "SMART", "LENIENT"].into_iter().enumerate() {
            assert_eq!(
                arrays::get_reference(&e, order, index as i32).unwrap(),
                slot(RESOLVER, name, "Ljava/time/format/ResolverStyle;")
            );
        }
        let id = slot(DECIMAL, "STANDARD", "Ljava/time/format/DecimalStyle;");
        let units = [
            "zeroDigit",
            "positiveSign",
            "negativeSign",
            "decimalSeparator",
        ]
        .map(|k| {
            let Value::Char(unit) =
                e.java_instances.values[&id].fields[&(DECIMAL.into(), k.into(), "C".into())]
            else {
                panic!()
            };
            unit
        });
        assert_eq!(String::from_utf16(&units).unwrap(), "0+-.");
        let map = slot(DECIMAL, "CACHE", CACHE);
        assert_eq!(
            e.java_instances.values[&map].fields[&(
                "java/util/concurrent/ConcurrentHashMap".into(),
                "sizeCtl".into(),
                "I".into()
            )],
            Value::Int(32)
        );
    }
}
