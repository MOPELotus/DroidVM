//! Android 16, single-process, read-only string and boolean preferences. The VM performs
//! loading synchronously and retains an immutable snapshot per package/file.
use super::{
    bytecode::{Register, Returned},
    constructors::{class_value::construct, throwable},
    fields::{self, Operand},
    file,
    instances::Construction,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
use std::collections::HashMap;

pub(super) const INTERFACE: &str = "android/content/SharedPreferences";
const IMPL: &str = "android/app/SharedPreferencesImpl";
const CONTEXT: &str = "android/app/ContextImpl";
const PACKAGE: &str = "android/app/LoadedApk";
pub(super) const OPEN: &str = "(Ljava/lang/String;I)Landroid/content/SharedPreferences;";
const GET: &str = "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";

pub(super) const METHODS: [(&str, &str); 2] =
    [("getString", GET), ("getBoolean", "(Ljava/lang/String;Z)Z")];

#[derive(Clone, Copy, Debug)]
enum Preference<T> {
    String(T),
    Boolean(bool),
}
type Entries<T> = HashMap<Option<Vec<u16>>, Preference<T>>;

#[derive(Clone, Default, Debug)]
pub(super) struct Store {
    unlocked: Option<bool>,
    cache: HashMap<(String, String), u64>,
    entries: HashMap<u64, Entries<u64>>,
}

impl Engine {
    /// Supply the guest user's unlocking-or-unlocked state for credential storage.
    pub fn configure_guest_user_unlocking_or_unlocked(&mut self, value: bool) -> Result<(), Error> {
        let state = &mut self.java_methods.preferences.unlocked;
        if state.is_some() {
            return Err(Error::DeviceProfile(
                "guest user unlock state already set".into(),
            ));
        }
        *state = Some(value);
        Ok(())
    }
}

// SharedPreferences.java:287,362 and SharedPreferencesImpl.java:307–313,350–356.
pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let methods: &[_] = match owner {
        INTERFACE | IMPL => &METHODS,
        _ => &[],
    };
    let access_flags = if owner == INTERFACE { 0x401 } else { 1 };
    methods.iter().map(move |&(name, descriptor)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags,
        code: None,
    })
}

fn unsupported(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(format!("SharedPreferences: {reason}"))
}

fn reference(reg: &Register) -> Result<u64, Error> {
    match reg {
        Register::Reference(id) => Ok(*id),
        Register::Word(0) => Ok(0),
        _ => Err(Error::InvalidJavaMethod("expected string argument".into())),
    }
}

fn text(e: &Engine, id: u64) -> Result<String, Error> {
    String::from_utf16(&strings::contents(e, id)?)
        .map_err(|_| unsupported("unpaired path surrogate"))
}

