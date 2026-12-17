//! Android 16 JSONObject.java:91,108–127. The Java null sentinel is distinct
//! from a null reference. Each object owns a separate insertion-ordered map.
use super::{class_value::store, new_default};
use crate::java::{
    constructors::{assign, class_value},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};

pub(in crate::java) const OWNER: &str = "org/json/JSONObject";
const MAP: &str = "Ljava/util/LinkedHashMap;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    // Double.java:642–644,723–725. valueOf allocates a new Double.
    let negative_zero = class_value::construct(
        e,
        &["java/lang/Number", "java/lang/Double"],
        |e, id, owner| {
            if owner == "java/lang/Double" {
                assign(
                    e,
                    id,
                    owner,
                    "value",
                    "D",
                    Value::DoubleBits((-0.0_f64).to_bits()),
                )?;
            }
            Ok(())
        },
    )?;
    store(
        e,
        OWNER,
        "NEGATIVE_ZERO",
        "Ljava/lang/Double;",
        Operand::Reference(negative_zero),
    )?;
    let sentinel = class_value::construct(e, &["org/json/JSONObject$1"], |_, _, _| Ok(()))?;
    store(
        e,
        OWNER,
        "NULL",
        "Ljava/lang/Object;",
        Operand::Reference(sentinel),
    )
}

pub(in crate::java) fn construct(e: &mut Engine, id: u64) -> Result<(), Error> {
    let map = new_default(e, OWNER, MAP)?;
    assign(e, id, OWNER, "nameValuePairs", MAP, Value::Reference(map))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap::charset::table::mutation, classes, instances::Construction};

    #[test]
    fn class_constants_are_initialized_once_while_each_instance_owns_its_mapping() {
        let mut e = Engine::new().unwrap();
        let a = new_default(&mut e, OWNER, "Lorg/json/JSONObject;").unwrap();
        let constants = |e: &Engine, name: &str, ty: &str| {
            let Value::Reference(id) =
                e.java_methods.classes[OWNER].fields[&(name.into(), ty.into())]
            else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&id].construction,
                Construction::Complete
            );
            id
        };
        let zero = constants(&e, "NEGATIVE_ZERO", "Ljava/lang/Double;");
        assert_eq!(
            e.java_instances.values[&zero].fields
                [&("java/lang/Double".into(), "value".into(), "D".into())],
            Value::DoubleBits(1 << 63)
        );
        let sentinel = constants(&e, "NULL", "Ljava/lang/Object;");
        assert_eq!(
            e.java_instances.values[&sentinel].class,
            "org/json/JSONObject$1"
        );
        let tid = e.current_tid;
        classes::initialize_engine(&mut e, OWNER, tid).unwrap();
        let b = new_default(&mut e, OWNER, "Lorg/json/JSONObject;").unwrap();
        assert_eq!(zero, constants(&e, "NEGATIVE_ZERO", "Ljava/lang/Double;"));
        assert_eq!(sentinel, constants(&e, "NULL", "Ljava/lang/Object;"));
        let map = |id| {
            let Value::Reference(map) = e.java_instances.values[&id].fields
                [&(OWNER.into(), "nameValuePairs".into(), MAP.into())]
            else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&map].class,
                "java/util/LinkedHashMap"
            );
            assert_eq!(
                mutation::integer(&e, map, "java/util/HashMap", "size").unwrap(),
                0
            );
            map
        };
        assert_ne!(map(a), map(b));
    }
}
