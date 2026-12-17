//! Android 16 JSONArray.java:71–78,584–591,612–618.
//! JSONStringer.java:236–262,312–360 (SHA-256
//! 8772ac80610cd62e906330152b09864c471a0921f199f4b9d670d98050e3d86c).
use super::{array_list, arrays, object, Construction, Engine, Error};
const NULL_TEXT: &[u16] = &[110, 117, 108, 108];

fn is_object(e: &Engine, id: u64) -> bool {
    e.java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == object::OWNER && v.construction == Construction::Complete)
}

pub(super) fn validate(e: &Engine, value: u64) -> Result<(), Error> {
    if value == 0
        || crate::strings::is_string(e, value)
        || is_object(e, value)
        || (e
            .java_instances
            .values
            .get(&value)
            .is_some_and(|v| v.class == "org/json/JSONObject$1")
            && value == object::sentinel(e)?)
    {
        Ok(())
    } else {
        Err(Error::JavaLinkingUnavailable(
            "unsupported JSONArray element".into(),
        ))
    }
}

pub(super) fn as_string(e: &mut Engine, value: u64) -> Result<u64, Error> {
    if crate::strings::is_string(e, value) {
        return Ok(value);
    }
    if is_object(e, value) {
        let mut text = Vec::new();
        object::write(e, value, &mut text)?;
        return e.new_utf16_string(&text);
    }
    if value == object::sentinel(e)? {
        return crate::strings::intern_units(e, NULL_TEXT);
    }
    Err(Error::JavaLinkingUnavailable(
        "JSONArray non-string conversion".into(),
    ))
}

// JSONObject.java:800–828. wrap preserves Strings and objects, but maps
// Java null to the unique JSONObject.NULL reference.
pub(super) fn copy(e: &mut Engine, collection: u64) -> Result<u64, Error> {
    let list = array_list::new(e)?;
    if collection != 0 {
        for value in array_list::contents(e, collection)? {
            crate::java::classes::initialize_engine(e, object::OWNER, e.current_tid)?;
            validate(e, value)?;
            let item = if value == 0 {
                object::sentinel(e)?
            } else {
                value
            };
            array_list::append(e, list, item)?;
        }
    }
    Ok(list)
}

pub(super) fn encode(e: &mut Engine, data: u64, size: i32) -> Result<u64, Error> {
    let mut out = vec![u16::from(b'[')];
    for i in 0..size {
        if i > 0 {
            out.push(u16::from(b','));
        }
        let value = arrays::get_reference(e, data, i)?;
        if value == 0 || (!crate::strings::is_string(e, value) && value == object::sentinel(e)?) {
            out.extend("null".encode_utf16());
        } else if crate::strings::is_string(e, value) {
            quoted(&mut out, &crate::strings::contents(e, value)?);
        } else {
            object::write(e, value, &mut out)?;
        }
    }
    out.push(u16::from(b']'));
    e.new_utf16_string(&out)
}

