//! Android 16 TypedValue.java:196–254,264–269,761–766.
use super::class_value::store;
use crate::java::{arrays, fields::Operand};
use crate::{Engine, Error};

const OWNER: &str = "android/util/TypedValue";
const STRINGS: &str = "[Ljava/lang/String;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let radix = arrays::allocate(e, OWNER, "[F", 4)?;
    for (i, shift) in [8, 15, 23, 31].into_iter().enumerate() {
        let scale = f32::from_bits((127_u32 - shift) << 23);
        arrays::put_element(e, radix, i as i32, "[F", &scale.to_le_bytes())?;
    }
    store(e, OWNER, "RADIX_MULTS", "[F", Operand::Reference(radix))?;
    for (field, units) in [
        (
            "DIMENSION_UNIT_STRS",
            &["px", "dip", "sp", "pt", "in", "mm"][..],
        ),
        ("FRACTION_UNIT_STRS", &["%", "%p"][..]),
    ] {
        let array = arrays::allocate(e, OWNER, STRINGS, units.len() as i32)?;
        for (i, unit) in units.iter().enumerate() {
            let text = e.intern_utf16_string(&unit.encode_utf16().collect::<Vec<_>>())?;
            arrays::put_reference(e, array, i as i32, text)?;
        }
        store(e, OWNER, field, STRINGS, Operand::Reference(array))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap::new_default, values::Value};
    #[test]
    fn typed_value_initializes_units_once_and_defaults_per_instance() {
        let mut e = Engine::new().unwrap();
        let create = |e: &mut Engine| new_default(e, OWNER, "Landroid/util/TypedValue;").unwrap();
        let id = create(&mut e);
        let static_array = |e: &Engine, name: &str, ty: &str| {
            let Value::Reference(id) =
                e.java_methods.classes[OWNER].fields[&(name.into(), ty.into())]
            else {
                panic!()
            };
            id
        };
        let radix = static_array(&e, "RADIX_MULTS", "[F");
        let other = create(&mut e);
        assert_ne!(id, other);
        assert_eq!(static_array(&e, "RADIX_MULTS", "[F"), radix);
        for object in [id, other] {
            let field = |key: &str, ty: &str| {
                e.java_instances.values[&object].fields[&(OWNER.into(), key.into(), ty.into())]
                    .clone()
            };
            assert_eq!(field("changingConfigurations", "I"), Value::Int(-1));
            assert_eq!(field("usesFeatureFlags", "Z"), Value::Boolean(false));
            assert_eq!(
                field("string", "Ljava/lang/CharSequence;"),
                Value::Reference(0)
            );
        }
        for (i, expected) in [0x3b80_0000u32, 0x3800_0000, 0x3400_0000, 0x3000_0000]
            .into_iter()
            .enumerate()
        {
            assert_eq!(
                arrays::element(&e, radix, i as i32).unwrap().1,
                expected.to_le_bytes()
            );
        }
        for (field, n, expected) in [
            ("DIMENSION_UNIT_STRS", 6, "mm"),
            ("FRACTION_UNIT_STRS", 2, "%p"),
        ] {
            let array = static_array(&e, field, STRINGS);
            assert_eq!(arrays::length(&e, array).unwrap(), n);
            let last = arrays::get_reference(&e, array, n as i32 - 1).unwrap();
            assert_eq!(
                last,
                e.intern_utf16_string(&expected.encode_utf16().collect::<Vec<_>>())
                    .unwrap()
            );
        }
    }
}
