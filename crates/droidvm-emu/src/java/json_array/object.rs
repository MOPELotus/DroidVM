//! Android 16 JSONObject.java:267–278,356–361,407–409,571–583,699–706,731–737.
//! Keys retain their insertion positions on replacement. Java null removes
//! a mapping, whereas the NULL singleton is stored as an explicit JSON null.
use super::{
    compact::quoted, throwable, Construction, Engine, Error, Register, Returned, Value, EXCEPTION,
};
use crate::java::bootstrap::hash_map;
pub(super) use crate::java::bootstrap::json_object::OWNER;

pub(super) const METHODS: [(&str, &str); 4] = [
    (
        "put",
        "(Ljava/lang/String;Ljava/lang/Object;)Lorg/json/JSONObject;",
    ),
    ("toString", "()Ljava/lang/String;"),
    (
        "optString",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
    ),
    ("optString", "(Ljava/lang/String;)Ljava/lang/String;"),
];
const MAP: &str = "java/util/LinkedHashMap";
const ENTRY: &str = "java/util/LinkedHashMap$Entry";
const LINK: &str = "Ljava/util/LinkedHashMap$Entry;";
const NODE: &str = "java/util/HashMap$Node";
const OBJ: &str = "Ljava/lang/Object;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid JSONObject mapping".into())
}

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let object = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| {
            v.construction == Construction::Complete
                && v.class == if owner == NODE { ENTRY } else { owner }
        })
        .ok_or_else(invalid)?;
    match object.fields.get(&(owner.into(), name.into(), ty.into())) {
        Some(Value::Reference(value)) => Ok(*value),
        _ => Err(invalid()),
    }
}
fn map(e: &Engine, id: u64) -> Result<u64, Error> {
    let value = reference(e, id, OWNER, "nameValuePairs", "Ljava/util/LinkedHashMap;")?;
    if !e
        .java_instances
        .values
        .get(&value)
        .is_some_and(|v| v.class == MAP && v.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    Ok(value)
}
pub(super) fn sentinel(e: &Engine) -> Result<u64, Error> {
    let Some(Value::Reference(id)) = e.java_methods.classes[OWNER]
        .fields
        .get(&("NULL".into(), OBJ.into()))
    else {
        return Err(invalid());
    };
    if !e.java_instances.values.get(id).is_some_and(|v| {
        v.class == "org/json/JSONObject$1" && v.construction == Construction::Complete
    }) {
        return Err(invalid());
    }
    Ok(*id)
}

fn argument(value: &Register) -> Result<u64, Error> {
    match value {
        Register::Word(0) => Ok(0),
        Register::Reference(id) => Ok(*id),
        _ => Err(invalid()),
    }
}
pub(super) fn invoke(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    match (name, args) {
        ("put", [key, value]) => {
            let (key, value) = (argument(key)?, argument(value)?);
            let pairs = map(e, id)?;
            if key != 0 && !crate::strings::is_string(e, key) {
                return Err(invalid());
            }
            if value == 0 {
                hash_map::remove(e, pairs, key)?;
            } else {
                if !crate::strings::is_string(e, value) && value != sentinel(e)? {
                    return Err(Error::JavaLinkingUnavailable(
                        "unsupported JSONObject value".into(),
                    ));
                }
                if key == 0 {
                    return Err(Error::UncaughtJavaException {
                        object: throwable::construct(
                            e,
                            EXCEPTION,
                            throwable::Message::Text("Names must be non-null"),
                        )?,
                    });
                }
                hash_map::access(e, pairs, key, Some(value))?;
            }
            Ok(Returned::Reference(id))
        }
        ("optString", [key] | [key, _]) => {
            let key = argument(key)?;
            let fallback = args.get(1).map(argument).transpose()?;
            if key != 0 && !crate::strings::is_string(e, key)
                || fallback.is_some_and(|v| v != 0 && !crate::strings::is_string(e, v))
            {
                return Err(invalid());
            }
            let value = hash_map::access(e, map(e, id)?, key, None)?;
            // JSON.java:86–93 returns the original String, and coerces
            // JSONObject.NULL with String.valueOf instead of the fallback.
            Ok(Returned::Reference(match (value, fallback) {
                (0, Some(v)) => v,
                (0, None) => crate::strings::intern_units(e, &[])?,
                _ => super::compact::as_string(e, value)?,
            }))
        }
        ("toString", []) => {
            let mut text = Vec::new();
            write(e, id, &mut text)?;
            Ok(Returned::Reference(e.new_utf16_string(&text)?))
        }
        _ => Err(invalid()),
    }
}

pub(super) fn write(e: &Engine, id: u64, out: &mut Vec<u16>) -> Result<(), Error> {
    let pairs = map(e, id)?;
    let count = hash_map::integer(e, pairs, "java/util/HashMap", "size")?;
    let mut node = reference(e, pairs, MAP, "head", LINK)?;
    let mut previous = 0;
    if count < 0 || count as usize > e.java_instances.values.len() {
        return Err(invalid());
    }
    out.push(u16::from(b'{'));
    for i in 0..count {
        if reference(e, node, ENTRY, "before", LINK)? != previous {
            return Err(invalid());
        }
        if i > 0 {
            out.push(u16::from(b','));
        }
        let key = reference(e, node, NODE, "key", OBJ)?;
        let value = reference(e, node, NODE, "value", OBJ)?;
        quoted(out, &crate::strings::contents(e, key)?);
        out.push(u16::from(b':'));
        if value == sentinel(e)? {
            out.extend("null".encode_utf16());
        } else {
            quoted(out, &crate::strings::contents(e, value)?);
        }
        previous = node;
        node = reference(e, node, ENTRY, "after", LINK)?;
    }
    if node != 0 || reference(e, pairs, MAP, "tail", LINK)? != previous {
        return Err(invalid());
    }
    out.push(u16::from(b'}'));
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bootstrap::new_default;
    use droidvm_apk::dex::MemberReference;

    fn call(e: &mut Engine, id: u64, index: usize, args: &[Register]) -> Result<u64, Error> {
        let (name, descriptor) = METHODS[index];
        let target = MemberReference {
            owner: format!("L{OWNER};"),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let Some(Returned::Reference(result)) =
            super::super::invoke(e, "test/Caller", &target, id, args)?
        else {
            panic!()
        };
        Ok(result)
    }
    fn put(e: &mut Engine, id: u64, key: u64, value: u64) -> Result<u64, Error> {
        call(
            e,
            id,
            0,
            &[Register::Reference(key), Register::Reference(value)],
        )
    }
    fn text(e: &mut Engine, id: u64) -> String {
        let value = call(e, id, 1, &[]).unwrap();
        String::from_utf16(&crate::strings::contents(e, value).unwrap()).unwrap()
    }
    #[test]
    fn equal_keys_keep_order_and_java_null_removes() {
        let mut e = Engine::new().unwrap();
        let id = new_default(&mut e, OWNER, "Lorg/json/JSONObject;").unwrap();
        let a = e.new_string("a/").unwrap();
        let same = e.new_string("a/").unwrap();
        let b = e.new_string("b").unwrap();
        let value = e.new_string("x\n").unwrap();
        let null = sentinel(&e).unwrap();
        assert_eq!(text(&mut e, id), "{}");
        assert_eq!(put(&mut e, id, a, b).unwrap(), id);
        put(&mut e, id, b, null).unwrap();
        put(&mut e, id, same, value).unwrap();
        assert_eq!(text(&mut e, id), r#"{"a\/":"x\n","b":null}"#);
        put(&mut e, id, same, 0).unwrap();
        put(&mut e, id, a, b).unwrap();
        assert_eq!(text(&mut e, id), r#"{"b":null,"a\/":"b"}"#);
    }
    #[test]
    fn optional_string_distinguishes_a_missing_key_from_explicit_null() {
        let mut e = Engine::new().unwrap();
        let id = new_default(&mut e, OWNER, "Lorg/json/JSONObject;").unwrap();
        let key = e.new_string("key").unwrap();
        let equal = e.new_string("key").unwrap();
        let fallback = e.new_string("fallback").unwrap();
        let value = e.new_string("value").unwrap();
        let args = [Register::Reference(equal), Register::Reference(fallback)];
        assert_eq!(call(&mut e, id, 2, &args).unwrap(), fallback);
        assert_eq!(call(&mut e, id, 2, &[Register::Word(0); 2]).unwrap(), 0);
        let empty = crate::strings::intern_units(&mut e, &[]).unwrap();
        assert_eq!(call(&mut e, id, 3, &args[..1]).unwrap(), empty);
        put(&mut e, id, key, value).unwrap();
        assert_eq!(call(&mut e, id, 2, &args).unwrap(), value);
        assert_eq!(call(&mut e, id, 3, &args[..1]).unwrap(), value);
        let null = sentinel(&e).unwrap();
        put(&mut e, id, key, null).unwrap();
        let literal = call(&mut e, id, 2, &args).unwrap();
        assert_eq!(
            literal,
            crate::strings::intern_units(&mut e, &[110, 117, 108, 108]).unwrap()
        );
        put(&mut e, id, key, 0).unwrap();
        assert_eq!(call(&mut e, id, 2, &args).unwrap(), fallback);
    }

    #[test]
    fn null_name_is_checked_after_the_null_value_removal_path() {
        let mut e = Engine::new().unwrap();
        let id = new_default(&mut e, OWNER, "Lorg/json/JSONObject;").unwrap();
        assert_eq!(
            call(&mut e, id, 0, &[Register::Word(0), Register::Word(0)]).unwrap(),
            id
        );
        let key = e.new_string("k").unwrap();
        let Err(Error::UncaughtJavaException { object }) = put(&mut e, id, 0, key) else {
            panic!()
        };
        assert_eq!(e.java_instances.values[&object].class, EXCEPTION);
        assert!(put(&mut e, id, key, id).is_err());
        assert_eq!(text(&mut e, id), "{}");
    }
}
