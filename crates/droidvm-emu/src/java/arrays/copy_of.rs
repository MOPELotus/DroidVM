//! Android 16 libcore java/util/Arrays.java:3722–3724,3751–3759.
use super::{allocate_initialized, can_store, descriptor, get_reference, invalid, length, Init};
use crate::java::{
    assignability, bytecode::Register, class_queries, constructors::throwable,
    types::pretty_reference,
};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const OWNER: &str = "java/util/Arrays";
const SAME: &str = "([Ljava/lang/Object;I)[Ljava/lang/Object;";
const TYPED: &str = "([Ljava/lang/Object;ILjava/lang/Class;)[Ljava/lang/Object;";

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    [SAME, TYPED]
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|desc| Method {
            name: "copyOf".into(),
            descriptor: desc.into(),
            access_flags: 9,
            code: None,
        })
}

fn reference(arg: Register) -> Result<u64, Error> {
    match arg {
        Register::Reference(id) => Ok(id),
        Register::Word(0) => Ok(0),
        _ => Err(invalid("expected copyOf reference")),
    }
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || name != "copyOf" || !matches!(desc, SAME | TYPED) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(OWNER).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.name == "Ljava/util/Arrays;"
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unexpected Arrays.copyOf declaration".into(),
        ));
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    owner: &str,
    method: &Method,
    args: &[Register],
) -> Result<Option<u64>, Error> {
    let desc = method.descriptor.as_str();
    if !declared(e, owner, &method.name, desc)? {
        return Ok(None);
    }
    if method.access_flags != 9 || method.code.is_some() {
        return Err(Error::InvalidJavaMethod(
            "unexpected Arrays.copyOf declaration".into(),
        ));
    }
    let (source, size, mirror) = match args {
        [src, Register::Word(n)] if desc == SAME => (reference(*src)?, *n, None),
        [src, Register::Word(n), ty] if desc == TYPED => {
            (reference(*src)?, *n, Some(reference(*ty)?))
        }
        _ => return Err(invalid("unexpected Arrays.copyOf arguments")),
    };
    copy(e, source, size as i32, mirror).map(Some)
}

fn exception(e: &mut Engine, class: &str, message: &str) -> Result<Error, Error> {
    Ok(Error::UncaughtJavaException {
        object: throwable::construct_native(e, class, throwable::Message::Text(message))?,
    })
}

// ART common_throws.cc:451–459,659–662. The short overload evaluates
// original.getClass() first. The typed one reads original.length only after
// Array.newInstance has validated the requested type and length.
fn null_call(e: &mut Engine, method: &str) -> Result<Error, Error> {
    exception(
        e,
        "java/lang/NullPointerException",
        &format!("Attempt to invoke virtual method '{method}' on a null object reference"),
    )
}

pub(in crate::java) fn snapshot(
    e: &mut Engine,
    source: u64,
    len: i32,
    preserve: bool,
) -> Result<u64, Error> {
    let mirror = if preserve {
        None
    } else {
        Some(e.intern_class("[Ljava/lang/Object;")?)
    };
    copy(e, source, len, mirror)
}