pub(super) fn quoted(out: &mut Vec<u16>, text: &[u16]) {
    out.push(u16::from(b'"'));
    for &unit in text {
        let escape = match u8::try_from(unit).ok() {
            Some(c @ (b'/' | b'"' | b'\\')) => c,
            Some(b'\t') => b't',
            Some(8) => b'b',
            Some(b'\n') => b'n',
            Some(b'\r') => b'r',
            Some(12) => b'f',
            Some(0..=31) => {
                out.extend(format!("\\u{unit:04x}").encode_utf16());
                continue;
            }
            _ => {
                // Java iterates char units, including unmatched surrogates.
                out.push(unit);
                continue;
            }
        };
        out.extend([u16::from(b'\\'), u16::from(escape)]);
    }
    out.push(u16::from(b'"'));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        bytecode::{Register, Returned},
        constructors, instances,
        values::Value,
    };
    use droidvm_apk::dex::MemberReference;

    fn collection(e: &mut Engine, input: u64) -> Result<u64, Error> {
        let id = instances::allocate(e, super::super::OWNER, "Lorg/json/JSONArray;")?;
        let target = MemberReference {
            owner: "Lorg/json/JSONArray;".into(),
            name: "<init>".into(),
            descriptor: "(Ljava/util/Collection;)V".into(),
        };
        assert!(constructors::invoke_argument(
            e,
            &target,
            id,
            Some(Value::Reference(input))
        )?);
        Ok(id)
    }
    fn call(e: &mut Engine, id: u64, method: usize, args: &[Register]) -> u64 {
        let (name, descriptor) = super::super::METHODS[method];
        let target = MemberReference {
            owner: "Lorg/json/JSONArray;".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        let Some(Returned::Reference(value)) =
            super::super::invoke(e, super::super::OWNER, &target, id, args).unwrap()
        else {
            panic!()
        };
        value
    }
    fn encoded(e: &mut Engine, id: u64) -> Vec<u16> {
        let value = call(e, id, 2, &[]);
        crate::strings::contents(e, value).unwrap().to_vec()
    }
    #[test]
    fn copies_string_references_and_escapes_android_utf16() {
        let mut e = Engine::new().unwrap();
        let list = array_list::new(&mut e).unwrap();
        let mut units: Vec<u16> = "/\"\\\t\u{8}\n\r\u{c}\0\u{1f}😀".encode_utf16().collect();
        units.push(0xd800);
        let text = e.new_utf16_string(&units).unwrap();
        let empty = e.new_string("").unwrap();
        for item in [text, empty] {
            array_list::append(&mut e, list, item).unwrap();
        }
        let a = collection(&mut e, list).unwrap();
        array_list::append(&mut e, list, text).unwrap();
        assert_eq!(call(&mut e, a, 1, &[Register::Word(0)]), text);
        let mut expected: Vec<_> = r#"["\/\"\\\t\b\n\r\f\u0000\u001f😀"#.encode_utf16().collect();
        expected.push(0xd800);
        expected.extend(r#"",""]"#.encode_utf16());
        assert_eq!(encoded(&mut e, a), expected);
    }
    #[test]
    fn put_retains_object_identity_while_null_is_not_wrapped() {
        use crate::java::bootstrap::new_default;
        let mut e = Engine::new().unwrap();
        let id = new_default(&mut e, super::super::OWNER, "Lorg/json/JSONArray;").unwrap();
        let item = new_default(&mut e, super::object::OWNER, "Lorg/json/JSONObject;").unwrap();
        assert_eq!(call(&mut e, id, 3, &[Register::Reference(item)]), id);
        assert_eq!(
            encoded(&mut e, id),
            "[{}]".encode_utf16().collect::<Vec<_>>()
        );
        let key = e.new_string("a").unwrap();
        let value = e.new_string("/").unwrap();
        super::object::invoke(
            &mut e,
            item,
            "put",
            &[Register::Reference(key), Register::Reference(value)],
        )
        .unwrap();
        assert_eq!(call(&mut e, id, 3, &[Register::Word(0)]), id);
        let sentinel = super::object::sentinel(&e).unwrap();
        call(&mut e, id, 3, &[Register::Reference(sentinel)]);
        assert_eq!(
            encoded(&mut e, id),
            r#"[{"a":"\/"},null,null]"#.encode_utf16().collect::<Vec<_>>()
        );
        let repr = call(&mut e, id, 1, &[Register::Word(0)]);
        assert_eq!(
            crate::strings::contents(&e, repr).unwrap().as_ref(),
            r#"{"a":"\/"}"#.encode_utf16().collect::<Vec<_>>()
        );
        let Err(Error::UncaughtJavaException { object }) = super::super::invoke(
            &mut e,
            "test/Caller",
            &MemberReference {
                owner: "Lorg/json/JSONArray;".into(),
                name: "getString".into(),
                descriptor: "(I)Ljava/lang/String;".into(),
            },
            id,
            &[Register::Word(1)],
        ) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            super::super::EXCEPTION
        );
        let repr = call(&mut e, id, 1, &[Register::Word(2)]);
        assert_eq!(
            crate::strings::contents(&e, repr).unwrap().as_ref(),
            super::NULL_TEXT
        );
    }

    #[test]
    fn null_collection_omissions_and_wrapped_null_are_different() {
        let mut e = Engine::new().unwrap();
        let empty = collection(&mut e, 0).unwrap();
        assert_eq!(
            encoded(&mut e, empty),
            "[]".encode_utf16().collect::<Vec<_>>()
        );
        let id = instances::allocate(&mut e, super::super::OWNER, "Lorg/json/JSONArray;").unwrap();
        let text = e.new_string("[,]").unwrap();
        constructors::string_argument(&mut e, super::super::OWNER, id, text).unwrap();
        assert_eq!(
            encoded(&mut e, id),
            "[null,null]".encode_utf16().collect::<Vec<_>>()
        );
        let list = array_list::new(&mut e).unwrap();
        array_list::append(&mut e, list, 0).unwrap();
        let wrapped = collection(&mut e, list).unwrap();
        assert_eq!(
            encoded(&mut e, wrapped),
            "[null]".encode_utf16().collect::<Vec<_>>()
        );
        let null = call(&mut e, wrapped, 1, &[Register::Word(0)]);
        assert_eq!(
            crate::strings::contents(&e, null).unwrap().as_ref(),
            &[110, 117, 108, 108]
        );
        array_list::append(&mut e, list, id).unwrap();
        assert!(matches!(
            collection(&mut e, list),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert!(collection(&mut e, text).is_err());
    }
}