fn field(e: &mut Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let target = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: ty.into(),
    };
    let kind = if ty == "I" { 0 } else { 2 };
    match fields::read_instance(e, owner, &target, kind, id)? {
        Operand::Word(v) if kind == 0 => Ok(u64::from(v)),
        Operand::Reference(v) if kind == 2 => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

// ContextImpl.java:613–647,3144–3146,3335–3354. Only the regular app user's
// own data directories are in scope; credential storage requires an explicit state.
fn directory(e: &mut Engine, context: u64, pkg: u64) -> Result<String, Error> {
    let flags = field(e, context, CONTEXT, "mFlags", "I")?;
    let info = field(
        e,
        pkg,
        PACKAGE,
        "mApplicationInfo",
        "Landroid/content/pm/ApplicationInfo;",
    )?;
    let sdk = field(
        e,
        info,
        "android/content/pm/ApplicationInfo",
        "targetSdkVersion",
        "I",
    )?;
    if sdk < 11 {
        return Err(unsupported("legacy reload policy"));
    }
    let key = if flags & 0x10 != 0 {
        if sdk >= 26
            && !e
                .java_methods
                .preferences
                .unlocked
                .ok_or_else(|| unsupported("missing guest user unlock state"))?
        {
            let user = e
                .application_user_id()
                .ok_or_else(|| unsupported("missing guest user"))?;
            let message = e.new_string(&format!("SharedPreferences in credential encrypted storage are not available until after user (id {user}) is unlocked"))?;
            return Err(Error::UncaughtJavaException {
                object: throwable::from_reference(e, throwable::ILLEGAL_STATE, message)?,
            });
        }
        "mCredentialProtectedDataDirFile"
    } else if flags & 8 != 0 {
        "mDeviceProtectedDataDirFile"
    } else {
        "mDataDirFile"
    };
    let dir = field(e, pkg, PACKAGE, key, "Ljava/io/File;")?;
    let path = text(e, file::path(e, dir)?)?;
    if !path.starts_with('/')
        || path.contains('\0')
        || path.split('/').any(|p| matches!(p, "." | ".."))
    {
        return Err(unsupported("invalid data directory"));
    }
    Ok(path)
}

// ContextImpl.java:587–610,650–664,760–768,989–991,3764–3774.
pub(super) fn open(
    e: &mut Engine,
    context: u64,
    pkg: u64,
    args: &[Register],
) -> Result<u64, Error> {
    let [name, Register::Word(0)] = args else {
        return Err(unsupported("expected MODE_PRIVATE"));
    };
    let name = match reference(name)? {
        0 => "null".into(),
        id => text(e, id)?,
    };
    if name.contains('/') {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(
                e,
                &format!("File {name}.xml contains a path separator"),
            )?,
        });
    }
    if name.contains('\0') || name.len() + 8 > 255 {
        return Err(unsupported("invalid preference file name"));
    }
    let dir = directory(e, context, pkg)?;
    let package = field(e, pkg, PACKAGE, "mPackageName", "Ljava/lang/String;")?;
    let key = (text(e, package)?, format!("{dir}/shared_prefs/{name}.xml"));
    if let Some(id) = e.java_methods.preferences.cache.get(&key) {
        return Ok(*id);
    }
    let entries = load(e, &key.1)?;
    let id = construct(e, &[IMPL], |_, _, _| Ok(()))?;
    let store = &mut e.java_methods.preferences;
    store.entries.insert(id, entries);
    store.cache.insert(key, id);
    Ok(id)
}

// SharedPreferencesImpl.java:153–182,198–222. Refuse to consume stale
// primary data when recovery would need a guest rename.
fn load(e: &mut Engine, path: &str) -> Result<Entries<u64>, Error> {
    if snapshot(e, &format!("{path}.bak"))?.is_some() {
        return Err(unsupported("pending backup recovery"));
    }
    let Some(bytes) = snapshot(e, path)? else {
        return Ok(Entries::new());
    };
    let mut entries = Entries::new();
    for (key, value) in parse(&bytes)? {
        let entry = match value {
            Preference::String(s) => Preference::String(e.new_string(&s)?),
            Preference::Boolean(v) => Preference::Boolean(v),
        };
        entries.insert(key, entry);
    }
    Ok(entries)
}

fn snapshot(e: &Engine, path: &str) -> Result<Option<std::sync::Arc<[u8]>>, Error> {
    use droidvm_fs::Mounted;
    let bytes = path.as_bytes();
    if bytes.len() >= 4096 {
        return Err(unsupported("path too long"));
    }
    if e.absent_paths
        .iter()
        .any(|absent| absent.as_slice() == bytes)
    {
        return Ok(None);
    }
    if let Some(root) = e.writable_root(bytes) {
        if root.is_directory(bytes) {
            return Err(unsupported("directory in place of file"));
        }
        return Ok(root.read(bytes).map(Into::into));
    }
    match e.mounts.lookup(bytes) {
        Some(Ok(Mounted::File(data))) => Ok(Some(data)),
        Some(Ok(Mounted::Lazy(source))) => source
            .read()
            .map(Some)
            .map_err(|_| unsupported("guest file read failed")),
        Some(Err(2)) => Ok(None),
        Some(_) => Err(unsupported("unreadable guest file")),
        None => Err(unsupported(&format!("unmodeled guest path {path}"))),
    }
}

