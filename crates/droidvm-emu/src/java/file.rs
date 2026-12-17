//! Android 16 libcore java.io.FileSystem and startup property snapshots.
use super::{
    classes::State,
    fields::{self, Operand},
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

pub(super) mod access;
pub(super) mod canonical;
#[cfg(test)]
#[path = "file/tests.rs"]
mod instance_tests;
mod paths;

use super::{constructors, instances::Construction, values::Value};
use crate::strings;
use droidvm_apk::dex::Method;

const FILE: &str = "java/io/File";
const STRING: &str = "Ljava/lang/String;";
// Android 16 File.java:286,519,553. Only exact File receivers are supported.
pub(super) const CHILD_CTOR: &str = "(Ljava/io/File;Ljava/lang/String;)V";
pub(super) const STRING_CHILD_CTOR: &str = "(Ljava/lang/String;Ljava/lang/String;)V";
pub(super) fn child_constructor(desc: &str) -> bool {
    matches!(desc, CHILD_CTOR | STRING_CHILD_CTOR)
}
const METHODS: [(&str, &str, u32); 15] = [
    ("<init>", "(Ljava/lang/String;)V", 0x10001),
    ("<init>", CHILD_CTOR, 0x10001),
    ("<init>", STRING_CHILD_CTOR, 0x10001),
    ("getPath", "()Ljava/lang/String;", 1),
    ("getParent", "()Ljava/lang/String;", 1),
    ("getAbsolutePath", "()Ljava/lang/String;", 1),
    ("getCanonicalPath", "()Ljava/lang/String;", 1),
    ("getCanonicalFile", "()Ljava/io/File;", 1),
    ("exists", "()Z", 1),
    ("canRead", "()Z", 1),
    ("canWrite", "()Z", 1),
    ("canExecute", "()Z", 1),
    ("isDirectory", "()Z", 1),
    ("isFile", "()Z", 1),
    ("getTotalSpace", "()J", 1),
];
pub(super) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| class == FILE)
        .map(|(name, descriptor, access_flags)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
}
pub(super) fn declared(e: &Engine, class: &str, name: &str, desc: &str) -> Result<bool, Error> {
    let Some(&(_, _, flags)) = METHODS
        .iter()
        .find(|&&(n, d, _)| class == FILE && n == name && d == desc)
    else {
        return Ok(false);
    };
    let c = e
        .java_methods
        .classes
        .get(FILE)
        .ok_or_else(|| invalid("missing File"))?;
    if c.source.is_some()
        || c.definition.name != "Ljava/io/File;"
        || !matches!(
            c.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(super::bootstrap::shapes::Initializer::Io(
                super::bootstrap::shapes::IoInit::File
            ))
        )
        || !c.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == flags && m.code.is_none()
        })
    {
        return Err(invalid("untrusted File method"));
    }
    Ok(true)
}
fn invalid(reason: &str) -> Error {
    Error::InvalidJavaObject(reason.into())
}

pub(super) fn initialize(e: &mut Engine, id: u64, input: u64) -> Result<(), Error> {
    initialize_child(e, id, 0, input)
}

// File.java:366–382. A null parent and an empty parent are distinct.
pub(super) fn initialize_child(
    e: &mut Engine,
    id: u64,
    parent: u64,
    input: u64,
) -> Result<(), Error> {
    initialize_pair(e, id, CHILD_CTOR, parent, input)
}

