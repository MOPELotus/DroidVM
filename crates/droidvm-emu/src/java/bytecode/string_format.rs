//! Locale-independent subset of String.format(String, Object...).
use super::Register;
use crate::java::{arrays, builder, constructors::throwable};
use crate::{strings, Engine, Error};

pub(in crate::java) const DESC: &str = "(Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;";
pub(in crate::java) fn declared(
    e: &Engine,
    class: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if class != "java/lang/String" || name != "format" || desc != DESC {
        return Ok(false);
    }
    if !e.java_methods.classes.get(class).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 0x89 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod("unverified String.format".into()));
    }
    Ok(true)
}
fn unsupported(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(reason.into())
}

// A Formattable has a separate formatTo dispatch. Restrict user classes to
// direct Object or Enum subclasses without additional interfaces.
fn text(e: &mut Engine, id: u64) -> Result<u64, Error> {
    if id != 0 && !strings::is_string(e, id) {
        let known = e
            .java_instances
            .values
            .get(&id)
            .and_then(|v| e.java_methods.classes.get(&v.class))
            .is_some_and(|c| {
                (c.source.is_some()
                    && c.definition.interfaces.is_empty()
                    && matches!(
                        c.definition.parent.as_deref(),
                        Some("Ljava/lang/Enum;" | "Ljava/lang/Object;")
                    ))
                    || (c.source.is_none()
                        && matches!(
                            c.definition.name.as_str(),
                            "Ljava/io/File;" | "Ljava/lang/StringBuilder;"
                        ))
            });
        if !known {
            return Err(unsupported(
                "String.format requires verified non-Formattable argument",
            ));
        }
    }
    builder::object_string(e, id)
}
pub(super) fn invoke(e: &mut Engine, args: &[Register]) -> Result<u64, Error> {
    let reference = |arg: &Register| match arg {
        Register::Reference(id) => Ok(*id),
        Register::Word(0) => Ok(0),
        _ => Err(Error::InvalidJavaMethod(
            "expected String.format reference".into(),
        )),
    };
    let [fmt, values] = args else {
        return Err(Error::InvalidJavaMethod(
            "expected two String.format arguments".into(),
        ));
    };
    let (fmt, values) = (reference(fmt)?, reference(values)?);
    if fmt == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let template = strings::contents(e, fmt)?;
    let mut result = Vec::new();
    let mut index = 0;
    let mut units = template.iter().copied();
    while let Some(unit) = units.next() {
        if unit != 37 {
            result.push(unit);
            continue;
        }
        match units.next() {
            Some(37) => result.push(37),
            Some(115) => {
                let id = if values == 0 {
                    0
                } else {
                    if index as usize >= arrays::length(e, values)? {
                        return Err(unsupported("unmodeled MissingFormatArgumentException"));
                    }
                    arrays::get_reference(e, values, index)?
                };
                index += 1;
                let value = text(e, id)?;
                if value == 0 {
                    result.extend("null".encode_utf16());
                } else {
                    result.extend_from_slice(&strings::contents(e, value)?);
                }
            }
            _ => return Err(unsupported("unsupported String.format conversion")),
        }
    }
    strings::create(e, &result)
}

#[test]
fn format_preserves_utf16_and_distinguishes_missing_and_null_arguments() {
    use Register::{Reference, Word};
    let mut e = Engine::new().unwrap();
    let fmt = e.new_string("%%:%s/%s").unwrap();
    let input = strings::create(&mut e, &[0xd800, 0, 37]).unwrap();
    let values = arrays::allocate(&mut e, "java/lang/String", "[Ljava/lang/Object;", 2).unwrap();
    arrays::put_reference(&mut e, values, 0, input).unwrap();
    let result = invoke(&mut e, &[Reference(fmt), Reference(values)]).unwrap();
    assert_eq!(
        &*strings::contents(&e, result).unwrap(),
        &[37, 58, 0xd800, 0, 37, 47, 110, 117, 108, 108]
    );
    let result = invoke(&mut e, &[Reference(fmt), Word(0)]).unwrap();
    assert_eq!(
        &*strings::contents(&e, result).unwrap(),
        "%:null/null".encode_utf16().collect::<Vec<_>>()
    );
    for pattern in ["%s%s%s", "%d", "%"] {
        let fmt = e.new_string(pattern).unwrap();
        assert!(matches!(
            invoke(&mut e, &[Reference(fmt), Reference(values)]),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
    assert!(matches!(
        invoke(&mut e, &[Word(0), Word(0)]),
        Err(Error::UncaughtJavaException { .. })
    ));
}
