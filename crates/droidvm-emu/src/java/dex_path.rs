//! Android 16 libcore `DexPathList.java`:312–332 and 496–516.
//! Materialize Java Files and library elements from explicit guest paths.
//! Archive opens use only the explicitly mounted, verified guest snapshot.
mod installed;
#[cfg(test)]
mod installed_tests;
mod list;
#[cfg(test)]
mod list_tests;
pub(super) mod loader;
#[cfg(test)]
mod loader_tests;
pub(super) mod lookup;
use super::{
    array_list, arrays,
    bootstrap::shapes::Initializer,
    classes,
    constructors::{self, path_element},
    file, instances,
    values::Value,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(super) const OWNER: &str = "dalvik/system/DexPathList";
const ELEMENTS: &str = "[Ldalvik/system/DexPathList$NativeLibraryElement;";
const METHODS: [(&str, &str); 2] = [
    ("splitPaths", "(Ljava/lang/String;Z)Ljava/util/List;"),
    (
        "makePathElements",
        "(Ljava/util/List;)[Ldalvik/system/DexPathList$NativeLibraryElement;",
    ),
];
pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 10,
            code: None,
        })
}
fn invalid(reason: &str) -> Error {
    Error::InvalidJavaMethod(reason.into())
}
pub(super) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !METHODS.contains(&(name, descriptor)) {
        return Ok(false);
    }
    let class = e
        .java_methods
        .classes
        .get(OWNER)
        .ok_or_else(|| invalid("missing DexPathList"))?;
    if class.source.is_some()
        || class.definition.name != "Ldalvik/system/DexPathList;"
        || !matches!(
            class.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(Initializer::Empty)
        )
        || !class.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == descriptor && m.code.is_none() && m.access_flags == 10
        })
    {
        return Err(invalid("untrusted DexPathList method"));
    }
    Ok(true)
}
fn new_file(e: &mut Engine, text: u64) -> Result<u64, Error> {
    let id = instances::allocate(e, OWNER, "Ljava/io/File;")?;
    file::initialize(e, id, text)?;
    Ok(id)
}
pub(super) fn split(e: &mut Engine, path: u64, dirs_only: bool) -> Result<u64, Error> {
    let list = array_list::new(e)?;
    if path == 0 {
        return Ok(list);
    }
    classes::initialize_engine(e, "java/io/File", e.current_tid)?;
    let Some(Value::Reference(separator)) = e.java_methods.classes["java/io/File"]
        .fields
        .get(&("pathSeparator".into(), "Ljava/lang/String;".into()))
    else {
        return Err(invalid("missing File.pathSeparator"));
    };
    let colon = u16::from(b':');
    if strings::contents(e, *separator)?.as_ref() != [colon] {
        return Err(invalid("unexpected Android path separator"));
    }
    let units = strings::contents(e, path)?;
    // String.split(regex, 0) drops trailing empty parts only after a match.
    // The no-match path preserves the original String, including "".
    let end = units.iter().rposition(|&c| c != colon).map_or(0, |i| i + 1);
    if end == 0 && !units.is_empty() {
        return Ok(list);
    }
    for part in units[..end].split(|&c| c == colon) {
        if dirs_only {
            // stat receives the original component before File normalizes it.
            if part.contains(&0) {
                return Err(Error::JavaLinkingUnavailable(
                    "embedded NUL in Android stat path".into(),
                ));
            }
            let bytes = strings::encode_art_utf8(part);
            if crate::files::path_kind(e, &bytes)? != Ok(crate::files::PathKind::Directory) {
                continue;
            }
        }
        let text = if part.len() == units.len() {
            path
        } else {
            strings::create(e, part)?
        };
        let file = new_file(e, text)?;
        array_list::append(e, list, file)?;
    }
    Ok(list)
}

