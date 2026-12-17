//! Android 16 Paint.java:109–135,571–669. Construction of static state
//! does not initialize the native allocation registry holder.
pub(in crate::java) mod instance;
use super::class_value::{new_default, store};
use crate::java::{
    arrays, classes,
    constructors::{
        assign,
        class_value::{construct, enum_fields},
    },
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};

const PAINT: &str = "android/graphics/Paint";
const OBJECT: &str = "Ljava/lang/Object;";
const MAP: &str = "Ljava/util/HashMap;";
const GROUPS: [(&str, &str, [&str; 3]); 4] = [
    (
        "android/graphics/Paint$Style",
        "sStyleArray",
        ["FILL", "STROKE", "FILL_AND_STROKE"],
    ),
    (
        "android/graphics/Paint$Cap",
        "sCapArray",
        ["BUTT", "ROUND", "SQUARE"],
    ),
    (
        "android/graphics/Paint$Join",
        "sJoinArray",
        ["MITER", "ROUND", "BEVEL"],
    ),
    (
        "android/graphics/Paint$Align",
        "sAlignArray",
        ["LEFT", "CENTER", "RIGHT"],
    ),
];

fn enum_values(e: &mut Engine, owner: &str, labels: [&str; 3]) -> Result<(), Error> {
    let ty = format!("[L{owner};");
    let mut items = [0; 3];
    for (ordinal, label) in labels.into_iter().enumerate() {
        let string = e.intern_utf16_string(&label.encode_utf16().collect::<Vec<_>>())?;
        let id = construct(e, &["java/lang/Enum", owner], |e, id, class| {
            if class == "java/lang/Enum" {
                return enum_fields(e, id, string, ordinal as i32);
            }
            // Each of the four declarations assigns 0, 1, 2 in order.
            assign(e, id, class, "nativeInt", "I", Value::Int(ordinal as i32))
        })?;
        store(e, owner, label, &ty[1..], Operand::Reference(id))?;
        items[ordinal] = id;
    }
    let array = arrays::allocate(e, owner, &ty, 3)?;
    for (index, id) in items.into_iter().enumerate() {
        arrays::put_reference(e, array, index as i32, id)?;
    }
    store(e, owner, "$VALUES", &ty, Operand::Reference(array))
}

pub(super) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    if name != PAINT {
        let (_, _, labels) = GROUPS
            .into_iter()
            .find(|(owner, _, _)| *owner == name)
            .ok_or_else(|| Error::InvalidJavaObject("unknown Paint enum".into()))?;
        return enum_values(e, name, labels);
    }
    for (field, ty) in [("sCacheLock", OBJECT), ("sMinikinLocaleListIdCache", MAP)] {
        let id = new_default(e, PAINT, ty)?;
        store(e, PAINT, field, ty, Operand::Reference(id))?;
    }
    for (owner, field, labels) in GROUPS {
        let ty = format!("[L{owner};");
        let array = arrays::allocate(e, PAINT, &ty, 3)?;
        classes::initialize_engine(e, owner, e.current_tid)?;
        for (i, label) in labels.into_iter().enumerate() {
            let Value::Reference(id) =
                e.java_methods.classes[owner].fields[&(label.into(), ty[1..].into())]
            else {
                return Err(Error::InvalidJavaField(label.into()));
            };
            arrays::put_reference(e, array, i as i32, id)?;
        }
        store(e, PAINT, field, &ty, Operand::Reference(array))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes::State, instances::Construction};
    fn reference(e: &Engine, c: &str, k: &str, ty: &str) -> u64 {
        let Value::Reference(id) = e.java_methods.classes[c].fields[&(k.into(), ty.into())] else {
            panic!()
        };
        assert_ne!(id, 0);
        id
    }

    #[test]
    fn enum_initialization_is_independent_and_paint_keeps_separate_arrays() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, GROUPS[0].0, 1).unwrap();
        assert_eq!(e.java_methods.classes[PAINT].state, State::Uninitialized);
        classes::initialize_engine(&mut e, "android/text/TextPaint", 1).unwrap();
        assert_eq!(e.java_methods.classes[PAINT].state, State::Initialized);
        let lock = reference(&e, PAINT, "sCacheLock", OBJECT);
        let cache = reference(&e, PAINT, "sMinikinLocaleListIdCache", MAP);
        assert_ne!(lock, cache);
        assert_eq!(e.java_instances.values[&cache].class, "java/util/HashMap");
        assert_eq!(
            e.java_instances.values[&cache].construction,
            Construction::Complete
        );
        assert_eq!(
            e.java_methods.classes[PAINT].fields
                [&("HIDDEN_DEFAULT_PAINT_FLAGS".into(), "I".into())],
            Value::Int(0x502)
        );
        for (owner, field, labels) in GROUPS {
            let ty = format!("[L{owner};");
            let array = reference(&e, PAINT, field, &ty);
            let values = reference(&e, owner, "$VALUES", &ty);
            assert_ne!(array, values);
            for (i, label) in labels.into_iter().enumerate() {
                let id = reference(&e, owner, label, &ty[1..]);
                assert_eq!(arrays::get_reference(&e, array, i as i32).unwrap(), id);
                assert_eq!(arrays::get_reference(&e, values, i as i32).unwrap(), id);
                let fields = &e.java_instances.values[&id].fields;
                assert_eq!(
                    fields[&(owner.into(), "nativeInt".into(), "I".into())],
                    Value::Int(i as i32)
                );
                assert_eq!(
                    fields[&("java/lang/Enum".into(), "ordinal".into(), "I".into())],
                    Value::Int(i as i32)
                );
            }
        }
    }
}
