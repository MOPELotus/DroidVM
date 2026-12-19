//! Android 16 UriMatcher.java:123–145,162–213,222–285.
use crate::java::{
    array_list, arrays,
    bytecode::{string_split, Register, Returned},
    constructors::{assign, class_value, throwable},
    instances::Construction,
    values::Value,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::Method;

mod match_uri;
#[cfg(test)]
mod tests;

pub(in crate::java) const OWNER: &str = "android/content/UriMatcher";
const LIST: &str = "Ljava/util/ArrayList;";
const STRING: &str = "Ljava/lang/String;";
const ADD: &str = "(Ljava/lang/String;Ljava/lang/String;I)V";

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    [("addURI", ADD), ("match", "(Landroid/net/Uri;)I")]
        .into_iter()
        .filter(move |_| class == OWNER)
        .map(|(name, desc)| Method {
            name: name.into(),
            descriptor: desc.into(),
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
    if owner != OWNER || !definitions(owner).any(|m| m.name == name && m.descriptor == desc) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 1 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unverified UriMatcher declaration".into(),
        ));
    }
    Ok(true)
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid UriMatcher node".into())
}

fn init(e: &mut Engine, id: u64, code: i32, which: i32, text: u64) -> Result<(), Error> {
    assign(e, id, OWNER, "mCode", "I", Value::Int(code))?;
    assign(e, id, OWNER, "mWhich", "I", Value::Int(which))?;
    let children = array_list::new(e)?;
    assign(e, id, OWNER, "mChildren", LIST, Value::Reference(children))?;
    assign(e, id, OWNER, "mText", STRING, Value::Reference(text))
}

pub(in crate::java) fn construct(
    e: &mut Engine,
    id: u64,
    arg: Option<&Value>,
) -> Result<(), Error> {
    let Some(&Value::Int(code)) = arg else {
        return Err(invalid());
    };
    init(e, id, code, -1, 0)
}

fn field<'a>(e: &'a Engine, id: u64, name: &str, ty: &str) -> Result<&'a Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|v| {
            v.constructed_owners.contains(OWNER) && v.construction == Construction::Complete
        })
        .and_then(|v| v.fields.get(&(OWNER.into(), name.into(), ty.into())))
        .ok_or_else(invalid)
}

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    match field(e, id, name, ty)? {
        Value::Reference(v) => Ok(*v),
        _ => Err(invalid()),
    }
}

fn child(e: &mut Engine, parent: u64, token: u64) -> Result<u64, Error> {
    let list = reference(e, parent, "mChildren", LIST)?;
    if token == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let units = strings::contents(e, token)?;
    let (array, size) = array_list::indexed_storage(e, list)?;
    for i in 0..size {
        let id = arrays::get_reference(e, array, i)?;
        let name = reference(e, id, "mText", STRING)?;
        if name == token || (name != 0 && strings::contents(e, name)? == units) {
            return Ok(id);
        }
    }
    let (which, text) = match units.as_ref() {
        [35] => (1, e.intern_utf16_string(&units)?),
        [42] => (2, e.intern_utf16_string(&units)?),
        _ => (0, token),
    };
    let id = class_value::construct(e, &[OWNER], |e, id, _| init(e, id, -1, which, text))?;
    array_list::append(e, list, id)?;
    Ok(id)
}

fn split(e: &mut Engine, path: u64) -> Result<u64, Error> {
    if path == 0 {
        return Ok(0);
    }
    let units = strings::contents(e, path)?;
    let (path, input) = if units.len() > 1 && units[0] == u16::from(b'/') {
        (e.new_utf16_string(&units[1..])?, &units[1..])
    } else {
        (path, units.as_ref())
    };
    let slash = e.intern_utf16_string(&[u16::from(b'/')])?;
    string_split::split(e, path, input, slash, 0)
}

fn add(e: &mut Engine, id: u64, authority: u64, path: u64, code: i32) -> Result<(), Error> {
    if code < 0 {
        let msg = format!("code {code} is invalid: it must be positive");
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, &msg)?,
        });
    }
    let tokens = split(e, path)?;
    let mut node = child(e, id, authority)?;
    if tokens != 0 {
        for i in 0..arrays::length(e, tokens)? {
            let token = arrays::get_reference(e, tokens, i as i32)?;
            node = child(e, node, token)?;
        }
    }
    assign(e, node, OWNER, "mCode", "I", Value::Int(code))
}

fn argument(value: Register) -> Result<u64, Error> {
    match value {
        Register::Reference(id) => Ok(id),
        Register::Word(0) => Ok(0),
        _ => Err(Error::InvalidJavaMethod(
            "expected UriMatcher reference".into(),
        )),
    }
}
pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    match (name, args) {
        ("match", [uri]) => {
            match_uri::resolve(e, id, argument(*uri)?).map(|code| Returned::Word(code as u32))
        }
        ("addURI", [authority, path, Register::Word(code)]) => {
            add(e, id, argument(*authority)?, argument(*path)?, *code as i32)?;
            Ok(Returned::Void)
        }
        _ => Err(Error::InvalidJavaMethod(
            "invalid UriMatcher arguments".into(),
        )),
    }
}
