//! Android 16, single-process, preferences for strings, booleans, ints, longs, floats and string sets. The VM performs
//! loading synchronously and maintains a shared view per package/file.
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

mod editor;
use super::bytecode::hash_set::snapshot as sets;
pub(super) const INTERFACE: &str = "android/content/SharedPreferences";
const IMPL: &str = "android/app/SharedPreferencesImpl";
const CONTEXT: &str = "android/app/ContextImpl";
const PACKAGE: &str = "android/app/LoadedApk";
pub(super) const OPEN: &str = "(Ljava/lang/String;I)Landroid/content/SharedPreferences;";
const GET: &str = "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";

const METHODS: &[(&str, &str)] = &[
    ("getString", GET),
    (
        "getStringSet",
        "(Ljava/lang/String;Ljava/util/Set;)Ljava/util/Set;",
    ),
    ("getBoolean", "(Ljava/lang/String;Z)Z"),
    ("getFloat", "(Ljava/lang/String;F)F"),
    ("getInt", "(Ljava/lang/String;I)I"),
    ("getLong", "(Ljava/lang/String;J)J"),
    ("edit", "()Landroid/content/SharedPreferences$Editor;"),
];

pub(super) fn interface(target: &MemberReference) -> Option<&'static str> {
    let (class, methods) = match target.owner.as_str() {
        "Landroid/content/SharedPreferences;" => (INTERFACE, METHODS),
        "Landroid/content/SharedPreferences$Editor;" => (editor::INTERFACE, editor::METHODS),
        _ => return None,
    };
    methods
        .contains(&(target.name.as_str(), target.descriptor.as_str()))
        .then_some(class)
}

#[derive(Clone, Copy, Debug)]
enum Preference<T, S = T> {
    StringSet(S),
    String(T),
    Boolean(bool),
    Int(i32),
    Long(i64),
    FloatBits(u32),
}
type Entries<T, S = T> = HashMap<Option<Vec<u16>>, Preference<T, S>>;

#[derive(Clone, Debug)]
struct Snapshot {
    path: String,
    values: Entries<u64>,
    memory: u64,
    disk: u64,
}

#[derive(Clone, Default, Debug)]
pub(super) struct Store {
    pub(super) unlocked: Option<bool>,
    cache: HashMap<(String, String), u64>,
    entries: HashMap<u64, Snapshot>,
    editors: HashMap<u64, editor::Editor>,
    pending: std::collections::VecDeque<editor::publish::Write>,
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

// SharedPreferences.java:287,306,362 and SharedPreferencesImpl.java:307–323,350–356.
pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let methods: &[_] = match owner {
        INTERFACE | IMPL => METHODS,
        editor::INTERFACE | editor::IMPL => editor::METHODS,
        _ => &[],
    };
    let access_flags = if matches!(owner, INTERFACE | editor::INTERFACE) {
        0x401
    } else {
        1
    };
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
    store.entries.insert(
        id,
        Snapshot {
            path: key.1.clone(),
            values: entries,
            memory: 0,
            disk: 0,
        },
    );
    store.cache.insert(key, id);
    Ok(id)
}