fn native_element(e: &mut Engine, id: u64) -> Result<Option<u64>, Error> {
    if id == 0 {
        let object=constructors::throwable::null_with_message(e,"Attempt to invoke virtual method 'java.lang.String java.io.File.getPath()' on a null object reference")?;
        return Err(Error::UncaughtJavaException { object });
    }
    let path = strings::contents(e, file::path(e, id)?)?;
    let separator = [u16::from(b'!'), u16::from(b'/')];
    if let Some(i) = path.windows(2).position(|parts| parts == separator) {
        let archive = strings::create(e, &path[..i])?;
        let file = new_file(e, archive)?;
        let dir = strings::create(e, &path[i + 2..])?;
        classes::initialize_engine(e, path_element::NATIVE, e.current_tid)?;
        return path_element::zip(e, None, file, dir).map(Some);
    }
    if !file::access::check(e, id, "isDirectory")? {
        return Ok(None);
    }
    let target = MemberReference {
        owner: format!("L{};", path_element::NATIVE),
        name: "<init>".into(),
        descriptor: "(Ljava/io/File;)V".into(),
    };
    let element = instances::allocate(e, OWNER, &target.owner)?;
    if !constructors::invoke_argument(e, &target, element, Some(Value::Reference(id)))? {
        return Err(invalid("missing native directory constructor"));
    }
    Ok(Some(element))
}
pub(super) fn elements(e: &mut Engine, list: u64) -> Result<u64, Error> {
    if list == 0 {
        let object=constructors::throwable::null_with_message(e,"Attempt to invoke interface method 'int java.util.List.size()' on a null object reference")?;
        return Err(Error::UncaughtJavaException { object });
    }
    let files = array_list::contents(e, list)?;
    native_elements(e, files)
}

fn native_elements(e: &mut Engine, files: Vec<u64>) -> Result<u64, Error> {
    let len = i32::try_from(files.len()).map_err(|_| invalid("excessive native path list"))?;
    let array = arrays::allocate(e, OWNER, ELEMENTS, len)?;
    let mut index = 0;
    for file in files {
        if let Some(element) = native_element(e, file)? {
            arrays::put_reference(e, array, index, element)?;
            index += 1;
        }
    }
    if index == len {
        return Ok(array);
    }
    classes::initialize_engine(e, "java/util/Arrays", e.current_tid)?;
    let trimmed = arrays::allocate(e, OWNER, ELEMENTS, index)?;
    for pos in 0..index {
        let id = arrays::get_reference(e, array, pos)?;
        arrays::put_reference(e, trimmed, pos, id)?;
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn archive_component_preserves_java_characters_and_no_split_identity() {
        let mut e = Engine::new().unwrap();
        e.configure_java_file_properties("/guest", None, None, None)
            .unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let units = [0xd800, 33, 47, 0xdc00, 33, 47, 0x7528];
        let original = strings::create(&mut e, &units).unwrap();
        let list = split(&mut e, original, false).unwrap();
        let paths = array_list::contents(&e, list).unwrap();
        assert_eq!(paths.len(), 1);
        assert_eq!(file::path(&e, paths[0]).unwrap(), original);
        let result = elements(&mut e, list).unwrap();
        assert_eq!(arrays::descriptor(&e, result), Some(ELEMENTS));
        assert_eq!(arrays::length(&e, result).unwrap(), 1);
        let obj = arrays::get_reference(&e, result, 0).unwrap();
        let fields = &e.java_instances.values[&obj].fields;
        let get = |name: &str, ty: &str| {
            let Value::Reference(id) =
                fields[&(path_element::NATIVE.into(), name.into(), ty.into())]
            else {
                panic!()
            };
            id
        };
        let archive = get("path", "Ljava/io/File;");
        let suffix = get("zipDir", "Ljava/lang/String;");
        assert_eq!(
            strings::contents(&e, file::path(&e, archive).unwrap())
                .unwrap()
                .as_ref(),
            &units[..1]
        );
        assert_eq!(strings::contents(&e, suffix).unwrap().as_ref(), &units[3..]);
    }
    #[test]
    fn list_null_element_throws_instead_of_disappearing_from_search_order() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let list = array_list::new(&mut e).unwrap();
        array_list::append(&mut e, list, 0).unwrap();
        let Err(Error::UncaughtJavaException { object }) = elements(&mut e, list) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
    }
}