pub(super) fn initialize_pair(
    e: &mut Engine,
    id: u64,
    desc: &str,
    parent: u64,
    input: u64,
) -> Result<(), Error> {
    if !child_constructor(desc) {
        return Err(invalid("invalid File parent signature"));
    }
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == FILE && v.construction == Construction::Allocated)
    {
        return Err(invalid("File constructor requires an uninitialized File"));
    }
    if input == 0 {
        let object = constructors::throwable::throw_null(e)?;
        e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Failed;
        return Err(Error::UncaughtJavaException { object });
    }
    // Android b/25859957 checks the raw String parent before normalization.
    // Only the File overload substitutes the root for an empty path.
    let base = match (desc, parent) {
        (_, 0) => None,
        (STRING_CHILD_CTOR, p) if strings::contents(e, p)?.is_empty() => None,
        (STRING_CHILD_CTOR, p) => Some(paths::normalize(e, p)?.0),
        (_, p) => {
            let base = path(e, p)?;
            Some(if strings::contents(e, base)?.is_empty() {
                strings::intern_units(e, &[u16::from(b'/')])?
            } else {
                base
            })
        }
    };
    let (path, prefix) = if let Some(base) = base {
        let (child, _) = paths::normalize(e, input)?;
        let joined = paths::resolve(e, base, child)?;
        let absolute = strings::contents(e, joined)?.first() == Some(&u16::from(b'/'));
        (joined, i32::from(absolute))
    } else {
        paths::normalize(e, input)?
    };
    constructors::bootstrap(
        e,
        id,
        FILE,
        &[
            ("path", STRING, Value::Reference(path)),
            ("prefixLength", "I", Value::Int(prefix)),
        ],
    )
}
fn string_field(e: &Engine, id: u64, owner: &str, name: &str) -> Result<u64, Error> {
    let value = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.class == owner && v.construction == Construction::Complete)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), STRING.into())));
    match value {
        Some(Value::Reference(s)) if strings::is_string(e, *s) => Ok(*s),
        _ => Err(invalid("invalid filesystem String field or receiver")),
    }
}
pub(super) fn path(e: &Engine, id: u64) -> Result<u64, Error> {
    string_field(e, id, FILE, "path")
}
// File.java:480-488. `getParent` finds the last separator and returns the
// prefix before it. A separator before `prefixLength` means the path has no
// usable parent, so a prefix longer than the path returns null and a longer
// path returns its whole prefix. `File(String)` normalizes, so the only
// reachable case with `index < prefixLength` is the root path "/".
pub(super) fn parent(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let value = path(e, id)?;
    let prefix = int_field(e, id, FILE, "prefixLength")?;
    let units = strings::contents(e, value)?;
    let prefix = usize::try_from(prefix).unwrap_or(0);
    let index = units.iter().rposition(|&unit| unit == SLASH);
    // No separator at all, or one inside the prefix.
    if index.is_none_or(|index| index < prefix) {
        if prefix > 0 && units.len() > prefix {
            return strings::intern_units(e, &units[..prefix]);
        }
        return Ok(0);
    }
    let index = index.unwrap_or_default();
    strings::intern_units(e, &units[..index])
}

fn int_field(e: &Engine, id: u64, owner: &str, name: &str) -> Result<i32, Error> {
    let value = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.class == owner && v.construction == Construction::Complete)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), "I".into())));
    match value {
        Some(Value::Int(number)) => Ok(*number),
        _ => Err(invalid("invalid filesystem int field or receiver")),
    }
}

pub(super) fn absolute(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let value = path(e, id)?;
    let Some(Value::Reference(fs)) = e.java_methods.classes[FILE]
        .fields
        .get(&("fs".into(), "Ljava/io/FileSystem;".into()))
    else {
        return Err(invalid("missing File.fs"));
    };
    let dir = string_field(e, *fs, "java/io/UnixFileSystem", "userDir")?;
    paths::absolute(e, value, dir)
}

// Android 16 File.java:1780-1789; UnixFileSystem.java:463-469;
// UnixFileSystem_md.c:526-530. jlong_mul wraps modulo 2^64.
pub(super) fn total_space(e: &Engine, id: u64) -> Result<u64, Error> {
    let value = path(e, id)?;
    let units = strings::contents(e, value)?;
    if units.contains(&0) {
        return Ok(0);
    }
    let path = String::from_utf16(&units).map_err(|_| invalid("invalid filesystem path UTF-16"))?;
    let statistics = e
        .filesystem_statistics_for(&path)
        .ok_or_else(|| Error::MissingFilesystemStatistics(path.clone()))?;
    Ok(statistics.fragment_size.wrapping_mul(statistics.blocks))
}

const SLASH: u16 = b'/' as u16;
const FILE_SYSTEM: &str = "java/io/FileSystem";

#[derive(Clone, PartialEq)]
pub(super) struct Properties {
    java_home: String,
    user_dir: String,
    caches: [bool; 2],
}

impl std::fmt::Debug for Properties {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Properties")
            .field("caches", &self.caches)
            .finish_non_exhaustive()
    }
}

pub(super) fn bind_boot_properties(
    e: &mut Engine,
    plan: &crate::JavaPropertyPlan,
) -> Result<(), Error> {
    let dir = plan
        .get("user.dir")
        .ok_or_else(|| Error::DeviceProfile("missing user.dir".into()))?;
    let home = plan
        .get("java.home")
        .ok_or_else(|| Error::DeviceProfile("missing java.home".into()))?;
    let cache = plan.get("sun.io.useCanonCaches");
    let prefix = plan.get("sun.io.useCanonPrefixCache");
    if let Some(bound) = &e.java_methods.file_properties {
        if bound.user_dir != dir
            || bound.java_home != home
            || bound.caches != cache_flags(cache, prefix)
        {
            return Err(Error::DeviceProfile(
                "Java file and System properties disagree".into(),
            ));
        }
        return Ok(());
    }
    e.configure_java_file_properties(dir, Some(home), cache, prefix)
}

