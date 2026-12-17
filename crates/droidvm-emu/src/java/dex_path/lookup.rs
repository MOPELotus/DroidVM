//! Android 16 `DexPathList.java` lines 590–602 and 850–902. File-backed entries.
use super::{classes, file, instances, invalid, path_element::NATIVE, Initializer, Value};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::Method;
const IO: &str = "libcore/io/IoUtils";
pub(in crate::java) fn definition(owner: &str) -> Option<Method> {
    let name = match owner {
        super::OWNER => "findLibrary",
        NATIVE => "findNativeLibrary",
        _ => return None,
    };
    Some(Method {
        name: name.into(),
        descriptor: "(Ljava/lang/String;)Ljava/lang/String;".into(),
        access_flags: 1,
        code: None,
    })
}
pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    let Some(method) = definition(owner) else {
        return Ok(false);
    };
    if method.name != name || method.descriptor != descriptor {
        return Ok(false);
    }
    let class = e
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| invalid("missing native path element"))?;
    if class.source.is_some()
        || class.definition.name != format!("L{owner};")
        || !matches!(
            class.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(Initializer::Empty)
        )
        || !class.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == descriptor && m.code.is_none() && m.access_flags == 1
        })
    {
        return Err(invalid("untrusted native path element method"));
    }
    Ok(true)
}

pub(in crate::java) fn find(e: &mut Engine, receiver: u64, name: u64) -> Result<u64, Error> {
    let element = e
        .java_instances
        .values
        .get(&receiver)
        .filter(|o| o.class == NATIVE && o.construction == instances::Construction::Complete)
        .ok_or_else(|| invalid("invalid native path element"))?;
    let field = |key: &str, ty: &str| (NATIVE.into(), key.into(), ty.into());
    let reference = |key: &str, ty: &str| match element.fields.get(&field(key, ty)) {
        Some(Value::Reference(id)) => Ok(*id),
        _ => Err(invalid("invalid native path element field")),
    };
    let parent = reference("path", "Ljava/io/File;")?;
    let dir = reference("zipDir", "Ljava/lang/String;")?;
    let initialized = field("initialized", "Z");
    let Some(Value::Boolean(ready)) = element.fields.get(&initialized) else {
        return Err(invalid("invalid element readiness flag"));
    };
    crate::java::monitor::check_synchronized(e, receiver)?;
    if dir != 0 {
        return Err(Error::JavaLinkingUnavailable(
            "archive path needs ClassPathURLStreamHandler".into(),
        ));
    }
    if !ready {
        e.java_instances
            .values
            .get_mut(&receiver)
            .unwrap()
            .fields
            .insert(initialized, Value::Boolean(true));
    }
    let child = instances::allocate(e, NATIVE, "Ljava/io/File;")?;
    file::initialize_child(e, child, parent, name)?;
    let path = file::path(e, child)?;
    classes::initialize_engine(e, IO, e.current_tid)?;
    let units = strings::contents(e, path)?;
    if units.contains(&0) {
        return Err(Error::JavaLinkingUnavailable(
            "embedded NUL in Android open path".into(),
        ));
    }
    if crate::files::can_open_read_only(e, &strings::encode_art_utf8(&units))? {
        Ok(path)
    } else {
        Ok(0)
    }
}

// DexPathList.findLibrary maps the logical name once, even for an empty list.
// Preserve short-circuiting, including unsupported later archive entries.
pub(in crate::java) fn find_library(
    e: &mut Engine,
    receiver: u64,
    name: u64,
) -> Result<u64, Error> {
    use super::{arrays, ELEMENTS, OWNER};
    use crate::java::{system_clock::SYSTEM, system_methods};
    let list = e
        .java_instances
        .values
        .get(&receiver)
        .filter(|o| o.class == OWNER && o.construction == instances::Construction::Complete)
        .ok_or_else(|| invalid("invalid DexPathList receiver"))?;
    let Some(&Value::Reference(entries)) = list.fields.get(&(
        OWNER.into(),
        "nativeLibraryPathElements".into(),
        ELEMENTS.into(),
    )) else {
        return Err(invalid("missing native library path elements"));
    };
    classes::initialize_engine(e, SYSTEM, e.current_tid)?;
    let mapped = system_methods::map_name(e, name)?;
    if arrays::descriptor(e, entries) != Some(ELEMENTS) {
        return Err(invalid("invalid native library path array"));
    }
    let length = i32::try_from(arrays::length(e, entries)?)
        .map_err(|_| invalid("excessive native library path array"))?;
    for i in 0..length {
        let element = arrays::get_reference(e, entries, i)?;
        let path = find(e, element, mapped)?;
        if path != 0 {
            return Ok(path);
        }
    }
    Ok(0)
}
