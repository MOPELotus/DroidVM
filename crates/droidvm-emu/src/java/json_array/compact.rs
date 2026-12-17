//! Android 16 JSONArray.java:71–78,584–591,612–618.
//! JSONStringer.java:236–262,312–360 (SHA-256
//! 8772ac80610cd62e906330152b09864c471a0921f199f4b9d670d98050e3d86c).
use super::{array_list, arrays, Engine, Error};

// JSONObject.wrap(String) preserves identity. A null element instead needs
// JSONObject.NULL, which has its own equals, hashCode and toString methods.
pub(super) fn copy(e: &mut Engine, collection: u64) -> Result<u64, Error> {
    if collection == 0 {
        return array_list::new(e);
    }
    let values = array_list::contents(e, collection)?;
    for &value in &values {
        if value == 0 {
            return Err(Error::JavaLinkingUnavailable(
                "JSONObject.wrap(null) requires JSONObject.NULL".into(),
            ));
        }
        if !crate::strings::is_string(e, value) {
            return Err(Error::JavaLinkingUnavailable(
                "JSONObject.wrap for a non-string".into(),
            ));
        }
    }
    let list = array_list::new(e)?;
    for value in values {
        array_list::append(e, list, value)?;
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
        if value == 0 {
            // A missing member produced by JSONTokener.readArray is Java null.
            out.extend("null".encode_utf16());
        } else {
            quoted(&mut out, &crate::strings::contents(e, value)?);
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
        for item in [0, id] {
            let list = array_list::new(&mut e).unwrap();
            array_list::append(&mut e, list, item).unwrap();
            assert!(matches!(
                collection(&mut e, list),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
        assert!(collection(&mut e, text).is_err());
    }
}