fn cache_flags(use_canon_caches: Option<&str>, use_canon_prefix_cache: Option<&str>) -> [bool; 2] {
    [use_canon_caches, use_canon_prefix_cache]
        .map(|v| v.is_some_and(|s| s.eq_ignore_ascii_case("true")))
}

impl Engine {
    /// Configure guest Java startup values before file system initialization.
    /// An absent `ANDROID_ART_ROOT` uses the Android 16 System.java fallback.
    /// user.dir must come from the guest, never the host process.
    pub fn configure_java_file_properties(
        &mut self,
        user_dir: &str,
        art_root: Option<&str>,
        use_canon_caches: Option<&str>,
        use_canon_prefix_cache: Option<&str>,
    ) -> Result<(), Error> {
        if self.java_methods.file_properties.is_some()
            || self.java_methods.classes[FILE_SYSTEM].state != State::Uninitialized
        {
            return Err(Error::DeviceProfile("file properties already bound".into()));
        }
        let java_home = art_root.unwrap_or("/apex/com.android.art");
        if [user_dir, java_home]
            .iter()
            .any(|s| !s.starts_with('/') || s.contains('\0'))
        {
            return Err(Error::DeviceProfile("invalid guest Java directory".into()));
        }
        let caches = cache_flags(use_canon_caches, use_canon_prefix_cache);
        self.java_methods.file_properties = Some(Properties {
            java_home: java_home.into(),
            user_dir: user_dir.into(),
            caches,
        });
        Ok(())
    }

    /// Inspect the two path values cached by jdk.internal.util.StaticProperty.
    pub fn java_file_directories(&self) -> Option<(&str, &str)> {
        self.java_methods
            .file_properties
            .as_ref()
            .map(|p| (p.java_home.as_str(), p.user_dir.as_str()))
    }
}

pub(super) fn initialize_flags(e: &mut Engine, name: &str) -> Result<(), Error> {
    if name != FILE_SYSTEM
        || e.java_methods.classes[name].state != State::Initializing(e.current_tid)
    {
        return Err(Error::JavaClassInitializationUnavailable(name.into()));
    }
    // FileSystem.java uses Boolean.parseBoolean on each property. Both
    // defaults are false, independently of the presence of path properties.
    let caches = e
        .java_methods
        .file_properties
        .as_ref()
        .map_or([false; 2], |p| p.caches);
    for (field, enabled) in ["useCanonCaches", "useCanonPrefixCache"]
        .into_iter()
        .zip(caches)
    {
        let target = MemberReference {
            owner: format!("L{name};"),
            name: field.into(),
            descriptor: "Z".into(),
        };
        fields::write(
            e,
            name,
            "<clinit>",
            &target,
            3,
            Operand::Word(u32::from(enabled)),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes::initialize_engine, values::Value};

    #[test]
    fn cache_flags_are_independent_and_use_boolean_parse_boolean() {
        for (values, expected) in [
            ([None, None], [false, false]),
            ([Some("True"), Some("1")], [true, false]),
            ([Some(" true"), Some("TRUE")], [false, true]),
        ] {
            let mut e = Engine::new().unwrap();
            if values != [None, None] {
                e.configure_java_file_properties("/guest", None, values[0], values[1])
                    .unwrap();
                assert_eq!(
                    e.java_file_directories(),
                    Some(("/apex/com.android.art", "/guest"))
                );
            }
            initialize_engine(&mut e, FILE_SYSTEM, 1).unwrap();
            let class = &e.java_methods.classes[FILE_SYSTEM];
            for (name, value) in ["useCanonCaches", "useCanonPrefixCache"]
                .into_iter()
                .zip(expected)
            {
                assert_eq!(
                    class.fields[&(name.into(), "Z".into())],
                    Value::Boolean(value)
                );
            }
            assert_eq!(
                class.fields[&("ACCESS_OK".into(), "I".into())],
                Value::Int(8)
            );
            assert_eq!(
                e.java_methods.classes["java/io/File"].state,
                State::Uninitialized
            );
            assert!(e
                .configure_java_file_properties("/other", None, None, None)
                .is_err());
        }
    }

    #[test]
    fn paths_are_explicit_and_invalid_input_never_binds_the_profile() {
        let mut e = Engine::new().unwrap();
        for invalid in ["", "relative", "/bad\0name"] {
            assert!(e
                .configure_java_file_properties(invalid, None, None, None)
                .is_err());
            assert!(e
                .configure_java_file_properties("/", Some(invalid), None, None)
                .is_err());
        }
        assert_eq!(e.java_file_directories(), None);
        e.configure_java_file_properties("/guest", Some("/runtime"), None, None)
            .unwrap();
        assert!(e
            .configure_java_file_properties("/other", None, None, None)
            .is_err());
        assert_eq!(e.java_file_directories(), Some(("/runtime", "/guest")));
    }
}
