//! Android 16 Long.java:75–96 Double.java:158–258 and Void.TYPE.
use super::class_value::store;
use crate::java::{fields::Operand, types};
use crate::{Engine, Error};

pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    let descriptor = match owner {
        "java/lang/Long" => "J",
        "java/lang/Double" => "D",
        "java/lang/Void" => "V",
        _ => return Err(Error::JavaClassInitializationUnavailable(owner.into())),
    };
    let primitive = types::resolve(e, owner, descriptor)?;
    store(
        e,
        owner,
        "TYPE",
        "Ljava/lang/Class;",
        Operand::Reference(primitive),
    )
}

// Long.java:1191–1213. Android omits CDS import. Reuse only an exact-size
// archived array, publishing the new array after all elements are ready.
pub(super) fn initialize_cache(e: &mut Engine, owner: &str) -> Result<(), Error> {
    use crate::java::{
        arrays,
        boxed::{new_long, LONG_ARRAY, LONG_CACHE},
        values::Value,
    };
    if owner != LONG_CACHE {
        return Err(Error::JavaClassInitializationUnavailable(owner.into()));
    }
    let Some(&Value::Reference(mut array)) = e.java_methods.classes[owner]
        .fields
        .get(&("archivedCache".into(), LONG_ARRAY.into()))
    else {
        return Err(Error::InvalidJavaField("LongCache.archivedCache".into()));
    };
    if array == 0 || arrays::length(e, array)? != 256 {
        array = arrays::allocate(e, owner, LONG_ARRAY, 256)?;
        for i in 0..256 {
            let object = new_long(e, i64::from(i) - 128)?;
            arrays::put_reference(e, array, i, object)?;
        }
        store(
            e,
            owner,
            "archivedCache",
            LONG_ARRAY,
            Operand::Reference(array),
        )?;
    }
    store(e, owner, "cache", LONG_ARRAY, Operand::Reference(array))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, values::Value};

    #[test]
    fn wide_primitive_mirrors_and_raw_constants_are_exact() {
        let mut e = Engine::new().unwrap();
        for (owner, descriptor) in [("java/lang/Long", "J"), ("java/lang/Double", "D")] {
            classes::initialize_engine(&mut e, owner, 1).unwrap();
            let mirror = types::resolve(&mut e, owner, descriptor).unwrap();
            let fields = &e.java_methods.classes[owner].fields;
            assert_eq!(
                fields[&("TYPE".into(), "Ljava/lang/Class;".into())],
                Value::Reference(mirror)
            );
            if descriptor == "J" {
                assert_eq!(
                    fields[&("MAX_VALUE".into(), "J".into())],
                    Value::Long(i64::MAX)
                );
                assert_eq!(
                    fields[&("MIN_VALUE".into(), "J".into())],
                    Value::Long(i64::MIN)
                );
            } else {
                for (key, value) in [
                    ("MAX_VALUE", f64::MAX),
                    ("MIN_VALUE", f64::from_bits(1)),
                    ("MIN_NORMAL", f64::MIN_POSITIVE),
                    ("NEGATIVE_INFINITY", f64::NEG_INFINITY),
                    ("POSITIVE_INFINITY", f64::INFINITY),
                    ("NaN", f64::NAN),
                ] {
                    assert_eq!(
                        fields[&(key.into(), "D".into())],
                        Value::DoubleBits(value.to_bits())
                    );
                }
            }
        }
    }
}
