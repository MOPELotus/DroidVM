//! Android 16 libcore Character.java. Whitespace tests use Android's
//! explicit BMP fast paths, independent of the host's Unicode tables.
use super::class_value::store;
use crate::java::{
    arrays,
    bytecode::{Register, Returned},
    fields::Operand,
    types,
};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const OWNER: &str = "java/lang/Character";
const METHODS: [&str; 2] = ["isWhitespace", "isSpaceChar"];
const SIGNATURE: &str = "(C)Z";

pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    if owner != OWNER {
        return Err(Error::JavaClassInitializationUnavailable(owner.into()));
    }
    // Character.java:256,687–703. TYPE precedes the ICU direction lookup.
    let primitive = types::resolve(e, OWNER, "C")?;
    store(
        e,
        OWNER,
        "TYPE",
        "Ljava/lang/Class;",
        Operand::Reference(primitive),
    )?;
    let directions = [
        0, 1, 3, 4, 5, 6, 7, 10, 11, 12, 13, 14, 15, 2, 16, 17, 18, 8, 9,
    ];
    let array = arrays::allocate(e, OWNER, "[B", directions.len() as i32)?;
    for (index, byte) in directions.into_iter().enumerate() {
        arrays::put_element(e, array, index as i32, "[B", &[byte])?;
    }
    store(e, OWNER, "DIRECTIONALITY", "[B", Operand::Reference(array))
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|name| Method {
            name: name.into(),
            descriptor: SIGNATURE.into(),
            access_flags: 9,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid Character method declaration or arguments".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    if owner != OWNER || descriptor != SIGNATURE || !METHODS.contains(&name) {
        return Ok(false);
    }
    let c = e.java_methods.classes.get(OWNER).ok_or_else(invalid)?;
    let mut methods = c
        .definition
        .methods
        .iter()
        .filter(|m| m.name == name && m.descriptor == descriptor);
    if c.source.is_some()
        || c.bootstrap_shape.is_none()
        || !methods
            .next()
            .is_some_and(|m| m.access_flags == 9 && m.code.is_none())
        || methods.next().is_some()
    {
        return Err(invalid());
    }
    Ok(true)
}

// Character.java:11674–11675,11706–11729,11766–11767,11803–11830.
// Neither char overload can reach the supplementary-plane ICU call.
pub(in crate::java) fn invoke(name: &str, args: &[Register]) -> Result<Returned, Error> {
    let [Register::Word(raw)] = *args else {
        return Err(invalid());
    };
    let unit = raw as u16;
    let shared = matches!(unit,0x20|0x1680|0x180e|0x2000..=0x2006|0x2008..=0x200a|0x2028|0x2029|0x205f|0x3000);
    let result = match name {
        "isSpaceChar" => shared || matches!(unit, 0xa0 | 0x2007 | 0x202f),
        "isWhitespace" => shared || matches!(unit,9..=13|0x1c..=0x1f),
        _ => return Err(invalid()),
    };
    Ok(Returned::Word(u32::from(result)))
}
