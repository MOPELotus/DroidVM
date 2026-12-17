//! Android 16 JSONArray.java:53–110,130–131,286–308,463–470.
//! The parser supports quoted strings, flat string-valued objects and omissions.
//! JSONObject.NULL is distinct from the Java null created by a separator.
use super::{
    array_list, arrays,
    bytecode::{Register, Returned},
    constructors::{assign, throwable},
    instances::Construction,
    linking::{virtual_method, Dispatch},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

mod compact;
mod object;

pub(super) const OWNER: &str = "org/json/JSONArray";
const EXCEPTION: &str = "org/json/JSONException";
const METHODS: [(&str, &str); 5] = [
    ("length", "()I"),
    ("getString", "(I)Ljava/lang/String;"),
    ("toString", "()Ljava/lang/String;"),
    ("put", "(Ljava/lang/Object;)Lorg/json/JSONArray;"),
    ("opt", "(I)Ljava/lang/Object;"),
];

fn methods(class: &str) -> &'static [(&'static str, &'static str)] {
    match class {
        OWNER => &METHODS,
        object::OWNER => &object::METHODS,
        _ => &[],
    }
}

pub(super) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    methods(class)
        .iter()
        .copied()
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 1,
            code: None,
        })
}

pub(super) fn initialize(
    e: &mut Engine,
    id: u64,
    descriptor: &str,
    argument: Option<&Value>,
) -> Result<(), Error> {
    let list = match (descriptor, argument) {
        ("()V", None) => array_list::new(e)?,
        ("(Ljava/lang/String;)V", Some(Value::Reference(input))) => parse(e, *input)?,
        ("(Ljava/util/Collection;)V", Some(Value::Reference(input))) => compact::copy(e, *input)?,
        _ => {
            return Err(Error::InvalidJavaObject(
                "invalid JSONArray constructor".into(),
            ))
        }
    };
    assign(
        e,
        id,
        OWNER,
        "values",
        "Ljava/util/List;",
        Value::Reference(list),
    )
}

fn parse(e: &mut Engine, input: u64) -> Result<u64, Error> {
    if input == 0 {
        let message = "Attempt to invoke virtual method 'int java.lang.String.length()' on a null object reference";
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, message)?,
        });
    }
    let units = crate::strings::contents(e, input)?;
    let mut reader = Reader {
        units: units.strip_prefix(&[0xfeff]).unwrap_or(&units),
        pos: 0,
    };
    reader.array(e)
}

