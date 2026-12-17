//! Android 16 ART JNI field accessors, `jni_internal.cc` lines 1552–1753.
//! The ID already identifies a declaring field. We reject invalid JNI pairs
//! before dereferencing them and keep the same storage used by DEX.
use super::{invalid, Key, ID_BASE};
use crate::java::{
    assignability,
    fields::{self, Operand},
};
use crate::{Engine, Error, RegisterARM64};
use droidvm_apk::dex::MemberReference;

fn family(descriptor: &str) -> Result<(u32, u8), Error> {
    // JNI offset from GetObjectField and DEX iget/sget operand category.
    Ok(match descriptor {
        ty if ty.starts_with(['L', '[']) => (0, 2),
        "Z" => (1, 3),
        "B" => (2, 4),
        "C" => (3, 5),
        "S" => (4, 6),
        "I" => (5, 0),
        "J" => (6, 1),
        "F" => (7, 0),
        "D" => (8, 1),
        _ => return Err(invalid("invalid JNI field type")),
    })
}

fn setter_value(e: &Engine, offset: u32) -> Result<Operand, Error> {
    // These setters have fixed prototypes. Floating-point values use
    // the first FP register, never an integer vararg or double promotion.
    Ok(match offset {
        0 => Operand::Reference(e.arg(2)?),
        1 => Operand::Word(u32::from(e.arg(2)? as u8)),
        6 => Operand::Wide(e.arg(2)?),
        7 => Operand::Word(e.uc.reg_read(RegisterARM64::S0)? as u32),
        8 => Operand::Wide(e.uc.reg_read(RegisterARM64::D0)?),
        _ => Operand::Word(e.arg(2)? as u32),
    })
}

fn publish(e: &mut Engine, offset: u32, value: Operand) -> Result<(), Error> {
    match (offset, value) {
        (7, Operand::Word(bits)) => e.uc.reg_write(RegisterARM64::S0, u64::from(bits))?,
        (8, Operand::Wide(bits)) => e.uc.reg_write(RegisterARM64::D0, bits)?,
        (0, Operand::Reference(id)) | (6, Operand::Wide(id)) => e.set_ret(id)?,
        (1..=5, Operand::Word(word)) => e.set_ret(u64::from(word))?,
        _ => return Err(invalid("JNI field result type mismatch")),
    }
    Ok(())
}

fn static_field(
    e: &mut Engine,
    mirror: u64,
    key: &Key,
    value: Option<Operand>,
) -> Result<Option<Operand>, Error> {
    let receiver = e
        .classes
        .iter()
        .find_map(|(name, &id)| (id == mirror).then(|| name.clone()))
        .ok_or_else(|| invalid("invalid static JNI field class"))?;
    if !assignability::subtype(e, &receiver, &key.owner)? {
        return Err(invalid("static JNI field class does not inherit owner"));
    }
    // GetStaticFieldID initialized the queried class. Do not initialize an
    // unrelated interface or invoke bytecode again on ID-based access.
    let class = &e.java_methods.classes[&key.owner];
    let definition = class
        .definition
        .fields
        .iter()
        .find(|f| f.name == key.name && f.descriptor == key.descriptor && f.is_static)
        .ok_or_else(|| invalid("static JNI field is absent"))?;
    let flags = definition.access_flags;
    if flags & 0x50 == 0x50 {
        return Err(invalid("field cannot be both final and volatile"));
    }
    let name = (key.name.clone(), key.descriptor.clone());
    let missing = || invalid("missing static JNI field storage");
    if let Some(value) = value {
        let next = fields::encode(e, &key.descriptor, value)?;
        let class = e
            .java_methods
            .classes
            .get_mut(&key.owner)
            .ok_or_else(missing)?;
        fields::store_slot(
            class.fields.get_mut(&name).ok_or_else(missing)?,
            flags,
            next,
        );
        Ok(None)
    } else {
        let value = fields::load_slot(class.fields.get(&name).ok_or_else(missing)?, flags);
        fields::decode(&key.descriptor, &value).map(Some)
    }
}

pub(crate) fn call(e: &mut Engine, slot: u32) -> Result<(), Error> {
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext(
            "JNI field access with pending exception".into(),
        ));
    }
    let receiver = e.arg(0)?;
    let id = e.arg(1)?;
    let key = id
        .checked_sub(ID_BASE)
        .and_then(|i| usize::try_from(i).ok())
        .and_then(|i| e.java_methods.field_keys.get(i))
        .cloned()
        .ok_or_else(|| invalid("unknown JNI field ID"))?;
    let (offset, kind) = family(&key.descriptor)?;
    let getter = if key.is_static { 145 } else { 95 } + offset;
    let value = if slot == getter {
        None
    } else if slot == getter + 9 {
        Some(setter_value(e, offset)?)
    } else {
        return Err(invalid("JNI field slot differs from ID type or staticness"));
    };
    if key.is_static {
        if let Some(result) = static_field(e, receiver, &key, value)? {
            publish(e, offset, result)?;
        }
        return Ok(());
    }
    let target = MemberReference {
        owner: format!("L{};", key.owner),
        name: key.name.clone(),
        descriptor: key.descriptor.clone(),
    };
    if let Some(value) = value {
        fields::write_instance(e, &key.owner, "<jni>", &target, kind, receiver, value)
    } else {
        let result = fields::read_instance(e, &key.owner, &target, kind, receiver)?;
        publish(e, offset, result)
    }
}