// SharedPreferencesImpl.java:153–182,198–222. Restore the last complete file.
fn load(e: &mut Engine, path: &str) -> Result<Entries<u64>, Error> {
    let backup = format!("{path}.bak");
    if snapshot(e, &backup)?.is_some() {
        // The VFS replaces a regular destination in the same rename.
        let root = e
            .writable_root(path.as_bytes())
            .ok_or_else(|| unsupported("read-only backup recovery"))?;
        root.rename(backup.as_bytes(), path.as_bytes())
            .map_err(|_| unsupported("backup recovery failed"))?;
    }
    let Some(bytes) = snapshot(e, path)? else {
        return Ok(Entries::new());
    };
    let mut entries = Entries::new();
    for (key, value) in parse(&bytes)? {
        let entry = match value {
            Preference::String(s) => Preference::String(e.new_string(&s)?),
            Preference::StringSet(values) => {
                let ids = values
                    .iter()
                    .map(|value| e.new_string(value))
                    .collect::<Result<Vec<_>, _>>()?;
                Preference::StringSet(sets::copy_strings(e, ids)?)
            }
            Preference::Boolean(v) => Preference::Boolean(v),
            Preference::Int(v) => Preference::Int(v),
            Preference::Long(v) => Preference::Long(v),
            Preference::FloatBits(bits) => Preference::FloatBits(bits),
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
fn parse(bytes: &[u8]) -> Result<Entries<String, Vec<String>>, Error> {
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
            || (!child.has_tag_name("set") && child.children().any(|n| n.is_element()))
        {
            return Err(unsupported("invalid XML value"));
        }
        let name = child.attribute("name").map(|s| s.encode_utf16().collect());
        let value = match child.tag_name().name() {
            "set" => Preference::StringSet(parse_set(child)?),
            "string" => Preference::String(
                child
                    .children()
                    .filter(roxmltree::Node::is_text)
                    .filter_map(|n| n.text())
                    .collect(),
            ),
            // XmlUtils.java:213–220,1676–1677.
            "float" if !child.children().any(|n| n.is_text()) => {
                let text = child
                    .attribute("value")
                    .ok_or_else(|| unsupported("missing XML float value"))?;
                Preference::FloatBits(parse_float(text)?)
            }
            // XmlUtils.java:191–198,1674–1675. Long.parseLong(value, 10).
            "long" if !child.children().any(|n| n.is_text()) => {
                let text = child
                    .attribute("value")
                    .ok_or_else(|| unsupported("missing XML long value"))?;
                let units: Vec<_> = text.encode_utf16().collect();
                let value = super::boxed::integer_parse::parse_long(&units, 10)
                    .ok_or_else(|| unsupported("invalid XML long"))?;
                Preference::Long(value)
            }
            // XmlUtils.java:169–176,1647–1673. Integer.parseInt(value, 10).
            "int" if !child.children().any(|n| n.is_text()) => {
                let text = child
                    .attribute("value")
                    .ok_or_else(|| unsupported("missing XML int value"))?;
                let units: Vec<_> = text.encode_utf16().collect();
                let value = super::boxed::integer_parse::parse(&units, 10)
                    .ok_or_else(|| unsupported("invalid XML int"))?;
                Preference::Int(value)
            }
            // XmlUtils.java:235–246,1647–1665,1680–1681. No text, even whitespace.
            "boolean" if !child.children().any(|n| n.is_text()) => {
                let value = match child.attribute("value") {
                    Some(v) if v.eq_ignore_ascii_case("true") => true,
                    Some(v) if v.eq_ignore_ascii_case("false") => false,
                    _ => return Err(unsupported("invalid XML boolean")),
                };
                Preference::Boolean(value)
            }
            _ => {
                return Err(unsupported(
                    "expected string, string set, int, long, float or boolean XML value",
                ))
            }
        };
        values.insert(name, value);
    }
    Ok(values)
}

// Float.java:557–558 and FloatingDecimal.java:1838–2040. Parse directly
// to binary32 to avoid double rounding. Restrict special spellings to Java's.
fn parse_float(input: &str) -> Result<u32, Error> {
    let text = input.trim_matches(|ch: char| ch <= ' ');
    match text {
        "NaN" | "+NaN" | "-NaN" => return Ok(0x7fc0_0000),
        "Infinity" | "+Infinity" => return Ok(f32::INFINITY.to_bits()),
        "-Infinity" => return Ok(f32::NEG_INFINITY.to_bits()),
        _ => {}
    }
    let unsigned = text.strip_prefix(['+', '-']).unwrap_or(text);
    if unsigned.starts_with("0x") || unsigned.starts_with("0X") {
        return Err(unsupported("hexadecimal XML float"));
    }
    let number = text.strip_suffix(['d', 'D', 'f', 'F']).unwrap_or(text);
    if !number
        .bytes()
        .all(|ch| matches!(ch, b'0'..=b'9' | b'.' | b'+' | b'-' | b'e' | b'E'))
    {
        return Err(unsupported("invalid XML float"));
    }
    number
        .parse::<f32>()
        .map(f32::to_bits)
        .map_err(|_| unsupported("invalid XML float"))
}

// XmlUtils.java:1201–1226,1633–1638. Nested names are ignored.
fn parse_set(node: roxmltree::Node<'_, '_>) -> Result<Vec<String>, Error> {
    let mut values = Vec::new();
    for child in node.children() {
        if child.is_comment()
            || child.is_text() && child.text().unwrap_or_default().trim().is_empty()
        {
            continue;
        }
        if !child.has_tag_name("string")
            || child.tag_name().namespace().is_some()
            || child.children().any(|n| n.is_element())
        {
            return Err(unsupported("non-string XML set member"));
        }
        values.push(
            child
                .children()
                .filter(roxmltree::Node::is_text)
                .filter_map(|n| n.text())
                .collect(),
        );
    }
    Ok(values)
}

fn loaded(e: &Engine, id: u64) -> Result<&Snapshot, Error> {
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == IMPL && v.construction == Construction::Complete)
    {
        return Err(unsupported("invalid preference receiver"));
    }
    e.java_methods
        .preferences
        .entries
        .get(&id)
        .ok_or_else(|| unsupported("missing loaded map"))
}

fn key(e: &Engine, reg: &Register) -> Result<Option<Vec<u16>>, Error> {
    match reference(reg)? {
        0 => Ok(None),
        v => Ok(Some(strings::contents(e, v)?.to_vec())),
    }
}

pub(super) fn contains(e: &Engine, store: u64, name: u64) -> Result<bool, Error> {
    Ok(loaded(e, store)?
        .values
        .contains_key(&key(e, &Register::Reference(name))?))
}

fn wide(lo: u32, hi: u32) -> u64 {
    u64::from(lo) | (u64::from(hi) << 32)
}

pub(super) fn invoke(
    e: &mut Engine,
    id: u64,
    method: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    match method {
        "edit" if args.is_empty() => return editor::create(e, id),
        "getString" | "getBoolean" | "getStringSet" | "getInt" | "getFloat" | "getLong" => {}
        _ => return editor::stage(e, id, method, args),
    }
    let [name, default @ ..] = args else {
        return Err(Error::InvalidJavaMethod("expected key and default".into()));
    };
    let entry = loaded(e, id)?.values.get(&key(e, name)?).copied();
    // SharedPreferencesImpl.java:309–354. Only a missing key uses the
    // caller's default. The cast is to the getter's boxed reference type.
    let (expected, actual) = match (method, default) {
        ("getStringSet", [default]) => {
            let default = reference(default)?;
            if !super::assignability::reference(e, default, "Ljava/util/Set;")? {
                return Err(Error::InvalidJavaMethod("expected a Set default".into()));
            }
            match entry {
                None => return Ok(Returned::Reference(default)),
                Some(Preference::StringSet(v)) => return Ok(Returned::Reference(v)),
                Some(other) => ("java.util.Set", other),
            }
        }
        ("getString", [default]) => {
            let default = reference(default)?;
            if default != 0 {
                strings::contents(e, default)?;
            }
            match entry {
                None => return Ok(Returned::Reference(default)),
                Some(Preference::String(v)) => return Ok(Returned::Reference(v)),
                Some(other) => ("java.lang.String", other),
            }
        }
        ("getBoolean", [Register::Word(default @ 0..=1)]) => match entry {
            None => return Ok(Returned::Word(*default)),
            Some(Preference::Boolean(v)) => return Ok(Returned::Word(u32::from(v))),
            Some(other) => ("java.lang.Boolean", other),
        },
        ("getFloat", [Register::Word(default)]) => match entry {
            None => return Ok(Returned::Word(*default)),
            Some(Preference::FloatBits(bits)) => return Ok(Returned::Word(bits)),
            Some(other) => ("java.lang.Float", other),
        },
        ("getLong", [Register::Word(lo), Register::Word(hi)]) => match entry {
            None => return Ok(Returned::Wide(wide(*lo, *hi))),
            Some(Preference::Long(v)) => return Ok(Returned::Wide(v as u64)),
            Some(other) => ("java.lang.Long", other),
        },
        ("getInt", [Register::Word(default)]) => match entry {
            None => return Ok(Returned::Word(*default)),
            Some(Preference::Int(v)) => return Ok(Returned::Word(v as u32)),
            Some(other) => ("java.lang.Integer", other),
        },
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid preferences method or default".into(),
            ))
        }
    };
    let source = match actual {
        Preference::StringSet(_) => "java.util.HashSet",
        Preference::String(_) => "java.lang.String",
        Preference::Boolean(_) => "java.lang.Boolean",
        Preference::Int(_) => "java.lang.Integer",
        Preference::Long(_) => "java.lang.Long",
        Preference::FloatBits(_) => "java.lang.Float",
    };
    // ART runtime/common_throws.cc:164–168 formats source before destination.
    Err(Error::UncaughtJavaException {
        object: throwable::construct_native(
            e,
            "java/lang/ClassCastException",
            throwable::Message::Text(&format!("{source} cannot be cast to {expected}")),
        )?,
    })
}

#[cfg(test)]
mod tests;
