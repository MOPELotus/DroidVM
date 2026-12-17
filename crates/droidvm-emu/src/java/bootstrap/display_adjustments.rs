//! Android 16 DisplayAdjustments.java:30–38 and Configuration.java:1066–1119.
use super::class_value::{new_default, store};
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};
pub(in crate::java) const OWNER: &str = "android/view/DisplayAdjustments";
const TY: &str = "Landroid/view/DisplayAdjustments;";
const COMPAT: &str = "android/content/res/CompatibilityInfo";
const COMPAT_T: &str = "Landroid/content/res/CompatibilityInfo;";
const CONFIG: &str = "android/content/res/Configuration";
const CONFIG_T: &str = "Landroid/content/res/Configuration;";
const WINDOW: &str = "android/app/WindowConfiguration";
const WINDOW_T: &str = "Landroid/app/WindowConfiguration;";
const RECT: &str = "android/graphics/Rect";
const RECT_T: &str = "Landroid/graphics/Rect;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let default = new_default(e, OWNER, TY)?;
    store(
        e,
        OWNER,
        "DEFAULT_DISPLAY_ADJUSTMENTS",
        TY,
        Operand::Reference(default),
    )
}

fn static_ref(e: &mut Engine, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    classes::initialize_engine(e, owner, e.current_tid)?;
    match e.java_methods.classes[owner]
        .fields
        .get(&(name.into(), ty.into()))
    {
        Some(Value::Reference(id)) if *id != 0 => Ok(*id),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

// Only copy the three supported configuration classes. Object header fields must
// remain those of the new receiver. The empty locale list is immutable.
pub(super) fn copy_fields(e: &mut Engine, src: u64, dst: u64, owner: &str) -> Result<(), Error> {
    copy_with_locale(e, src, dst, owner, None)
}

pub(super) fn copy_with_locale(
    e: &mut Engine,
    src: u64,
    dst: u64,
    owner: &str,
    locale: Option<u64>,
) -> Result<(), Error> {
    let obj = e
        .java_instances
        .values
        .get(&src)
        .filter(|v| v.class == owner && v.construction == Construction::Complete)
        .ok_or_else(|| Error::InvalidJavaObject("invalid configuration source".into()))?;
    let fields: Vec<_> = obj
        .fields
        .iter()
        .filter(|((class, _, _), _)| class == owner)
        .map(|((_, name, ty), value)| (name.clone(), ty.clone(), value.clone()))
        .collect();
    for (name, ty, value) in fields {
        match (owner, ty.as_str(), &value) {
            (CONFIG, WINDOW_T, Value::Reference(window)) => {
                let target = new_default(e, CONFIG, WINDOW_T)?;
                copy_fields(e, *window, target, WINDOW)?;
                assign(
                    e,
                    dst,
                    CONFIG,
                    "windowConfiguration",
                    WINDOW_T,
                    Value::Reference(target),
                )?;
            }
            (WINDOW, RECT_T, Value::Reference(rect)) if *rect != 0 => {
                let target = if name == "mAppBounds" {
                    let target = new_default(e, WINDOW, RECT_T)?;
                    assign(e, dst, WINDOW, &name, RECT_T, Value::Reference(target))?;
                    target
                } else {
                    let Value::Reference(id) = e.java_instances.values[&dst].fields
                        [&(WINDOW.into(), name.clone(), RECT_T.into())]
                    else {
                        return Err(Error::InvalidJavaField(name));
                    };
                    id
                };
                copy_fields(e, *rect, target, RECT)?;
            }
            (CONFIG, "Ljava/util/Locale;", Value::Reference(id)) if *id != 0 => {
                let clone = locale.ok_or_else(|| {
                    Error::InvalidJavaObject("nonempty configuration locale requires clone".into())
                })?;
                assign(e, dst, owner, &name, &ty, Value::Reference(clone))?;
            }
            (CONFIG, "Landroid/os/LocaleList;", Value::Reference(id)) => {
                if locale.is_none()
                    && *id != static_ref(e, "android/os/LocaleList", "sEmptyLocaleList", &ty)?
                {
                    return Err(Error::InvalidJavaObject(
                        "expected empty configuration locale list".into(),
                    ));
                }
                assign(e, dst, owner, &name, &ty, value)?;
            }
            (_, _, Value::Reference(id)) if *id != 0 => return Err(Error::InvalidJavaField(name)),
            _ => assign(e, dst, owner, &name, &ty, value)?,
        }
    }
    Ok(())
}

pub(in crate::java) fn construct_default(e: &mut Engine, id: u64) -> Result<(), Error> {
    let compat = static_ref(e, COMPAT, "DEFAULT_COMPATIBILITY_INFO", COMPAT_T)?;
    assign(
        e,
        id,
        OWNER,
        "mCompatInfo",
        COMPAT_T,
        Value::Reference(compat),
    )?;
    let empty = static_ref(e, CONFIG, "EMPTY", CONFIG_T)?;
    let copy = construct(e, &[CONFIG], |e, dst, _| copy_fields(e, empty, dst, CONFIG))?;
    assign(
        e,
        id,
        OWNER,
        "mConfiguration",
        CONFIG_T,
        Value::Reference(copy),
    )
}

// DisplayAdjustments.java:52–63 for the null CompatibilityInfo argument.
pub(in crate::java) fn reset_compatibility(e: &mut Engine, id: u64) -> Result<(), Error> {
    use crate::java::fields::{self, Operand};
    if id == static_ref(e, OWNER, "DEFAULT_DISPLAY_ADJUSTMENTS", TY)? {
        return Err(Error::InvalidJavaObject(
            "cannot modify the default display adjustments".into(),
        ));
    }
    let compat = static_ref(e, COMPAT, "DEFAULT_COMPATIBILITY_INFO", COMPAT_T)?;
    let target = droidvm_apk::dex::MemberReference {
        owner: TY.into(),
        name: "mCompatInfo".into(),
        descriptor: COMPAT_T.into(),
    };
    fields::write_instance(
        e,
        OWNER,
        "setCompatibilityInfo",
        &target,
        2,
        id,
        Operand::Reference(compat),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
        let obj = &e.java_instances.values[&id];
        let Value::Reference(value) = obj.fields[&(obj.class.clone(), name.into(), ty.into())]
        else {
            panic!()
        };
        value
    }

    #[test]
    fn displays_share_compatibility_but_copy_window_coordinates() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_display_properties(Some(420), None).unwrap();
        let default = static_ref(&mut e, OWNER, "DEFAULT_DISPLAY_ADJUSTMENTS", TY).unwrap();
        let empty = static_ref(&mut e, CONFIG, "EMPTY", CONFIG_T).unwrap();
        let window = get(&e, empty, "windowConfiguration", WINDOW_T);
        let rect = get(&e, window, "mBounds", RECT_T);
        assign(&mut e, rect, RECT, "right", "I", Value::Int(456)).unwrap();
        let other = new_default(&mut e, OWNER, TY).unwrap();
        assert_ne!(default, other);
        assert!(reset_compatibility(&mut e, default).is_err());
        reset_compatibility(&mut e, other).unwrap();
        assert_eq!(
            get(&e, default, "mCompatInfo", COMPAT_T),
            get(&e, other, "mCompatInfo", COMPAT_T)
        );
        let snapshots = [default, other].map(|id| get(&e, id, "mConfiguration", CONFIG_T));
        for (cfg, expected) in snapshots.into_iter().zip([0, 456]) {
            assert_ne!(cfg, empty);
            let w = get(&e, cfg, "windowConfiguration", WINDOW_T);
            assert_ne!(w, window);
            let r = get(&e, w, "mBounds", RECT_T);
            assert_ne!(r, rect);
            assert_eq!(
                e.java_instances.values[&r].fields[&(RECT.into(), "right".into(), "I".into())],
                Value::Int(expected)
            );
            assert_ne!(
                get(&e, w, "mMaxBounds", RECT_T),
                get(&e, window, "mMaxBounds", RECT_T)
            );
            assert_eq!(get(&e, w, "mAppBounds", RECT_T), 0);
        }
        assert_ne!(snapshots[0], snapshots[1]);
    }
}