pub(super) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    let expected = match target.owner.as_str() {
        "Lorg/json/JSONArray;" => OWNER,
        "Lorg/json/JSONObject;" => object::OWNER,
        _ => return Ok(None),
    };
    if !methods(expected).contains(&(target.name.as_str(), target.descriptor.as_str())) {
        return Ok(None);
    }
    let (owner, index) = virtual_method(e, caller, target, id, Dispatch::Virtual)?;
    let class = &e.java_methods.classes[&owner];
    let method = &class.definition.methods[index];
    let instance = e
        .java_instances
        .values
        .get(&id)
        .ok_or_else(|| Error::InvalidJavaObject("missing JSON receiver".into()))?;
    if owner != expected
        || class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
        || instance.construction != Construction::Complete
        || instance.class != expected
    {
        return Err(Error::InvalidJavaObject("invalid JSON dispatch".into()));
    }
    if expected == object::OWNER {
        return object::invoke(e, id, &target.name, args).map(Some);
    }
    let Some(&Value::Reference(list)) =
        instance
            .fields
            .get(&(OWNER.into(), "values".into(), "Ljava/util/List;".into()))
    else {
        return Err(Error::InvalidJavaObject("missing JSONArray values".into()));
    };
    let (data, size) = array_list::indexed_storage(e, list)?;
    match (target.name.as_str(), args) {
        ("toString", []) => Ok(Some(Returned::Reference(compact::encode(e, data, size)?))),
        // JSONArray.java:186–188 appends the original reference, including
        // Java null. There is no JSONObject.wrap step on this path.
        ("put", [arg]) => {
            let value = match arg {
                Register::Reference(v) => *v,
                Register::Word(0) => 0,
                _ => {
                    return Err(Error::InvalidJavaObject(
                        "JSONArray.put requires a reference".into(),
                    ))
                }
            };
            compact::validate(e, value)?;
            array_list::append(e, list, value)?;
            Ok(Some(Returned::Reference(id)))
        }
        ("length", []) => Ok(Some(Returned::Word(size as u32))),
        ("opt", [Register::Word(word)]) => {
            let index = *word as i32;
            let value = if (0..size).contains(&index) {
                arrays::get_reference(e, data, index)?
            } else {
                0
            };
            Ok(Some(Returned::Reference(value)))
        }
        ("getString", [Register::Word(word)]) => {
            let index = *word as i32;
            if !(0..size).contains(&index) {
                return Err(Error::UncaughtJavaException {
                    object: throwable::json_bounds(e, index, size)?,
                });
            }
            let value = arrays::get_reference(e, data, index)?;
            if value == 0 {
                return Err(Error::UncaughtJavaException {
                    object: throwable::construct(
                        e,
                        EXCEPTION,
                        throwable::Message::Text(&format!("Value at {index} is null.")),
                    )?,
                });
            }
            // JSON.java:86–88 returns the original String reference.
            Ok(Some(Returned::Reference(compact::as_string(e, value)?)))
        }
        _ => Err(Error::InvalidJavaObject(
            "invalid JSONArray arguments".into(),
        )),
    }
}

