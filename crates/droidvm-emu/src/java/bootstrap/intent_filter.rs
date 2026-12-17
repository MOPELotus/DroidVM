//! Android 16 IntentFilter.java:161–374,470–486,2937–2946.
use crate::java::{constructors::assign, values::Value};
use crate::{Engine, Error};

#[cfg(test)]
mod action_tests;
mod actions;
mod schemes;
pub(in crate::java) use actions::{declared, definitions, invoke};

pub(in crate::java) const OWNER: &str = "android/content/IntentFilter";
const SET: &str = "Landroid/util/ArraySet;";
const EMPTIES: [(&str, &str); 5] = [
    ("EMPTY_INT_ARRAY", "[I"),
    ("EMPTY_LONG_ARRAY", "[J"),
    ("EMPTY_DOUBLE_ARRAY", "[D"),
    ("EMPTY_STRING_ARRAY", "[Ljava/lang/String;"),
    ("EMPTY_BOOLEAN_ARRAY", "[Z"),
];

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    for (name, descriptor) in EMPTIES {
        super::shapes::set_array(e, OWNER, name, descriptor, 0)?;
    }
    super::parcelling::creator(e, OWNER)
}

pub(in crate::java) fn construct(
    e: &mut Engine,
    id: u64,
    argument: Option<&Value>,
) -> Result<(), Error> {
    assign(e, id, OWNER, "mPriority", "I", Value::Int(0))?;
    let actions = super::new_default(e, OWNER, SET)?;
    assign(e, id, OWNER, "mActions", SET, Value::Reference(actions))?;
    match argument {
        None => Ok(()),
        Some(Value::Reference(action)) => actions::add(e, actions, *action),
        Some(_) => Err(Error::InvalidJavaMethod(
            "invalid IntentFilter constructor argument".into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, instances::Construction};
    #[test]
    fn empty_filters_share_class_constants_but_not_their_action_sets() {
        let mut e = Engine::new().unwrap();
        let mut sets = std::collections::HashSet::new();
        for _ in 0..2 {
            let id =
                super::super::new_default(&mut e, OWNER, "Landroid/content/IntentFilter;").unwrap();
            let v = &e.java_instances.values[&id];
            assert_eq!(v.construction, Construction::Complete);
            assert_eq!(
                v.fields[&(OWNER.into(), "mPriority".into(), "I".into())],
                Value::Int(0)
            );
            let Value::Reference(actions) =
                v.fields[&(OWNER.into(), "mActions".into(), SET.into())]
            else {
                panic!()
            };
            assert!(sets.insert(actions));
            let set = &e.java_instances.values[&actions];
            assert_eq!(set.class, "android/util/ArraySet");
            assert_eq!(set.construction, Construction::Complete);
            assert_eq!(
                set.fields[&(set.class.clone(), "mSize".into(), "I".into())],
                Value::Int(0)
            );
        }
        let fields = &e.java_methods.classes[OWNER].fields;
        for (name, ty) in EMPTIES {
            let Value::Reference(id) = fields[&(name.into(), ty.into())] else {
                panic!()
            };
            assert_eq!(arrays::descriptor(&e, id), Some(ty));
            assert_eq!(arrays::length(&e, id).unwrap(), 0);
        }
        let Value::Reference(creator) =
            fields[&("CREATOR".into(), "Landroid/os/Parcelable$Creator;".into())]
        else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&creator].class,
            "android/content/IntentFilter$1"
        );
        assert_eq!(
            fields[&("NO_MATCH_ACTION".into(), "I".into())],
            Value::Int(-3)
        );
    }
}