// XmlUtils.java:967–972,1053–1066,1554–1585. A missing name is a null key.
// Treat unsupported encodings and value types as gaps, never as missing keys.
fn parse(bytes: &[u8]) -> Result<Entries<String>, Error> {
    let input = std::str::from_utf8(bytes).map_err(|_| unsupported("non-UTF8 XML"))?;
    let document =
        roxmltree::Document::parse(input).map_err(|_| unsupported("invalid preferences XML"))?;
    let root = document.root_element();
    if !root.has_tag_name("map") || root.tag_name().namespace().is_some() {
        return Err(unsupported("expected XML map"));
    }
    let mut values = HashMap::new();
    for child in root.children() {
        if child.is_comment()
            || child.is_text() && child.text().unwrap_or_default().trim().is_empty()
        {
            continue;
        }
        if !child.is_element()
            || child.tag_name().namespace().is_some()
            || child.children().any(|n| n.is_element())
        {
            return Err(unsupported("invalid XML value"));
        }
        let name = child.attribute("name").map(|s| s.encode_utf16().collect());
        let value = match child.tag_name().name() {
            "string" => Preference::String(
                child
                    .children()
                    .filter(roxmltree::Node::is_text)
                    .filter_map(|n| n.text())
                    .collect(),
            ),
            // XmlUtils.java:235–246,1647–1665,1680–1681. No text, even whitespace.
            "boolean" if !child.children().any(|n| n.is_text()) => {
                let value = match child.attribute("value") {
                    Some(v) if v.eq_ignore_ascii_case("true") => true,
                    Some(v) if v.eq_ignore_ascii_case("false") => false,
                    _ => return Err(unsupported("invalid XML boolean")),
                };
                Preference::Boolean(value)
            }
            _ => return Err(unsupported("expected string or boolean XML value")),
        };
        values.insert(name, value);
    }
    Ok(values)
}

fn lookup(e: &Engine, id: u64, key: &Register) -> Result<Option<Preference<u64>>, Error> {
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == IMPL && v.construction == Construction::Complete)
    {
        return Err(unsupported("invalid preference receiver"));
    }
    let key = match reference(key)? {
        0 => None,
        v => Some(strings::contents(e, v)?.to_vec()),
    };
    let entries = e
        .java_methods
        .preferences
        .entries
        .get(&id)
        .ok_or_else(|| unsupported("missing loaded map"))?;
    Ok(entries.get(&key).copied())
}

pub(super) fn invoke(
    e: &mut Engine,
    id: u64,
    method: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    let [key, default] = args else {
        return Err(Error::InvalidJavaMethod("expected key and default".into()));
    };
    let entry = lookup(e, id, key)?;
    let message = match (method, default) {
        ("getString", default) => {
            let default = reference(default)?;
            if default != 0 {
                strings::contents(e, default)?;
            }
            match entry {
                None => return Ok(Returned::Reference(default)),
                Some(Preference::String(v)) => return Ok(Returned::Reference(v)),
                Some(Preference::Boolean(_)) => {
                    "java.lang.Boolean cannot be cast to java.lang.String"
                }
            }
        }
        ("getBoolean", Register::Word(default @ 0..=1)) => match entry {
            None => return Ok(Returned::Word(*default)),
            Some(Preference::Boolean(v)) => return Ok(Returned::Word(u32::from(v))),
            Some(Preference::String(_)) => "java.lang.String cannot be cast to java.lang.Boolean",
        },
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid preferences method or default".into(),
            ))
        }
    };
    // ART runtime/common_throws.cc:164–168 formats source before destination.
    Err(Error::UncaughtJavaException {
        object: throwable::construct_native(
            e,
            "java/lang/ClassCastException",
            throwable::Message::Text(message),
        )?,
    })
}

#[cfg(test)]
mod tests;
