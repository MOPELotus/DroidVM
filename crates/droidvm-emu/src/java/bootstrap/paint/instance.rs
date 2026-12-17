//! Android 16 Paint.java:683–710,1840–1863,1944–1968 and TextPaint.java:29–53.
//! Only constructor and text-size state. No font measurement or drawing.
use super::{MAP, OBJECT, PAINT};
use crate::java::{
    bootstrap::{color, hash_map, locale_list, native_paint, value_of},
    boxed,
    bytecode::{Register, Returned},
    classes,
    constructors::assign,
    instances::Construction,
    linking::{virtual_method, Dispatch},
    monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(in crate::java) const OWNER: &str = PAINT;
const TEXT: &str = "android/text/TextPaint";
const METHODS: [(&str, &str); 2] = [("getTextSize", "()F"), ("setTextSize", "(F)V")];

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid Paint instance or state".into())
}

fn cache(e: &Engine, name: &str, ty: &str) -> Result<u64, Error> {
    match e.java_methods.classes[PAINT]
        .fields
        .get(&(name.into(), ty.into()))
    {
        Some(&Value::Reference(id)) if id != 0 => Ok(id),
        _ => Err(invalid()),
    }
}

fn sync_locales(e: &mut Engine, id: u64, handle: u64) -> Result<(), Error> {
    let list = locale_list::adjusted_default(e)?;
    assign(
        e,
        id,
        PAINT,
        "mLocales",
        "Landroid/os/LocaleList;",
        Value::Reference(list),
    )?;
    let tags = locale_list::language_tags(e, list)?;
    let lock = cache(e, "sCacheLock", OBJECT)?;
    let cached = monitor::synchronized(e, lock, |e| {
        let map = cache(e, "sMinikinLocaleListIdCache", MAP)?;
        let hit = hash_map::access(e, map, tags, None)?;
        if hit != 0 {
            return Ok(Some(hit));
        }
        let locale = locale_list::paint_locale_id(e, list)? as i32;
        native_paint::set_locale(e, handle, locale)?;
        classes::initialize_engine(e, "java/lang/Integer", e.current_tid)?;
        let boxed = value_of(e, locale)?;
        hash_map::access(e, map, tags, Some(boxed))?;
        Ok(None)
    })?;
    if let Some(hit) = cached {
        let locale = boxed::int_value(e, hit)?;
        native_paint::set_locale(e, handle, locale)?;
    }
    Ok(())
}

pub(in crate::java) fn initialize(
    e: &mut Engine,
    id: u64,
    owner: &str,
    arg: Option<&Value>,
) -> Result<(), Error> {
    let one = Value::FloatBits(1.0f32.to_bits());
    if owner == TEXT {
        assign(e, id, TEXT, "density", "F", one)?;
        return assign(e, id, TEXT, "underlineColor", "I", Value::Int(0));
    }
    // A subclass can override setFlags or setTextLocales during construction.
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|obj| matches!(obj.class.as_str(), PAINT | TEXT))
    {
        return Err(Error::JavaLinkingUnavailable(
            "Paint subclass constructor callbacks".into(),
        ));
    }
    let flags = match arg {
        None => 1,
        Some(&Value::Int(v)) => v as u32,
        _ => return Err(invalid()),
    };
    assign(e, id, PAINT, "mBidiFlags", "I", Value::Int(2))?;
    let handle = native_paint::allocate(e, id)?;
    let result = (|| {
        native_paint::set_flags(e, handle, flags | 0x502)?;
        for k in ["mInvCompatScaling", "mCompatScaling"] {
            assign(e, id, PAINT, k, "F", one.clone())?;
        }
        sync_locales(e, id, handle)?;
        let black = color::pack(e, 0xff00_0000)?;
        assign(e, id, PAINT, "mColor", "J", Value::Long(black as i64))?;
        native_paint::reset_elegant_text_height(e, handle)
    })();
    if let Err(error) = &result {
        native_paint::release(e, id, handle).map_err(|cleanup| {
            Error::InvalidJavaObject(format!("{error}; Paint release failed: {cleanup}"))
        })?;
    }
    result
}

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| class == PAINT)
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 1,
            code: None,
        })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if !matches!(owner, PAINT | TEXT) || !METHODS.contains(&(name, desc)) {
        return Ok(false);
    }
    for class in std::iter::once(PAINT).chain((owner == TEXT).then_some(TEXT)) {
        let runtime = e.java_methods.classes.get(class).ok_or_else(invalid)?;
        if runtime.source.is_some() || runtime.bootstrap_shape.is_none() {
            return Err(invalid());
        }
        let mut methods = runtime
            .definition
            .methods
            .iter()
            .filter(|m| m.name == name && m.descriptor == desc);
        if class == PAINT
            && !methods
                .next()
                .is_some_and(|m| m.access_flags == 1 && m.code.is_none())
        {
            return Err(invalid());
        }
        if methods.next().is_some() {
            return Err(invalid());
        }
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    target: &MemberReference,
    id: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if !matches!(
        target.owner.as_str(),
        "Landroid/graphics/Paint;" | "Landroid/text/TextPaint;"
    ) || !METHODS.contains(&(target.name.as_str(), target.descriptor.as_str()))
    {
        return Ok(None);
    }
    let (owner, _) = virtual_method(e, PAINT, target, id, Dispatch::Virtual)?;
    let obj = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| {
            v.construction == Construction::Complete && matches!(v.class.as_str(), PAINT | TEXT)
        })
        .ok_or_else(invalid)?;
    if owner != PAINT || !declared(e, &obj.class, &target.name, &target.descriptor)? {
        return Err(invalid());
    }
    let Some(&Value::Long(handle)) =
        obj.fields
            .get(&(PAINT.into(), "mNativePaint".into(), "J".into()))
    else {
        return Err(invalid());
    };
    Ok(Some(match (target.name.as_str(), args) {
        ("getTextSize", []) => Returned::Word(native_paint::text_size(e, handle as u64)?.to_bits()),
        ("setTextSize", [Register::Word(bits)]) => {
            native_paint::set_text_size(e, handle as u64, f32::from_bits(*bits))?;
            Returned::Void
        }
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid Paint size arguments".into(),
            ))
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_target_sdk_releases_registered_paint() {
        let mut e = crate::java::bootstrap::concurrent_map::tests::fixture();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_java_properties(crate::java_properties::fixture_plan(&[
            "user.language=en".into()
        ]))
        .unwrap();
        let target = MemberReference {
            owner: format!("L{TEXT};"),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        for _ in 0..2 {
            let id = crate::java::instances::allocate(&mut e, TEXT, &target.owner).unwrap();
            let error = crate::java::constructors::invoke(&mut e, &target, id).unwrap_err();
            assert!(
                matches!(&error,Error::DeviceProfile(msg) if msg=="missing Paint target SDK"),
                "{error:?}"
            );
            let fields = &e.java_instances.values[&id].fields;
            assert_eq!(
                fields[&(PAINT.into(), "mNativePaint".into(), "J".into())],
                Value::Long(0)
            );
            assert_eq!(
                fields[&(PAINT.into(), "mColor".into(), "J".into())],
                Value::Long(0xff00_0000_0000_0000u64 as i64)
            );
        }
    }
}
