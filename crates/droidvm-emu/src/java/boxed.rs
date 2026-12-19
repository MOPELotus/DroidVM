//! Exact public methods of final primitive wrapper classes. These are Java
//! bodies from the pinned libcore sources, not ART native declarations.
use super::{bootstrap::shapes::Initializer, fields, instances::Construction};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(super) mod integer_parse;

pub(super) const BOOLEAN: &str = "java/lang/Boolean";
pub(super) const DOUBLE: &str = "java/lang/Double";
pub(super) const LONG: &str = "java/lang/Long";
pub(super) const LONG_CACHE: &str = "java/lang/Long$LongCache";
pub(super) const LONG_ARRAY: &str = "[Ljava/lang/Long;";
pub(super) const INTEGER: &str = "java/lang/Integer";

// Android 16 Integer.java, lines 732–794, 896–898, 1221, 1253–1301, 1322–1340.
const METHODS: [(&str, &str); 11] = [
    ("valueOf", "(I)Ljava/lang/Integer;"),
    ("parseInt", "(Ljava/lang/String;)I"),
    ("parseInt", "(Ljava/lang/String;I)I"),
    ("<init>", "(I)V"),
    ("byteValue", "()B"),
    ("shortValue", "()S"),
    ("intValue", "()I"),
    ("longValue", "()J"),
    ("floatValue", "()F"),
    ("doubleValue", "()D"),
    ("hashCode", "()I"),
];

fn methods(owner: &str) -> &'static [(&'static str, &'static str)] {
    match owner {
        INTEGER => &METHODS,
        DOUBLE => &[("valueOf", "(D)Ljava/lang/Double;")],
        LONG => &[("valueOf", "(J)Ljava/lang/Long;"), ("longValue", "()J")],
        BOOLEAN => &[
            ("valueOf", "(Z)Ljava/lang/Boolean;"),
            ("booleanValue", "()Z"),
        ],
        _ => &[],
    }
}
fn flags(name: &str) -> u32 {
    match name {
        "<init>" => 0x10001,
        "valueOf" | "parseInt" => 9,
        _ => 1,
    }
}

pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    methods(owner)
        .iter()
        .copied()
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: flags(name),
            code: None,
        })
}

pub(super) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    if (flags(name) & 8 != 0) != is_static || !methods(owner).contains(&(name, desc)) {
        return Ok(false);
    }
    let class = e
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(owner.into()))?;
    if class.source.is_some()
        || class.definition.name != format!("L{owner};")
        || class.definition.parent.as_deref()
            != Some(if matches!(owner, INTEGER | LONG | DOUBLE) {
                "Ljava/lang/Number;"
            } else {
                "Ljava/lang/Object;"
            })
        || class.definition.access_flags != 0x11
        || !matches!(
            (owner, class.bootstrap_shape.as_ref().map(|s| s.initializer)),
            (LONG | DOUBLE, Some(Initializer::WideNumber))
                | (INTEGER, Some(Initializer::Integer))
                | (BOOLEAN, Some(Initializer::Boolean))
        )
        || !class.definition.methods.iter().any(|m| {
            m.name == name
                && m.descriptor == desc
                && m.access_flags == flags(name)
                && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "wrapper declaration differs from pinned source".into(),
        ));
    }
    Ok(true)
}

// Android 16 Double.java:642–644,723–725. Each valueOf constructs a fresh
// wrapper and preserves the raw double bits, including signed zero and NaNs.
pub(super) fn double_value_of(e: &mut Engine, bits: u64) -> Result<u64, Error> {
    use super::constructors::{assign, class_value::construct};
    construct(e, &["java/lang/Number", DOUBLE], |e, id, owner| {
        if owner == DOUBLE {
            assign(
                e,
                id,
                DOUBLE,
                "value",
                "D",
                super::values::Value::DoubleBits(bits),
            )?;
        }
        Ok(())
    })
}

pub(super) fn new_long(e: &mut Engine, value: i64) -> Result<u64, Error> {
    use super::constructors::{assign, class_value::construct};
    construct(e, &["java/lang/Number", LONG], |e, id, owner| {
        if owner == LONG {
            assign(e, id, LONG, "value", "J", super::values::Value::Long(value))?;
        }
        Ok(())
    })
}

