//! Configuration.java:96,418,1059–1061,1572–1606 in Android 16.
mod resource_key;
use super::{
    class_value::{new_default, store},
    parcelling,
};
use crate::java::{classes, constructors::assign, fields::Operand, values::Value};
use crate::{Engine, Error};
pub(in crate::java) use resource_key::locale_tag;
pub(in crate::java) const OWNER: &str = "android/content/res/Configuration";
const TYPE: &str = "Landroid/content/res/Configuration;";
const WINDOW: &str = "Landroid/app/WindowConfiguration;";
const LIST: &str = "Landroid/os/LocaleList;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let empty = new_default(e, OWNER, TYPE)?;
    store(e, OWNER, "EMPTY", TYPE, Operand::Reference(empty))?;
    parcelling::creator(e, OWNER)
}

// Only for the fresh constructor. unset() on an existing configuration
// would also have to clear previously assigned values and reset its bounds.
pub(in crate::java) fn unset(e: &mut Engine, id: u64) -> Result<(), Error> {
    let window = new_default(e, OWNER, WINDOW)?;
    assign(
        e,
        id,
        OWNER,
        "windowConfiguration",
        WINDOW,
        Value::Reference(window),
    )?;
    assign(
        e,
        id,
        OWNER,
        "fontScale",
        "F",
        Value::FloatBits(1_f32.to_bits()),
    )?;
    let owner = "android/os/LocaleList";
    classes::initialize_engine(e, owner, e.current_tid)?;
    let Value::Reference(list) =
        e.java_methods.classes[owner].fields[&("sEmptyLocaleList".into(), LIST.into())]
    else {
        return Err(Error::InvalidJavaField("sEmptyLocaleList".into()));
    };
    if list == 0 {
        return Err(Error::InvalidJavaObject("missing empty locale list".into()));
    }
    assign(e, id, OWNER, "mLocaleList", LIST, Value::Reference(list))?;
    assign(
        e,
        id,
        OWNER,
        "fontWeightAdjustment",
        "I",
        Value::Int(i32::MAX),
    )?;
    assign(e, id, OWNER, "mGrammaticalGender", "I", Value::Int(-1))?;
    assign(e, id, OWNER, "fontScale", "F", Value::FloatBits(0))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fresh_configuration_and_empty_have_separate_windows_and_one_immutable_list() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let fresh = new_default(&mut e, OWNER, TYPE).unwrap();
        let Value::Reference(empty) =
            e.java_methods.classes[OWNER].fields[&("EMPTY".into(), TYPE.into())]
        else {
            panic!()
        };
        assert_ne!(empty, fresh);
        let get = |id, key: &str, ty: &str| {
            e.java_instances.values[&id].fields[&(OWNER.into(), key.into(), ty.into())].clone()
        };
        assert_ne!(
            get(fresh, "windowConfiguration", WINDOW),
            get(empty, "windowConfiguration", WINDOW)
        );
        for id in [fresh, empty] {
            assert_eq!(
                get(id, "mLocaleList", LIST),
                e.java_methods.classes["android/os/LocaleList"].fields
                    [&("sEmptyLocaleList".into(), LIST.into())]
            );
            assert_eq!(get(id, "locale", "Ljava/util/Locale;"), Value::Reference(0));
            assert_eq!(get(id, "fontScale", "F"), Value::FloatBits(0));
            assert_eq!(get(id, "mGrammaticalGender", "I"), Value::Int(-1));
            assert_eq!(get(id, "fontWeightAdjustment", "I"), Value::Int(i32::MAX));
            assert_eq!(get(id, "densityDpi", "I"), Value::Int(0));
        }
    }
}