// JSONTokener.java:82–173,203–284,424–481. Positions count UTF-16 units.
struct Reader<'a> {
    units: &'a [u16],
    pos: usize,
}
impl Reader<'_> {
    fn syntax<T>(&self, e: &mut Engine, message: &str) -> Result<T, Error> {
        self.syntax_units(e, message.encode_utf16().collect())
    }
    fn syntax_units<T>(&self, e: &mut Engine, mut text: Vec<u16>) -> Result<T, Error> {
        text.extend(format!(" at character {} of ", self.pos).encode_utf16());
        text.extend_from_slice(self.units);
        let message = e.new_utf16_string(&text)?;
        Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, EXCEPTION, message)?,
        })
    }
    fn read(&mut self) -> Option<u16> {
        let unit = *self.units.get(self.pos)?;
        self.pos += 1;
        Some(unit)
    }
    fn clean(&mut self, e: &mut Engine) -> Result<Option<char>, Error> {
        while let Some(code) = self.read() {
            // Only delimiters are inspected here. Quoted text stays UTF-16.
            let unit = char::from_u32(u32::from(code)).unwrap_or(char::REPLACEMENT_CHARACTER);
            match unit {
                '\t' | '\n' | '\r' | ' ' => (),
                '/' if self.units.get(self.pos) == Some(&u16::from(b'*')) => {
                    self.pos += 1;
                    let Some(n) = self.units[self.pos..]
                        .windows(2)
                        .position(|w| w == [u16::from(b'*'), u16::from(b'/')])
                    else {
                        return self.syntax(e, "Unterminated comment");
                    };
                    self.pos += n + 2;
                }
                '/' if self.units.get(self.pos) != Some(&u16::from(b'/')) => return Ok(Some(unit)),
                '#' | '/' => {
                    while let Some(c) = self.read() {
                        if c == 10 || c == 13 {
                            break;
                        }
                    }
                }
                _ => return Ok(Some(unit)),
            }
        }
        Ok(None)
    }
    fn escape(&mut self, e: &mut Engine) -> Result<u16, Error> {
        let Some(unit) = self.read() else {
            return self.syntax(e, "Unterminated escape sequence");
        };
        Ok(match u8::try_from(unit).ok() {
            Some(b't') => 9,
            Some(b'b') => 8,
            Some(b'n') => 10,
            Some(b'r') => 13,
            Some(b'f') => 12,
            Some(b'u') => {
                let Some(hex) = self.units.get(self.pos..self.pos + 4) else {
                    return self.syntax(e, "Unterminated escape sequence");
                };
                self.pos += 4;
                if hex.iter().any(|&v| v > 127) {
                    return Err(Error::JavaLinkingUnavailable(
                        "JSON Unicode escape with non-ASCII digits".into(),
                    ));
                }
                let text = String::from_utf16(hex).unwrap();
                let Ok(number) = i32::from_str_radix(&text, 16) else {
                    return self.syntax(e, &format!("Invalid escape sequence: {text}"));
                };
                number as u16
            }
            _ => unit,
        })
    }
    fn quoted(&mut self, e: &mut Engine, quote: u16) -> Result<u64, Error> {
        let mut units = Vec::new();
        while let Some(unit) = self.read() {
            if unit == quote {
                return e.new_utf16_string(&units);
            }
            units.push(if unit == u16::from(b'\\') {
                self.escape(e)?
            } else {
                unit
            });
        }
        self.syntax(e, "Unterminated string")
    }
    // JSONTokener.java:97–116,293–298,366–415. Keep unsupported
    // literals distinct from malformed input in the modeled string subset.
    fn object_string(&mut self, e: &mut Engine) -> Result<u64, Error> {
        match self.clean(e)? {
            Some(quote @ ('"' | '\'')) => self.quoted(e, quote as u16),
            None => self.syntax(e, "End of input"),
            Some(c) if "}]/\\:,=;#\x0c".contains(c) => {
                self.pos -= 1;
                self.syntax(e, "Expected literal value")
            }
            _ => Err(Error::JavaLinkingUnavailable(
                "JSONTokener non-string object member".into(),
            )),
        }
    }
    fn object(&mut self, e: &mut Engine) -> Result<u64, Error> {
        let id = super::bootstrap::new_default(e, object::OWNER, "Lorg/json/JSONObject;")?;
        match self.clean(e)? {
            Some('}') => return Ok(id),
            Some(_) => self.pos -= 1,
            None => return self.syntax(e, "End of input"),
        }
        loop {
            let key = self.object_string(e)?;
            if !matches!(self.clean(e)?, Some(':' | '=')) {
                let mut text: Vec<_> = "Expected ':' after ".encode_utf16().collect();
                text.extend_from_slice(&crate::strings::contents(e, key)?);
                return self.syntax_units(e, text);
            }
            if self.units.get(self.pos) == Some(&u16::from(b'>')) {
                self.pos += 1;
            }
            let value = self.object_string(e)?;
            object::invoke(
                e,
                id,
                "put",
                &[Register::Reference(key), Register::Reference(value)],
            )?;
            match self.clean(e)? {
                Some('}') => return Ok(id),
                Some(',' | ';') => (),
                _ => return self.syntax(e, "Unterminated object"),
            }
        }
    }
    fn array(&mut self, e: &mut Engine) -> Result<u64, Error> {
        match self.clean(e)? {
            Some('[') => (),
            None => return self.syntax(e, "End of input"),
            _ => {
                return Err(Error::JavaLinkingUnavailable(
                    "JSONTokener non-array input".into(),
                ))
            }
        }
        let list = array_list::new(e)?;
        let mut trailing = false;
        loop {
            match self.clean(e)? {
                None => return self.syntax(e, "Unterminated array"),
                Some(']') => {
                    if trailing {
                        array_list::append(e, list, 0)?;
                    }
                    return Ok(list);
                }
                Some(',' | ';') => array_list::append(e, list, 0)?,
                Some(start @ ('"' | '\'' | '{')) => {
                    let item = if start == '{' {
                        self.object(e)?
                    } else {
                        self.quoted(e, start as u16)?
                    };
                    array_list::append(e, list, item)?;
                    match self.clean(e)? {
                        Some(']') => return Ok(list),
                        Some(',' | ';') => (),
                        _ => return self.syntax(e, "Unterminated array"),
                    }
                }
                _ => {
                    return Err(Error::JavaLinkingUnavailable(
                        "JSONTokener non-quoted element".into(),
                    ))
                }
            }
            trailing = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{constructors, instances};

    fn new(e: &mut Engine, text: &str) -> (u64, Result<(), Error>) {
        let input = e.new_string(text).unwrap();
        let id = instances::allocate(e, OWNER, "Lorg/json/JSONArray;").unwrap();
        (id, constructors::string_argument(e, OWNER, id, input))
    }
    fn call(e: &mut Engine, id: u64, index: Option<i32>) -> Result<Returned, Error> {
        let args: Vec<_> = index
            .into_iter()
            .map(|i| Register::Word(i as u32))
            .collect();
        let (name, descriptor) = METHODS[args.len()];
        let target = MemberReference {
            owner: "Lorg/json/JSONArray;".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        invoke(e, OWNER, &target, id, &args).map(Option::unwrap)
    }

    #[test]
    fn default_constructor_allocates_independent_empty_lists() {
        let mut e = Engine::new().unwrap();
        let mut allocate = || {
            let id =
                crate::java::bootstrap::new_default(&mut e, OWNER, "Lorg/json/JSONArray;").unwrap();
            assert_eq!(call(&mut e, id, None).unwrap(), Returned::Word(0));
            e.java_instances.values[&id].fields
                [&(OWNER.into(), "values".into(), "Ljava/util/List;".into())]
                .clone()
        };
        assert_ne!(allocate(), allocate());
    }

    #[test]
    fn lenient_arrays_preserve_utf16_and_get_string_identity() {
        let mut e = Engine::new().unwrap();
        let (empty, result) = new(&mut e, "[]");
        result.unwrap();
        assert_eq!(call(&mut e, empty, None).unwrap(), Returned::Word(0));
        let (id, result) = new(
            &mut e,
            "\u{feff}#x\n[/*x*/ 'a\\n\\x\\uD800'; //x\r\n \"双\" ] trailing",
        );
        result.unwrap();
        assert_eq!(call(&mut e, id, None).unwrap(), Returned::Word(2));
        let first = call(&mut e, id, Some(0)).unwrap();
        let Returned::Reference(a) = first else {
            panic!()
        };
        assert_eq!(
            crate::strings::contents(&e, a).unwrap().as_ref(),
            &[97, 10, 120, 0xd800]
        );
        assert_eq!(call(&mut e, id, Some(0)).unwrap(), first);
        let Returned::Reference(b) = call(&mut e, id, Some(1)).unwrap() else {
            panic!()
        };
        assert_eq!(
            crate::strings::contents(&e, b).unwrap().as_ref(),
            &['双' as u16]
        );
    }

    fn exception(e: &Engine, error: &Error, expected: &str) -> u64 {
        let Error::UncaughtJavaException { object } = *error else {
            panic!("{error:?}")
        };
        let instance = &e.java_instances.values[&object];
        assert_eq!(instance.class, EXCEPTION);
        let Value::Reference(message) = instance.fields[&(
            "java/lang/Throwable".into(),
            "detailMessage".into(),
            "Ljava/lang/String;".into(),
        )] else {
            panic!()
        };
        assert_eq!(
            crate::strings::contents(e, message).unwrap().as_ref(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
        object
    }

    #[test]
    fn holes_are_java_null_and_bad_indices_keep_their_cause() {
        let mut e = Engine::new().unwrap();
        let (id, result) = new(&mut e, "[, 'x',]");
        result.unwrap();
        assert_eq!(call(&mut e, id, None).unwrap(), Returned::Word(3));
        for index in [0, 2] {
            let error = call(&mut e, id, Some(index)).unwrap_err();
            exception(&e, &error, &format!("Value at {index} is null."));
        }
        let error = call(&mut e, id, Some(-1)).unwrap_err();
        let object = exception(&e, &error, "Index -1 out of range [0..3)");
        let Value::Reference(cause) = e.java_instances.values[&object].fields[&(
            "java/lang/Throwable".into(),
            "cause".into(),
            "Ljava/lang/Throwable;".into(),
        )] else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&cause].class,
            "java/lang/IndexOutOfBoundsException"
        );
    }

    #[test]
    fn null_input_fails_at_the_tokener_length_read() {
        let mut e = Engine::new().unwrap();
        let id = instances::allocate(&mut e, OWNER, "Lorg/json/JSONArray;").unwrap();
        let Err(Error::UncaughtJavaException { object }) =
            constructors::string_argument(&mut e, OWNER, id, 0)
        else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Failed
        );
    }

    #[test]
    fn array_objects_keep_insertion_order_and_use_json_tokener_separators() {
        let mut e = Engine::new().unwrap();
        let (id, result) = new(
            &mut e,
            r#"[{ /* empty */ },{'b'=>'old';'a':'a\/b', "b"="\u0062"}]"#,
        );
        result.unwrap();
        for (index, expected) in [(0, "{}"), (1, r#"{"b":"b","a":"a\/b"}"#)] {
            let Returned::Reference(output) = call(&mut e, id, Some(index)).unwrap() else {
                panic!()
            };
            assert_eq!(
                crate::strings::contents(&e, output).unwrap(),
                expected.encode_utf16().collect::<Vec<_>>().into()
            );
        }
    }
    #[test]
    fn opt_preserves_object_identity_and_returns_null_for_holes_or_missing_indices() {
        let mut e = Engine::new().unwrap();
        let (id, result) = new(&mut e, "[{},,{}]");
        result.unwrap();
        let target = MemberReference {
            owner: "Lorg/json/JSONArray;".into(),
            name: "opt".into(),
            descriptor: "(I)Ljava/lang/Object;".into(),
        };
        let mut opt = |index| {
            invoke(&mut e, OWNER, &target, id, &[Register::Word(index)])
                .unwrap()
                .unwrap()
        };
        let first = opt(0);
        assert_eq!(opt(0), first);
        assert_ne!(first, Returned::Reference(0));
        assert_ne!(first, opt(2));
        for index in [u32::MAX, 1, 3] {
            assert_eq!(opt(index), Returned::Reference(0));
        }
    }

    #[test]
    fn syntax_failures_and_unsupported_values_do_not_publish_an_empty_array() {
        let mut e = Engine::new().unwrap();
        for (input, message) in [
            ("\u{feff}['😂", "Unterminated string at character 4 of ['😂"),
            (
                "[{'x' 'y'}]",
                "Expected ':' after x at character 7 of [{'x' 'y'}]",
            ),
            (
                "[{'x':}]",
                "Expected literal value at character 6 of [{'x':}]",
            ),
            (
                "[{'x':'y']",
                "Unterminated object at character 10 of [{'x':'y']",
            ),
            ("[/*", "Unterminated comment at character 3 of [/*"),
            (
                "['\\u00xz']",
                "Invalid escape sequence: 00xz at character 8 of ['\\u00xz']",
            ),
        ] {
            let (id, result) = new(&mut e, input);
            exception(&e, &result.unwrap_err(), message);
            assert_eq!(
                e.java_instances.values[&id].construction,
                Construction::Failed
            );
        }
        for text in ["[true]", "[null]", "[42]", "[{'k':42}]", "[[]]", "[bare]"] {
            let (id, result) = new(&mut e, text);
            assert!(matches!(result, Err(Error::JavaLinkingUnavailable(_))));
            assert_eq!(
                e.java_instances.values[&id].construction,
                Construction::Allocated
            );
        }
    }
}