// Android 16 Long.java:1233–1239. Both bounds are constants, so neither
// out-of-range branch touches the nested cache class.
pub(super) fn long_value_of(e: &mut Engine, value: i64) -> Result<u64, Error> {
    if !(-128..=127).contains(&value) {
        return new_long(e, value);
    }
    super::classes::initialize_engine(e, LONG_CACHE, e.current_tid)?;
    let Some(&super::values::Value::Reference(array)) = e.java_methods.classes[LONG_CACHE]
        .fields
        .get(&("cache".into(), LONG_ARRAY.into()))
    else {
        return Err(Error::InvalidJavaField("LongCache.cache".into()));
    };
    super::arrays::get_reference(e, array, (value + 128) as i32)
}

pub(super) fn new_integer(e: &mut Engine, value: i32) -> Result<u64, Error> {
    let target = MemberReference {
        owner: "Ljava/lang/Integer;".into(),
        name: "<init>".into(),
        descriptor: "(I)V".into(),
    };
    let object = super::instances::allocate(e, INTEGER, &target.owner)?;
    if !super::constructors::invoke_with_int(e, &target, object, value)? {
        return Err(Error::InvalidJavaMethod(
            "missing Integer constructor".into(),
        ));
    }
    Ok(object)
}

// Reflection unboxes a wrapper argument into the register word a DEX frame
// expects. A null or mismatched wrapper is an explicit error.
pub(in crate::java) fn unbox_primitive(e: &mut Engine, item: u64, kind: u8) -> Result<u32, Error> {
    let expected = match kind {
        b'Z' => BOOLEAN,
        b'I' => INTEGER,
        b'J' => LONG,
        // The VM models no other wrapper, so a reflective call needing one
        // fails instead of receiving a guessed value.
        _ => {
            return Err(Error::JavaLinkingUnavailable(
                "reflective primitive wrapper".into(),
            ))
        }
    };
    if item == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "reflective primitive argument is null".into(),
        ));
    }
    let instance = e
        .java_instances
        .values
        .get(&item)
        .filter(|object| object.class == expected)
        .ok_or_else(|| Error::JavaLinkingUnavailable("reflective primitive wrapper".into()))?;
    if instance.construction != Construction::Complete {
        return Err(Error::InvalidJavaObject(
            "reflective wrapper is not constructed".into(),
        ));
    }
    let (owner, name, descriptor) = match kind {
        b'Z' => (BOOLEAN, "value", "Z"),
        b'I' => (INTEGER, "value", "I"),
        _ => (LONG, "value", "J"),
    };
    let field = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    Ok(match fields::read_instance(e, owner, &field, 0, item)? {
        fields::Operand::Word(value) => value,
        fields::Operand::Wide(value) => value as u32,
        fields::Operand::Reference(_) => {
            return Err(Error::InvalidJavaObject(
                "reflective wrapper field type".into(),
            ))
        }
    })
}

// A primitive return value is boxed for the reflective caller.
pub(in crate::java) fn box_word(e: &mut Engine, value: u32) -> Result<u64, Error> {
    new_integer(e, value as i32)
}

pub(in crate::java) fn box_wide(e: &mut Engine, value: u64) -> Result<u64, Error> {
    long_value_of(e, value as i64)
}

pub(super) fn long_value(e: &mut Engine, receiver: u64) -> Result<u64, Error> {
    if !e
        .java_instances
        .values
        .get(&receiver)
        .is_some_and(|o| o.class == LONG && o.construction == Construction::Complete)
    {
        return Err(Error::InvalidJavaObject("expected constructed Long".into()));
    }
    let field = MemberReference {
        owner: "Ljava/lang/Long;".into(),
        name: "value".into(),
        descriptor: "J".into(),
    };
    let fields::Operand::Wide(value) = fields::read_instance(e, LONG, &field, 1, receiver)? else {
        return Err(Error::InvalidJavaObject("invalid Long.value".into()));
    };
    Ok(value)
}

pub(super) fn int_value(e: &mut Engine, receiver: u64) -> Result<i32, Error> {
    if !e
        .java_instances
        .values
        .get(&receiver)
        .is_some_and(|object| {
            object.class == INTEGER && object.construction == Construction::Complete
        })
    {
        return Err(Error::InvalidJavaObject(
            "expected constructed Integer".into(),
        ));
    }
    let field = MemberReference {
        owner: "Ljava/lang/Integer;".into(),
        name: "value".into(),
        descriptor: "I".into(),
    };
    let fields::Operand::Word(value) = fields::read_instance(e, INTEGER, &field, 0, receiver)?
    else {
        return Err(Error::InvalidJavaObject("invalid Integer.value".into()));
    };
    Ok(value as i32)
}
