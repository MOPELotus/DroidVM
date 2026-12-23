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
const COMPARABLE: &str = "java/lang/Comparable";
const COMPARABLE_METHODS: [(&str, &str); 1] = [("compareTo", "(Ljava/lang/Object;)I")];

const NUMBER_METHODS: [(&str, &str); 6] = [
    ("byteValue", "()B"),
    ("shortValue", "()S"),
    ("intValue", "()I"),
    ("longValue", "()J"),
    ("floatValue", "()F"),
    ("doubleValue", "()D"),
];

// Android 16 Integer.java, lines 732–794, 896–898, 1221, 1253–1301, 1322–1340.
const METHODS: [(&str, &str); 12] = [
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
    ("compareTo", "(Ljava/lang/Object;)I"),
];

fn methods(owner: &str) -> &'static [(&'static str, &'static str)] {
    match owner {
        INTEGER => &METHODS,
        "java/lang/Number" => &NUMBER_METHODS,
        COMPARABLE => &COMPARABLE_METHODS,
        DOUBLE => &[
            ("valueOf", "(D)Ljava/lang/Double;"),
            ("byteValue", "()B"),
            ("shortValue", "()S"),
            ("intValue", "()I"),
            ("longValue", "()J"),
            ("floatValue", "()F"),
            ("doubleValue", "()D"),
        ],
        LONG => &[
            ("valueOf", "(J)Ljava/lang/Long;"),
            ("byteValue", "()B"),
            ("shortValue", "()S"),
            ("intValue", "()I"),
            ("longValue", "()J"),
            ("floatValue", "()F"),
            ("doubleValue", "()D"),
        ],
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
        "compareTo" => 0x1041,
        _ => 1,
    }
}

pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    let abstract_owner = matches!(owner, "java/lang/Number" | COMPARABLE);
    methods(owner)
        .iter()
        .copied()
        .map(move |(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: if abstract_owner { 0x401 } else { flags(name) },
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
    let expected_flags = if matches!(owner, "java/lang/Number" | COMPARABLE) {
        0x401
    } else {
        flags(name)
    };
    if (expected_flags & 8 != 0) != is_static || !methods(owner).contains(&(name, desc)) {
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
        || if matches!(owner, "java/lang/Number" | COMPARABLE) {
            class.definition.access_flags
                != if owner == COMPARABLE { 0x601 } else { 0x401 }
                || !matches!(
                    class.bootstrap_shape.as_ref().map(|s| s.initializer),
                    Some(Initializer::Empty | Initializer::Unavailable)
                )
        } else {
            class.definition.access_flags != 0x11
                || !matches!(
                    (owner, class.bootstrap_shape.as_ref().map(|s| s.initializer)),
                    (LONG | DOUBLE, Some(Initializer::PrimitiveMirror))
                        | (INTEGER, Some(Initializer::Integer))
                        | (BOOLEAN, Some(Initializer::Boolean))
                )
        }
        || !class.definition.methods.iter().any(|m| {
            m.name == name
                && m.descriptor == desc
                && m.access_flags == expected_flags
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

// Android 16 ART runtime/reflection.cc:291–326. Only the wrappers modeled
// here are accepted. Use their typed field readers, including iget-boolean.
pub(in crate::java) fn unbox_primitive(e: &mut Engine, item: u64, kind: u8) -> Result<u32, Error> {
    if item == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "reflective primitive argument is null".into(),
        ));
    }
    let class = e.java_instances.values.get(&item).map(|o| o.class.as_str());
    match (kind, class) {
        (b'Z', Some(BOOLEAN)) => super::bootstrap::boolean::unbox(e, item),
        (b'I', Some(INTEGER)) => Ok(int_value(e, item)? as u32),
        _ => Err(Error::JavaLinkingUnavailable(
            "reflective primitive wrapper".into(),
        )),
    }
}

pub(in crate::java) fn unbox_long(e: &mut Engine, item: u64) -> Result<u64, Error> {
    if e.java_instances
        .values
        .get(&item)
        .is_some_and(|o| o.class == INTEGER)
    {
        return Ok(i64::from(int_value(e, item)?) as u64);
    }
    long_value(e, item)
}

// Android 16 ART runtime/reflection.cc:867–874 boxes via valueOf.
pub(in crate::java) fn box_word(e: &mut Engine, value: u32) -> Result<u64, Error> {
    super::classes::initialize_engine(e, INTEGER, e.current_tid)?;
    super::bootstrap::value_of(e, value as i32)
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

pub(super) fn double_value(e: &mut Engine, receiver: u64) -> Result<u64, Error> {
    if !e
        .java_instances
        .values
        .get(&receiver)
        .is_some_and(|o| o.class == DOUBLE && o.construction == Construction::Complete)
    {
        return Err(Error::InvalidJavaObject(
            "expected constructed Double".into(),
        ));
    }
    let field = MemberReference {
        owner: "Ljava/lang/Double;".into(),
        name: "value".into(),
        descriptor: "D".into(),
    };
    let fields::Operand::Wide(bits) = fields::read_instance(e, DOUBLE, &field, 1, receiver)? else {
        return Err(Error::InvalidJavaObject("invalid Double.value".into()));
    };
    Ok(bits)
}

/// Android 16 Number.java:73-112 defines these six abstract conversions.
/// The concrete wrapper implementations retain Java's narrowing/saturation rules.
#[allow(clippy::cast_possible_truncation, clippy::cast_precision_loss)]
pub(super) fn number_method(
    e: &mut Engine,
    receiver: u64,
    name: &str,
    descriptor: &str,
) -> Result<Option<crate::java::bytecode::Returned>, Error> {
    use crate::java::bytecode::Returned;
    let class = e
        .java_instances
        .values
        .get(&receiver)
        .filter(|o| o.construction == Construction::Complete)
        .map(|o| o.class.as_str());
    let Some(class @ (INTEGER | LONG | DOUBLE)) = class else {
        return Ok(None);
    };
    let result = match (name, descriptor, class) {
        ("intValue", "()I", INTEGER) => Returned::Word(int_value(e, receiver)? as u32),
        ("intValue", "()I", LONG) => Returned::Word(long_value(e, receiver)? as i64 as i32 as u32),
        ("intValue", "()I", DOUBLE) => {
            Returned::Word(f64::from_bits(double_value(e, receiver)?) as i32 as u32)
        }
        ("longValue", "()J", INTEGER) => Returned::Wide(i64::from(int_value(e, receiver)?) as u64),
        ("longValue", "()J", LONG) => Returned::Wide(long_value(e, receiver)?),
        ("longValue", "()J", DOUBLE) => {
            Returned::Wide(f64::from_bits(double_value(e, receiver)?) as i64 as u64)
        }
        ("floatValue", "()F", INTEGER) => {
            Returned::Word((int_value(e, receiver)? as f32).to_bits())
        }
        ("floatValue", "()F", LONG) => {
            Returned::Word((long_value(e, receiver)? as i64 as f32).to_bits())
        }
        ("floatValue", "()F", DOUBLE) => {
            Returned::Word((f64::from_bits(double_value(e, receiver)?) as f32).to_bits())
        }
        ("doubleValue", "()D", INTEGER) => {
            Returned::Wide(f64::from(int_value(e, receiver)?).to_bits())
        }
        ("doubleValue", "()D", LONG) => {
            Returned::Wide((long_value(e, receiver)? as i64 as f64).to_bits())
        }
        ("doubleValue", "()D", DOUBLE) => Returned::Wide(double_value(e, receiver)?),
        ("byteValue", "()B", _) => {
            let Some(Returned::Word(value)) = number_method(e, receiver, "intValue", "()I")? else {
                return Err(Error::InvalidJavaMethod(
                    "invalid Number.intValue result".into(),
                ));
            };
            Returned::Word(i32::from(value as i32 as i8) as u32)
        }
        ("shortValue", "()S", _) => {
            let Some(Returned::Word(value)) = number_method(e, receiver, "intValue", "()I")? else {
                return Err(Error::InvalidJavaMethod(
                    "invalid Number.intValue result".into(),
                ));
            };
            Returned::Word(i32::from(value as i32 as i16) as u32)
        }
        _ => return Ok(None),
    };
    Ok(Some(result))
}

pub(super) fn invoke_virtual(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[crate::java::bytecode::Register],
) -> Result<Option<crate::java::bytecode::Returned>, Error> {
    use crate::java::bytecode::{Register, Returned};
    let receiver_class = e
        .java_instances
        .values
        .get(&receiver)
        .map(|instance| instance.class.as_str());
    if target.owner == "Ljava/lang/Comparable;"
        && receiver_class == Some(INTEGER)
        && target.name == "compareTo"
        && target.descriptor == "(Ljava/lang/Object;)I"
    {
        let [Register::Reference(other)] = args else {
            return Err(Error::InvalidJavaMethod(
                "Integer.compareTo(Object) expects an object".into(),
            ));
        };
        let left = int_value(e, receiver)?;
        let right = int_value(e, *other)?;
        return Ok(Some(Returned::Word(
            (i32::from(left > right) - i32::from(left < right)) as u32,
        )));
    }
    if matches!(receiver_class, Some(INTEGER | LONG | DOUBLE))
        && (target.owner == "Ljava/lang/Number;"
            || matches!(
                (target.owner.as_str(), receiver_class),
                ("Ljava/lang/Integer;", Some(INTEGER))
                    | ("Ljava/lang/Long;", Some(LONG))
                    | ("Ljava/lang/Double;", Some(DOUBLE))
            ))
    {
        if !args.is_empty() {
            return Err(Error::InvalidJavaMethod(
                "unexpected Number method arguments".into(),
            ));
        }
        return number_method(e, receiver, &target.name, &target.descriptor);
    }
    Ok(None)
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