fn copy(e: &mut Engine, source: u64, size: i32, mirror: Option<u64>) -> Result<u64, Error> {
    let original = if source == 0 {
        None
    } else {
        Some(
            descriptor(e, source)
                .filter(|s| s.starts_with("[L") || s.starts_with("[["))
                .ok_or_else(|| invalid("copyOf requires an Object[] source"))?
                .to_owned(),
        )
    };
    let target = match mirror {
        None => match original.as_ref() {
            Some(ty) => ty.clone(),
            None => return Err(null_call(e, "java.lang.Class java.lang.Object.getClass()")?),
        },
        Some(0) => {
            return Err(null_call(
                e,
                "java.lang.Class java.lang.Class.getComponentType()",
            )?)
        }
        Some(id) => class_queries::descriptor(e, id)?,
    };
    // libcore java/lang/reflect/Array.java:774–795, ART common_throws.cc:164–169,389–392.
    let Some(component) = target.strip_prefix('[') else {
        return Err(null_call(e, "boolean java.lang.Class.isPrimitive()")?);
    };
    if size < 0 {
        return Err(exception(
            e,
            "java/lang/NegativeArraySizeException",
            &size.to_string(),
        )?);
    }
    if !component.starts_with(['L', '[']) {
        let name = pretty_reference(&target)?;
        return Err(exception(
            e,
            "java/lang/ClassCastException",
            &format!("{name} cannot be cast to java.lang.Object[]"),
        )?);
    }
    let Some(original) = original else {
        return Err(exception(
            e,
            "java/lang/NullPointerException",
            "Attempt to get length of null array",
        )?);
    };
    // ART native/java_lang_System.cc:152–164, mirror/object_array-inl.h:305–315.
    // No caller can observe a partially copied fresh destination. Validate
    // only the copied prefix before reserving VM storage.
    let count = length(e, source)?.min(size as usize);
    if count != 0 && !assignability::assignable(e, &original, &target)? {
        for i in 0..count {
            let value = get_reference(e, source, i as i32)?;
            if !can_store(e, value, component)? {
                let from = pretty_reference(&assignability::reference_descriptor(e, value)?)?;
                let to = pretty_reference(&target)?;
                return Err(exception(e, "java/lang/ArrayStoreException", &format!(
                    "source[{i}] of type {from} cannot be stored in destination array of type {to}"))?);
            }
        }
    }
    allocate_initialized(e, &target, size, Init::CopyReferences(source))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, classes};

    const OBJECTS: &str = "[Ljava/lang/Object;";
    const STRINGS: &str = "[Ljava/lang/String;";

    fn call(e: &mut Engine, src: u64, size: i32, target: Option<u64>) -> Result<u64, Error> {
        classes::initialize_engine(e, OWNER, e.current_tid)?;
        let desc = if target.is_some() { TYPED } else { SAME };
        let method = e.java_methods.classes[OWNER]
            .definition
            .methods
            .iter()
            .find(|m| m.name == "copyOf" && m.descriptor == desc)
            .unwrap()
            .clone();
        let mut args = vec![Register::Reference(src), Register::Word(size as u32)];
        args.extend(target.map(Register::Reference));
        Ok(invoke(e, OWNER, &method, &args)?.unwrap())
    }

    fn thrown(e: &mut Engine, src: u64, size: i32, target: Option<u64>) -> String {
        let Err(Error::UncaughtJavaException { object }) = call(e, src, size, target) else {
            panic!("expected Java exception")
        };
        assert!(crate::jni::pending(e).is_none());
        e.java_instances.values[&object].class.clone()
    }

    #[test]
    fn copy_keeps_the_runtime_class_but_has_independent_storage() {
        let mut e = Engine::new().unwrap();
        let src = arrays::allocate(&mut e, OWNER, STRINGS, 1).unwrap();
        let value = e.new_string("item").unwrap();
        arrays::put_reference(&mut e, src, 0, value).unwrap();
        for size in [0, 1, 3] {
            let out = call(&mut e, src, size, None).unwrap();
            assert_ne!(out, src);
            assert_eq!(descriptor(&e, out), Some(STRINGS));
            assert_eq!(length(&e, out).unwrap(), size as usize);
            if size > 0 {
                assert_eq!(get_reference(&e, out, 0).unwrap(), value);
                arrays::put_reference(&mut e, out, 0, 0).unwrap();
                assert_eq!(get_reference(&e, src, 0).unwrap(), value);
            }
            for i in 1..size {
                assert_eq!(get_reference(&e, out, i).unwrap(), 0);
            }
        }
        let objects = e.intern_class(OBJECTS).unwrap();
        let out = call(&mut e, src, 1, Some(objects)).unwrap();
        assert_eq!(descriptor(&e, out), Some(OBJECTS));
        assert_eq!(get_reference(&e, out, 0).unwrap(), value);
    }

    #[test]
    fn narrowed_copy_checks_only_elements_in_the_copied_prefix() {
        let mut e = Engine::new().unwrap();
        let src = arrays::allocate(&mut e, OWNER, OBJECTS, 3).unwrap();
        let string = e.new_string("item").unwrap();
        let bytes = e.new_byte_array(&[1]).unwrap();
        arrays::put_reference(&mut e, src, 1, string).unwrap();
        arrays::put_reference(&mut e, src, 2, bytes).unwrap();
        let strings = e.intern_class(STRINGS).unwrap();
        let out = call(&mut e, src, 2, Some(strings)).unwrap();
        assert_eq!(descriptor(&e, out), Some(STRINGS));
        assert_eq!(get_reference(&e, out, 0).unwrap(), 0);
        assert_eq!(get_reference(&e, out, 1).unwrap(), string);
        assert_eq!(
            thrown(&mut e, src, 3, Some(strings)),
            "java/lang/ArrayStoreException"
        );
        assert_eq!(get_reference(&e, src, 2).unwrap(), bytes);
        arrays::put_reference(&mut e, src, 1, 0).unwrap();
        let matrix = e.intern_class("[[B").unwrap();
        let out = call(&mut e, src, 4, Some(matrix)).unwrap();
        assert_eq!(descriptor(&e, out), Some("[[B"));
        assert_eq!(get_reference(&e, out, 2).unwrap(), bytes);
        assert_eq!(get_reference(&e, out, 3).unwrap(), 0);
    }

    #[test]
    fn exception_precedence_follows_get_class_then_new_array_then_length() {
        let mut e = Engine::new().unwrap();
        let src = arrays::allocate(&mut e, OWNER, OBJECTS, 0).unwrap();
        let strings = e.intern_class(STRINGS).unwrap();
        let bytes = e.intern_class("[B").unwrap();
        let non_array = e.intern_class("java/lang/String").unwrap();
        let null = "java/lang/NullPointerException";
        let negative = "java/lang/NegativeArraySizeException";
        assert_eq!(thrown(&mut e, 0, -1, None), null);
        assert_eq!(thrown(&mut e, src, -1, None), negative);
        assert_eq!(thrown(&mut e, src, -1, Some(0)), null);
        assert_eq!(thrown(&mut e, 0, -1, Some(strings)), negative);
        assert_eq!(thrown(&mut e, 0, 0, Some(strings)), null);
        assert_eq!(thrown(&mut e, src, 1, Some(non_array)), null);
        assert_eq!(thrown(&mut e, src, -1, Some(bytes)), negative);
        assert_eq!(
            thrown(&mut e, src, 1, Some(bytes)),
            "java/lang/ClassCastException"
        );
        assert!(matches!(
            call(&mut e, src, i32::MAX, None),
            Err(Error::InvalidJavaArray(_))
        ));
    }
}
