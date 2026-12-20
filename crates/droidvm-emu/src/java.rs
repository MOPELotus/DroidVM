//! Method descriptor validation and lookup metadata; undeclared methods fail closed.
use crate::{Engine, Error};
mod access_controller;
#[cfg(test)]
mod access_controller_tests;
mod application;
pub use application::{ApplicationContextInputs, ApplicationDirectories};
mod archive;
mod array_list;
mod arrays;
mod asset_tables;
mod assignability;
mod atomic;
mod bootstrap;
pub use bootstrap::activity_manager::processes::RunningAppProcess;
pub use bootstrap::ipc_cache::IpcCacheFlags;
pub(crate) use bootstrap::providers::SecurityState;
pub use bootstrap::sqlite_debug::SqliteDebugFlags;
mod dex_file;
mod dex_path;
mod json_array;
mod sparse_strings;
pub(crate) use bootstrap::log::MainLog;
mod boxed;
mod builder;
mod bytecode;
mod file;
mod file_descriptor;
mod map_lookup;
mod system_methods;
pub use bytecode::dex_static_field_accesses;
pub(crate) use bytecode::jni_new::call as new_object;
pub(crate) use bytecode::jni_static::call as call_static;
pub(crate) use bytecode::jni_virtual::call as call_virtual;
pub(crate) use bytecode::message_dispatch::dispatch_message;
pub(crate) use bytecode::thread_run::run_thread;
pub(crate) mod class_queries;
mod classes;
mod constructors;
use constructors::thread_peer;
pub(crate) use constructors::throwable::describe_uncaught;
pub(crate) use constructors::throwable::sqlite_exception;
pub(crate) use thread_peer::PendingPeer;
mod thread_attach;
pub(crate) use thread_attach::{attach_group, attach_peer, terminate_peer, Attachment};
#[cfg(test)]
mod attach_class_tests;
#[cfg(test)]
mod attach_lock_tests;
#[cfg(test)]
mod detach_lock_tests;
#[cfg(test)]
mod multi_attach_tests;
mod thread_current;
#[cfg(test)]
mod thread_current_tests;
mod thread_group;
#[cfg(test)]
mod thread_interrupt_tests;
#[cfg(test)]
mod thread_join_tests;
mod thread_local;
#[cfg(test)]
mod thread_peer_tests;
mod thread_start;
#[cfg(test)]
mod thread_uncaught_tests;

pub(crate) fn create_main_peer(e: &mut Engine, native: u64) -> Result<(u64, u64), Error> {
    let group = thread_group::main_group(e)?;
    let (_, priority) = crate::palette::query(e, e.current_tid)?;
    let peer = thread_peer::create_named(
        e,
        native,
        group,
        Some(&"main".encode_utf16().collect::<Vec<_>>()),
        priority,
        false,
    )?;
    Ok((peer.object, peer.name))
}
pub(crate) use constructors::throwable::{describe_exception, throw_new, BoundsException};
mod field_ids;
mod field_lookup;
mod fields;
pub(crate) use field_ids::{access::call as access_field, lookup as lookup_field};
mod instances;
pub(crate) fn pending_exception_class(engine: &Engine) -> Option<&str> {
    let id = crate::jni::pending(engine)?;
    Some(&engine.java_instances.values.get(&id)?.class)
}

#[cfg(test)]
pub(crate) fn test_thread_lock(e: &Engine, peer: u64) -> u64 {
    let key = (
        "java/lang/Thread".into(),
        "lock".into(),
        "Ljava/lang/Object;".into(),
    );
    let values::Value::Reference(lock) = e.java_instances.values[&peer].fields[&key] else {
        panic!("expected private Thread.lock")
    };
    assert_ne!(lock, 0);
    lock
}

#[cfg(test)]
pub(crate) fn test_main_group(e: &mut Engine) -> u64 {
    // The VM owns this bootstrap field. Applications cannot fetch it as a public JNI field.
    let owner = "java/lang/ThreadGroup";
    classes::initialize_engine(e, owner, e.current_tid).unwrap();
    let key = ("mainThreadGroup".into(), "Ljava/lang/ThreadGroup;".into());
    let values::Value::Reference(group) = e.java_methods.classes[owner].fields[&key] else {
        panic!("expected main thread group")
    };
    group
}

pub(crate) fn is_thread_group(engine: &mut Engine, object: u64) -> Result<bool, Error> {
    if !engine
        .java_instances
        .values
        .get(&object)
        .is_some_and(|i| i.construction == instances::Construction::Complete)
    {
        return Ok(false);
    }
    assignability::reference(engine, object, "Ljava/lang/ThreadGroup;")
}

pub(crate) fn is_throwable(engine: &mut Engine, object: u64) -> Result<bool, Error> {
    if !engine
        .java_instances
        .values
        .get(&object)
        .is_some_and(|i| i.construction == instances::Construction::Complete)
    {
        return Ok(false);
    }
    assignability::reference(engine, object, "Ljava/lang/Throwable;")
}
pub(crate) fn is_reference_or_null(engine: &Engine, handle: u64) -> bool {
    handle == 0
        || arrays::descriptor(engine, handle).is_some()
        || engine.java_instances.values.contains_key(&handle)
        || crate::strings::is_string(engine, handle)
        || types::is_mirror(engine, handle)
}
mod host_callbacks;
mod linking;
mod lookup_text;
mod method_ids;
pub(crate) mod monitor;
#[cfg(test)]
mod monitor_method_tests;
#[cfg(test)]
mod monitor_tests;
pub use host_callbacks::HostCallbackResult;
mod native_call;
pub use native_call::{NativeArgument, NativeReturn};
mod native_methods;
mod object_equals;
mod preferences;
pub(crate) mod registration;
pub(crate) use arrays::{
    copy_region as array_region, elements_call as array_elements, length as array_length,
    new_primitive as new_primitive_array, object_array, Store as Arrays,
};
pub(crate) fn object_class(engine: &mut Engine, object: u64) -> Result<u64, Error> {
    if let Some(descriptor) = arrays::descriptor(engine, object) {
        let descriptor = descriptor.to_owned();
        return engine.intern_class(&descriptor);
    }
    if crate::strings::is_string(engine, object) {
        return engine.intern_class("java/lang/String");
    }
    if types::is_mirror(engine, object) {
        return engine.intern_class("java/lang/Class");
    }
    instances::object_class(engine, object)
}
pub(crate) use instances::Store as Instances;
mod source;
mod string_factories;
mod system_clock;
mod types;
pub(crate) use types::mirror_name;
mod values;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet},
    io::Read,
    path::Path,
    sync::Arc,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Key {
    class: String,
    name: String,
    descriptor: String,
    is_static: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Methods {
    ids: HashMap<Key, u64>,
    bindings: HashMap<Key, u64>,
    field_ids: HashMap<Arc<field_ids::Key>, u64>,
    field_keys: Vec<Arc<field_ids::Key>>,
    reflected_fields: HashMap<u64, field_ids::Key>,
    field_handles: HashMap<u64, field_lookup::Resolved>,
    classes: HashMap<String, classes::RuntimeClass>,
    pub(super) source_apk: Option<String>,
    pub(super) app_prefix: Option<String>,
    primitive_classes: HashMap<u8, u64>,
    class_names: HashMap<u64, u64>,
    identity_hashes: HashMap<u64, u32>,
    date_time_plans: HashMap<u64, bootstrap::date_time::Plan>,
    next_hash: Option<u32>,
    registered_native_bytes: u64,
    malloc_allocation_count: i32,
    binder_holders: bootstrap::binder_holder::Holders,
    local_activity: Option<bootstrap::local_activity::Service>,
    patterns: bootstrap::regex_pattern::Store,
    paints: bootstrap::native_paint::Store,
    windows: bootstrap::cursor_window::Store,
    minikin_locales: HashMap<&'static str, u32>,
    string_factories: HashMap<u64, string_factories::BoundMapping>,
    archive: Option<Arc<archive::Archive>>,
    dex_files: dex_file::Store,
    asset_tables: asset_tables::Store,
    preferences: preferences::Store,
    file_properties: Option<file::Properties>,
    primary_storage: Option<(i32, String)>,
    ipc_cache_flags: Option<IpcCacheFlags>,
    debug_store_enabled: Option<bool>,
    perfetto: Option<bootstrap::perfetto::Tracing>,
    concurrent_open_helper: Option<bool>,
    sqlite_wal_setting: Option<u64>,
    use_round_icon: Option<bool>,
    set_iteration: bytecode::hash_set::Iterations,
    decoders: HashMap<u64, bootstrap::readers::Decoder>,
    initialization_depth: usize,
    execution_depth: usize,
    execution_steps: usize,
    frames: Vec<(Key, usize)>,
    #[cfg(test)]
    failed_frames: Vec<(Key, usize)>,
    trace_ids: HashMap<Key, u64>,
}

impl Methods {
    // Stable, opaque VM identity shared by stack traces and reflection.
    fn method_identity(&mut self, key: Key) -> u64 {
        let next = self.trace_ids.len() as u64 + 1;
        *self.trace_ids.entry(key).or_insert(next)
    }
    #[cfg(test)]
    pub(crate) fn set_test_execution_depth(&mut self, depth: usize) {
        self.execution_depth = depth;
    }

    // Host-side DEX frames and class initialization continuations are not
    // part of Unicorn's saved CPU context. Do not run another guest thread
    // on top of a suspended managed caller or unwind its monitors there.
    pub(crate) fn check_thread_switch(&self) -> Result<(), Error> {
        if self.execution_depth != 0 || self.initialization_depth != 0 || !self.frames.is_empty() {
            return Err(Error::JavaLinkingUnavailable(
                "thread switch with active managed continuation".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn bind_application(&mut self, prefix: String) -> Result<(), Error> {
        let archive = self
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?;
        self.app_prefix = archive.application_loader(&prefix)?.then_some(prefix);
        Ok(())
    }

    pub(crate) fn ndk_compat(&self) -> Result<Option<Vec<u8>>, Error> {
        self.archive
            .as_ref()
            .map(|archive| archive.ndk_compat())
            .transpose()
    }

    pub(crate) fn verify_library(&self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        if let Some(archive) = &self.archive {
            archive.verified_library(name, bytes)?;
        }
        Ok(())
    }
}

impl Default for Methods {
    fn default() -> Self {
        Self {
            ids: HashMap::new(),
            bindings: HashMap::new(),
            reflected_fields: HashMap::new(),
            field_ids: HashMap::new(),
            field_keys: Vec::new(),
            field_handles: HashMap::new(),
            classes: bootstrap::initial_classes(),
            source_apk: None,
            app_prefix: None,
            primitive_classes: HashMap::new(),
            class_names: HashMap::new(),
            identity_hashes: HashMap::new(),
            date_time_plans: HashMap::new(),
            next_hash: None,
            registered_native_bytes: 0,
            malloc_allocation_count: 0,
            binder_holders: bootstrap::binder_holder::Holders::default(),
            local_activity: None,
            patterns: bootstrap::regex_pattern::Store::default(),
            paints: bootstrap::native_paint::Store::default(),
            windows: bootstrap::cursor_window::Store::default(),
            minikin_locales: HashMap::new(),
            string_factories: HashMap::new(),
            archive: None,
            dex_files: dex_file::Store::default(),
            asset_tables: asset_tables::Store::default(),
            preferences: preferences::Store::default(),
            file_properties: None,
            primary_storage: None,
            ipc_cache_flags: None,
            debug_store_enabled: None,
            perfetto: None,
            concurrent_open_helper: None,
            sqlite_wal_setting: None,
            use_round_icon: None,
            set_iteration: bytecode::hash_set::Iterations::default(),
            decoders: HashMap::new(),
            initialization_depth: 0,
            execution_depth: 0,
            execution_steps: 0,
            frames: Vec::new(),
            #[cfg(test)]
            failed_frames: Vec::new(),
            trace_ids: HashMap::new(),
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Contract {
    schema: u32,
    coverage: String,
    apk_sha256: String,
    dex: String,
    dex_sha256: String,
    classes: Vec<ClassDeclaration>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ClassDeclaration {
    name: String,
    methods: Vec<MethodDeclaration>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct MethodDeclaration {
    name: String,
    descriptor: String,
    access_flags: u32,
    is_static: bool,
    has_code: bool,
}

fn digest(mut reader: impl Read) -> Result<String, Error> {
    let mut hash = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        let size = reader.read(&mut buffer)?;
        if size == 0 {
            break;
        }
        hash.update(&buffer[..size]);
    }
    Ok(format!("{:x}", hash.finalize()))
}

pub fn load_contract(engine: &mut Engine, path: &Path, apk: &Path) -> Result<(), Error> {
    let bytes = std::fs::read(path)?;
    let contract: Contract =
        serde_json::from_slice(&bytes).map_err(|e| Error::InvalidJavaMethod(e.to_string()))?;
    if contract.schema != 1
        || contract.coverage.is_empty()
        || !contract.dex.starts_with("classes")
        || Path::new(&contract.dex)
            .extension()
            .is_none_or(|extension| extension != "dex")
        || contract.dex.contains(['/', '\\'])
    {
        return Err(Error::InvalidJavaMethod(
            "invalid declaration contract".into(),
        ));
    }
    let archive = Arc::new(archive::Archive::open(apk, &contract.apk_sha256)?);
    let source = archive.source(&contract.dex)?;
    if source.sha256 != contract.dex_sha256 {
        return Err(Error::InvalidJavaMethod(
            "declaration DEX hash mismatch".into(),
        ));
    }
    let definitions = verify_declarations(&contract, &source.dex()?)?;
    // Pinned declarations must agree with lazy lookup. A verified DEX digest
    // alone cannot rule out an earlier definition in the same APK.
    for definition in &definitions {
        let Some((_, first)) = archive.find_class(&definition.name)? else {
            return Err(Error::InvalidJavaMethod(
                "declaration missing from APK class path".into(),
            ));
        };
        if !first.same_file(&source) {
            return Err(Error::InvalidJavaMethod(format!(
                "{} is shadowed by {} before {}",
                definition.name, first.entry, source.entry
            )));
        }
    }
    install_definitions(engine, contract, definitions, Some(source))?;
    engine.java_methods.archive.get_or_insert(archive);
    Ok(())
}

fn verify_declarations(
    contract: &Contract,
    dex: &droidvm_apk::dex::Dex<'_>,
) -> Result<Vec<droidvm_apk::dex::Class>, Error> {
    let mut definitions = Vec::new();
    for class in &contract.classes {
        if bootstrap::owns(&class.name) {
            return Err(Error::InvalidJavaMethod(
                "APK cannot define an owned bootstrap class".into(),
            ));
        }
        let actual = dex
            .class(&format!("L{};", class.name))
            .map_err(|e| Error::InvalidJavaMethod(e.to_string()))?
            .ok_or_else(|| {
                Error::InvalidJavaMethod(format!("class absent from DEX: {}", class.name))
            })?;
        for method in &class.methods {
            let found = actual
                .methods
                .iter()
                .find(|candidate| {
                    candidate.name == method.name && candidate.descriptor == method.descriptor
                })
                .ok_or_else(|| {
                    Error::InvalidJavaMethod(format!(
                        "method absent from DEX: {}->{}{}",
                        class.name, method.name, method.descriptor
                    ))
                })?;
            if method.access_flags != found.access_flags
                || method.is_static != (found.access_flags & 8 != 0)
                || method.has_code != found.code.is_some()
            {
                return Err(Error::InvalidJavaMethod(
                    "method declaration differs from DEX".into(),
                ));
            }
        }
        definitions.push(actual);
    }
    Ok(definitions)
}

#[cfg(test)]
fn install(engine: &mut Engine, contract: Contract) -> Result<(), Error> {
    install_definitions(engine, contract, Vec::new(), None)
}

fn install_definitions(
    engine: &mut Engine,
    contract: Contract,
    definitions: Vec<droidvm_apk::dex::Class>,
    source: Option<Arc<source::Source>>,
) -> Result<(), Error> {
    if source
        .as_ref()
        .is_some_and(|source| source.entry != contract.dex || source.sha256 != contract.dex_sha256)
    {
        return Err(Error::InvalidJavaMethod(
            "definition DEX source differs from contract".into(),
        ));
    }
    dex_file::check_lookup(engine)?;
    let mut pending = engine.java_methods.clone();
    if pending
        .source_apk
        .as_ref()
        .is_some_and(|hash| *hash != contract.apk_sha256)
    {
        return Err(Error::InvalidJavaMethod(
            "Java APK source changed; create a new Engine".into(),
        ));
    }
    pending.source_apk = Some(contract.apk_sha256.clone());
    // A second contract for the same APK may have been checked in an
    // independent snapshot. Preserve the engine's per-entry identity so
    // close can recognize definitions retained by the bound DEX record.
    let source = match (&pending.archive, source) {
        (Some(archive), Some(candidate)) => {
            let original = archive.source(&candidate.entry)?;
            if !original.same_file(&candidate) {
                return Err(Error::InvalidJavaMethod(
                    "contract DEX differs from bound snapshot".into(),
                ));
            }
            Some(original)
        }
        (_, source) => source,
    };
    // Reuse verified immutable contents when another class from the same DEX is installed.
    let source = source.map(|source| {
        pending
            .classes
            .values()
            .filter_map(|class| class.source.as_ref())
            .find(|existing| existing.same_file(&source))
            .map_or(source.clone(), Arc::clone)
    });
    let mut seen = HashSet::new();
    for class in contract.classes {
        if class.name.split('/').any(str::is_empty) || class.name.contains(['.', ';', '[', '\0']) {
            return Err(Error::InvalidJavaMethod(
                "invalid declaration class name".into(),
            ));
        }
        for method in class.methods {
            validate_lookup(&method.name, &method.descriptor, method.is_static)?;
            if method.is_static != (method.access_flags & 8 != 0)
                || (method.has_code && method.access_flags & (0x100 | 0x400) != 0)
            {
                return Err(Error::InvalidJavaMethod(
                    "inconsistent declaration access flags".into(),
                ));
            }
            let key = Key {
                class: class.name.clone(),
                name: method.name,
                descriptor: method.descriptor,
                is_static: method.is_static,
            };
            if !seen.insert(key.clone()) {
                return Err(Error::InvalidJavaMethod(
                    "duplicate method declaration".into(),
                ));
            }
            let next = 0x1000_0000_u64
                .checked_add(pending.ids.len() as u64)
                .ok_or_else(|| Error::InvalidJavaMethod("method ID exhausted".into()))?;
            pending.ids.entry(key).or_insert(next);
        }
    }
    for definition in definitions {
        let name = classes::name(&definition.name)?;
        match pending.classes.entry(name) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                let mut class = classes::RuntimeClass::new(definition)?;
                class.source.clone_from(&source);
                entry.insert(class);
            }
            std::collections::hash_map::Entry::Occupied(entry) => {
                let same = match (&entry.get().source, &source) {
                    (Some(old), Some(new)) => old.same_file(new),
                    (None, None) => true,
                    _ => false,
                };
                if !same {
                    return Err(Error::InvalidJavaMethod(
                        "class definition DEX source changed".into(),
                    ));
                }
            }
        }
    }
    engine.java_methods = pending;
    Ok(())
}

#[derive(Debug, PartialEq, Eq)]
enum Type {
    Primitive(u8),
    Object(String),
    Array(u8, Box<Type>),
}

#[derive(Debug, PartialEq, Eq)]
struct Descriptor {
    parameters: Vec<Type>,
    result: Option<Type>,
    parameter_units: usize,
}

impl Descriptor {
    fn parse(text: &str) -> Result<Self, Error> {
        let invalid = || Error::InvalidJavaMethod(format!("invalid descriptor {text}"));
        let bytes = text.as_bytes();
        if bytes.first() != Some(&b'(') {
            return Err(invalid());
        }
        let mut cursor = 1;
        let mut parameters = Vec::new();
        let mut units = 0;
        while bytes.get(cursor) != Some(&b')') {
            let value = parse_type(text, &mut cursor).ok_or_else(invalid)?;
            units += if matches!(value, Type::Primitive(b'J' | b'D')) {
                2
            } else {
                1
            };
            if units > 255 {
                return Err(invalid());
            }
            parameters.push(value);
        }
        cursor += 1;
        let result = if bytes.get(cursor) == Some(&b'V') {
            cursor += 1;
            None
        } else {
            Some(parse_type(text, &mut cursor).ok_or_else(invalid)?)
        };
        if cursor != bytes.len() {
            return Err(invalid());
        }
        Ok(Self {
            parameters,
            result,
            parameter_units: units,
        })
    }
}

fn parse_type(text: &str, cursor: &mut usize) -> Option<Type> {
    let bytes = text.as_bytes();
    let mut dimensions = 0_u16;
    while bytes.get(*cursor) == Some(&b'[') {
        dimensions += 1;
        if dimensions > 255 {
            return None;
        }
        *cursor += 1;
    }
    let kind = *bytes.get(*cursor)?;
    *cursor += 1;
    let scalar = match kind {
        b'B' | b'C' | b'D' | b'F' | b'I' | b'J' | b'S' | b'Z' => Type::Primitive(kind),
        b'L' => {
            let start = *cursor;
            let length = bytes[start..].iter().position(|byte| *byte == b';')?;
            *cursor += length + 1;
            let name = text.get(start..start + length)?;
            if name.split('/').any(str::is_empty) || name.contains(['.', '[', '\0']) {
                return None;
            }
            Type::Object(name.into())
        }
        _ => return None,
    };
    Some(if dimensions == 0 {
        scalar
    } else {
        Type::Array(dimensions as u8, Box::new(scalar))
    })
}

pub fn lookup_method(engine: &mut Engine, is_static: bool) -> Result<(), Error> {
    if crate::jni::pending(engine).is_some() {
        return Err(Error::JniContext(
            "method lookup with pending JNI exception".into(),
        ));
    }
    let class_pointer = engine.arg(0)?;
    let class = engine
        .classes
        .iter()
        .find(|(_, address)| **address == class_pointer)
        .map(|(name, _)| name.clone())
        .ok_or_else(|| Error::InvalidJavaMethod("unknown class reference".into()))?;
    let name_pointer = engine.arg(1)?;
    let descriptor_pointer = engine.arg(2)?;
    if name_pointer == 0 || descriptor_pointer == 0 {
        return Err(Error::InvalidJavaMethod(
            "null JNI method name or signature".into(),
        ));
    }
    let invalid = |reason: &str| Error::InvalidJavaMethod(reason.into());
    let name = lookup_text::read(engine, name_pointer, invalid)?;
    let descriptor = lookup_text::read(engine, descriptor_pointer, invalid)?;
    validate_lookup(&name, &descriptor, is_static)?;
    let key = Key {
        class: class.clone(),
        name: name.clone(),
        descriptor: descriptor.clone(),
        is_static,
    };
    if let Some(id) = engine.java_methods.ids.get(&key) {
        let id = *id;
        classes::initialize_engine(engine, &class, engine.current_tid)?;
        return engine.set_ret(id);
    }
    if method_ids::discover(engine, &key)? {
        return Ok(());
    }
    // Neither a trusted explicit declaration nor a verified APK definition was available.
    Err(Error::JavaMethodUnavailable {
        class,
        name,
        descriptor,
        is_static,
    })
}

fn validate_lookup(name: &str, descriptor: &str, is_static: bool) -> Result<(), Error> {
    let parsed = Descriptor::parse(descriptor)?;
    if parsed.parameter_units + usize::from(!is_static) > 255 {
        return Err(Error::InvalidJavaMethod(
            "parameter unit limit exceeded".into(),
        ));
    }
    if name == "<init>" {
        if is_static || parsed.result.is_some() {
            return Err(Error::InvalidJavaMethod(
                "invalid constructor lookup".into(),
            ));
        }
    } else if name.is_empty() || name.contains(['.', ';', '[', '/', '<', '>']) {
        return Err(Error::InvalidJavaMethod("invalid method name".into()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RegisterARM64;

    const FIXTURE_CLASS: &str = "example/app/Fixture";

    pub(super) fn minimal_dex() -> Vec<u8> {
        // Independent metadata fixture: one public instance method with return-void code.
        let mut bytes = vec![0; 192];
        bytes[..8].copy_from_slice(b"dex\n039\0");
        bytes[36..40].copy_from_slice(&112_u32.to_le_bytes());
        bytes[40..44].copy_from_slice(&0x1234_5678_u32.to_le_bytes());
        for (table, count, offset) in [
            (0, 4_u32, 112_u32),
            (1, 3, 128),
            (2, 1, 140),
            (4, 1, 152),
            (5, 1, 160),
        ] {
            bytes[56 + table * 8..60 + table * 8].copy_from_slice(&count.to_le_bytes());
            bytes[60 + table * 8..64 + table * 8].copy_from_slice(&offset.to_le_bytes());
        }
        for (index, text) in ["Ltest/Class;", "Ljava/lang/Object;", "V", "method"]
            .into_iter()
            .enumerate()
        {
            let offset = bytes.len() as u32;
            bytes[112 + index * 4..116 + index * 4].copy_from_slice(&offset.to_le_bytes());
            bytes.push(text.len() as u8);
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        }
        for (index, string) in [0_u32, 1, 2].into_iter().enumerate() {
            bytes[128 + index * 4..132 + index * 4].copy_from_slice(&string.to_le_bytes());
        }
        bytes[140..144].copy_from_slice(&2_u32.to_le_bytes());
        bytes[144..148].copy_from_slice(&2_u32.to_le_bytes());
        bytes[156..160].copy_from_slice(&3_u32.to_le_bytes());
        bytes[164..168].copy_from_slice(&1_u32.to_le_bytes());
        bytes[168..172].copy_from_slice(&1_u32.to_le_bytes());
        let members = bytes.len() as u32;
        bytes[184..188].copy_from_slice(&members.to_le_bytes());
        bytes.extend_from_slice(&[0, 0, 0, 1, 0, 1, 0x80, 4]); // virtual method index 0, flags 1, code @512
        bytes.resize(530, 0);
        bytes[512..514].copy_from_slice(&1_u16.to_le_bytes());
        bytes[514..516].copy_from_slice(&1_u16.to_le_bytes());
        bytes[524..528].copy_from_slice(&1_u32.to_le_bytes());
        bytes[528..530].copy_from_slice(&14_u16.to_le_bytes());
        let size = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&size.to_le_bytes());
        bytes
    }

    // An independent metadata fixture: one application class with one public
    // instance method. No APK or profile file is read.
    fn verified_record() -> Contract {
        Contract {
            schema: 1,
            coverage: "fixture".into(),
            apk_sha256: String::new(),
            dex: "classes2.dex".into(),
            dex_sha256: String::new(),
            classes: vec![ClassDeclaration {
                name: FIXTURE_CLASS.into(),
                methods: vec![MethodDeclaration {
                    name: "updateValue".into(),
                    descriptor: "(Ljava/lang/String;)V".into(),
                    access_flags: 1,
                    is_static: false,
                    has_code: true,
                }],
            }],
        }
    }

    #[test]
    fn declared_ids_are_stable_and_static_mismatches_are_not_accepted() {
        let mut engine = Engine::new().unwrap();
        install(&mut engine, verified_record()).unwrap();
        let class = engine.intern_class("example/app/Fixture").unwrap();
        setup(&mut engine, class, "updateValue", "(Ljava/lang/String;)V");
        assert!(matches!(
            crate::jni::call(&mut engine, 33),
            Err(Error::JavaClassInitializationUnavailable(_))
        ));
        // Simulate an already initialized class only within this metadata-ID unit test.
        let definition = droidvm_apk::dex::Class {
            name: "Lexample/app/Fixture;".into(),
            parent: None,
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![],
        };
        let mut entry = classes::RuntimeClass::new(definition).unwrap();
        entry.state = classes::State::Initialized;
        engine
            .java_methods
            .classes
            .insert("example/app/Fixture".into(), entry);
        setup(&mut engine, class, "updateValue", "(Ljava/lang/String;)V");
        crate::jni::call(&mut engine, 33).unwrap();
        let id = engine.reg(0).unwrap();
        assert_ne!(id, 0);
        install(&mut engine, verified_record()).unwrap();
        setup(&mut engine, class, "updateValue", "(Ljava/lang/String;)V");
        crate::jni::call(&mut engine, 33).unwrap();
        assert_eq!(engine.reg(0).unwrap(), id);
        assert!(matches!(
            crate::jni::call(&mut engine, 113),
            Err(Error::JavaMethodUnavailable {
                is_static: true,
                ..
            })
        ));
        setup(&mut engine, class, "updateValue", "()V");
        assert!(matches!(
            crate::jni::call(&mut engine, 33),
            Err(Error::JavaMethodUnavailable { .. })
        ));
    }

    #[test]
    fn reinstall_preserves_existing_class_state_and_field_values() {
        use droidvm_apk::dex::{Class, Field, InitialValue};
        let definition = || Class {
            name: "Lexample/app/Fixture;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            methods: vec![],
            fields: vec![Field {
                name: "value".into(),
                descriptor: "I".into(),
                access_flags: 8,
                is_static: true,
                initial_value: Some(InitialValue::Int(1)),
                initial_value_explicit: true,
            }],
        };
        let mut engine = Engine::new().unwrap();
        install_definitions(&mut engine, verified_record(), vec![definition()], None).unwrap();
        let name = "example/app/Fixture";
        let entry = engine.java_methods.classes.get_mut(name).unwrap();
        entry.state = classes::State::Initializing(1);
        entry
            .fields
            .insert(("value".into(), "I".into()), values::Value::Int(9));
        install_definitions(&mut engine, verified_record(), vec![definition()], None).unwrap();
        assert_eq!(
            engine.java_methods.classes[name].state,
            classes::State::Initializing(1)
        );
        assert_eq!(
            engine.java_methods.classes[name].fields[&("value".into(), "I".into())],
            values::Value::Int(9)
        );
    }

    #[test]
    fn apk_contract_cannot_redefine_a_bootstrap_class() {
        let bytes = minimal_dex();
        let dex = droidvm_apk::dex::Dex::parse(&bytes).unwrap();
        let mut record = verified_record();
        record.classes[0].name = "java/lang/Object".into();
        assert!(
            matches!(verify_declarations(&record,&dex), Err(Error::InvalidJavaMethod(message)) if message.contains("bootstrap"))
        );
    }

    #[test]
    fn invalid_batches_do_not_publish_any_ids() {
        let mut engine = Engine::new().unwrap();
        let mut record = verified_record();
        record.classes.push(ClassDeclaration {
            name: "other/Class".into(),
            methods: vec![MethodDeclaration {
                name: "method".into(),
                descriptor: "()V".into(),
                is_static: true,
                access_flags: 1,
                has_code: true,
            }],
        });
        assert!(install(&mut engine, record).is_err());
        assert!(engine.java_methods.ids.is_empty());
        let mut record = verified_record();
        record.classes.push(ClassDeclaration {
            name: "example/app/Fixture".into(),
            methods: vec![MethodDeclaration {
                name: "updateValue".into(),
                descriptor: "(Ljava/lang/String;)V".into(),
                is_static: false,
                access_flags: 1,
                has_code: true,
            }],
        });
        assert!(install(&mut engine, record).is_err());
        assert!(engine.java_methods.ids.is_empty());
    }

    #[test]
    fn pinned_declarations_cannot_override_an_earlier_dex_even_with_identical_hashes() {
        let dex = minimal_dex();
        let (dir, apk, hash) =
            archive::tests::apk(&[("classes2.dex", dex.clone()), ("classes.dex", dex.clone())]);
        let path = dir.path().join("methods.json");
        let mut record: serde_json::Value = serde_json::to_value(verified_record()).unwrap();
        record["classes"] = serde_json::json!([{"name":"test/Class","methods":[{"name":"method","descriptor":"()V","access_flags":1,"is_static":false,"has_code":true}]}]);
        record["apk_sha256"] = hash.into();
        record["dex_sha256"] = digest(&dex[..]).unwrap().into();
        std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        let mut e = Engine::new().unwrap();
        assert!(
            matches!(e.load_java_contract(&path,&apk),Err(Error::InvalidJavaMethod(reason)) if reason.contains("shadowed by classes.dex"))
        );
        assert!(e.java_methods.archive.is_none());
        assert!(e.java_methods.ids.is_empty());
        assert!(!e.java_methods.classes.contains_key("test/Class"));
        record["dex"] = "classes.dex".into();
        std::fs::write(&path, serde_json::to_vec(&record).unwrap()).unwrap();
        e.load_java_contract(&path, &apk).unwrap();
        assert_eq!(e.java_methods.ids.len(), 1);
    }
    #[test]
    fn evidence_hash_binding_rejects_changed_apk_and_dex_without_losing_ids() {
        use std::io::Write;
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let directory =
            std::env::temp_dir().join(format!("droidvm-java-{}-{stamp}", std::process::id()));
        std::fs::create_dir(&directory).unwrap();
        let apk = directory.join("fixture.apk");
        let contract = directory.join("methods.json");
        let dex = minimal_dex();
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&apk).unwrap());
        let mut primary = dex.clone();
        let pos = primary
            .windows(12)
            .position(|w| w == b"Ltest/Class;")
            .unwrap();
        primary[pos..pos + 12].copy_from_slice(b"Ltest/Other;");
        writer
            .start_file("classes.dex", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&primary).unwrap();
        writer
            .start_file("classes2.dex", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(&dex).unwrap();
        writer.finish().unwrap();
        let mut record: serde_json::Value = serde_json::to_value(verified_record()).unwrap();
        record["classes"] = serde_json::json!([{"name":"test/Class", "methods":[{
            "name":"method", "descriptor":"()V", "access_flags":1, "is_static":false, "has_code":true
        }]}]);
        record["apk_sha256"] = digest(std::fs::File::open(&apk).unwrap()).unwrap().into();
        record["dex_sha256"] = digest(&dex[..]).unwrap().into();
        std::fs::write(&contract, serde_json::to_vec(&record).unwrap()).unwrap();
        let mut engine = Engine::new().unwrap();
        engine.load_java_contract(&contract, &apk).unwrap();
        assert_eq!(engine.java_methods.ids.len(), 1);
        let source = Arc::clone(
            engine.java_methods.classes["test/Class"]
                .source
                .as_ref()
                .unwrap(),
        );
        assert_eq!(source.entry, "classes2.dex");
        assert_eq!(source.sha256, record["dex_sha256"].as_str().unwrap());
        assert_eq!(
            source.dex().unwrap().method_reference(0).unwrap().name,
            "method"
        );
        engine.load_java_contract(&contract, &apk).unwrap();
        assert!(Arc::ptr_eq(
            &source,
            engine.java_methods.classes["test/Class"]
                .source
                .as_ref()
                .unwrap()
        ));
        let good = record.clone();
        for (key, value) in [
            ("name", serde_json::json!("missing")),
            ("descriptor", serde_json::json!("(I)V")),
            ("access_flags", serde_json::json!(9)),
            ("has_code", serde_json::json!(false)),
        ] {
            record = good.clone();
            record["classes"][0]["methods"][0][key] = value;
            std::fs::write(&contract, serde_json::to_vec(&record).unwrap()).unwrap();
            assert!(engine.load_java_contract(&contract, &apk).is_err());
            assert_eq!(engine.java_methods.ids.len(), 1);
        }
        record = good.clone();
        record["dex_sha256"] = "0".repeat(64).into();
        std::fs::write(&contract, serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(engine.load_java_contract(&contract, &apk).is_err());
        assert_eq!(engine.java_methods.ids.len(), 1);
        std::fs::OpenOptions::new()
            .append(true)
            .open(&apk)
            .unwrap()
            .write_all(b"changed")
            .unwrap();
        assert!(engine.load_java_contract(&contract, &apk).is_err());
        assert_eq!(engine.java_methods.ids.len(), 1);
        record = good;
        record["apk_sha256"] = digest(std::fs::File::open(&apk).unwrap()).unwrap().into();
        std::fs::write(&contract, serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(
            matches!(engine.load_java_contract(&contract, &apk), Err(Error::InvalidJavaMethod(message)) if message.contains("source changed"))
        );
        assert_eq!(engine.java_methods.ids.len(), 1);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn dex_indices_remain_file_local_and_class_source_cannot_be_replaced() {
        let first = minimal_dex();
        let mut second = first.clone();
        let position = second
            .windows(6)
            .position(|bytes| bytes == b"method")
            .unwrap();
        second[position..position + 6].copy_from_slice(b"otherx");
        let first_hash = digest(first.as_slice()).unwrap();
        let second_hash = digest(second.as_slice()).unwrap();
        let source_a =
            Arc::new(source::Source::verified("classes2.dex".into(), &first_hash, first).unwrap());
        let source_b = Arc::new(
            source::Source::verified("classes3.dex".into(), &second_hash, second).unwrap(),
        );
        assert_eq!(
            source_a.dex().unwrap().method_reference(0).unwrap().name,
            "method"
        );
        assert_eq!(
            source_b.dex().unwrap().method_reference(0).unwrap().name,
            "otherx"
        );
        assert!(source_a.dex().unwrap().method_reference(1).is_err());
        let mut record = verified_record();
        record.dex_sha256 = first_hash;
        record.classes = vec![ClassDeclaration {
            name: "test/Class".into(),
            methods: vec![],
        }];
        let mut engine = Engine::new().unwrap();
        install_definitions(
            &mut engine,
            record,
            vec![source_a
                .dex()
                .unwrap()
                .class("Ltest/Class;")
                .unwrap()
                .unwrap()],
            Some(Arc::clone(&source_a)),
        )
        .unwrap();
        let count = engine.java_methods.ids.len();
        let mut record = verified_record();
        record.dex = "classes3.dex".into();
        record.dex_sha256 = second_hash;
        record.classes = vec![ClassDeclaration {
            name: "test/Class".into(),
            methods: vec![],
        }];
        assert!(
            matches!(install_definitions(&mut engine, record, vec![source_b.dex().unwrap().class("Ltest/Class;").unwrap().unwrap()], Some(source_b)), Err(Error::InvalidJavaMethod(message)) if message.contains("DEX source changed"))
        );
        assert!(Arc::ptr_eq(
            engine.java_methods.classes["test/Class"]
                .source
                .as_ref()
                .unwrap(),
            &source_a
        ));
        assert_eq!(engine.java_methods.ids.len(), count);
    }
    #[test]
    fn dex_source_requires_both_matching_hash_and_valid_metadata() {
        let bytes = minimal_dex();
        assert!(source::Source::verified("classes2.dex".into(), &"0".repeat(64), bytes).is_err());
        let bytes = vec![0; 112];
        let hash = digest(bytes.as_slice()).unwrap();
        assert!(source::Source::verified("classes2.dex".into(), &hash, bytes).is_err());
    }
    #[test]
    fn descriptors_preserve_types_and_jvm_parameter_units() {
        let value = Descriptor::parse("(J[D[[Ljava/lang/String;Z)Ljava/lang/Object;").unwrap();
        assert_eq!(value.parameter_units, 5);
        assert_eq!(value.parameters[0], Type::Primitive(b'J'));
        assert_eq!(
            value.parameters[1],
            Type::Array(1, Box::new(Type::Primitive(b'D')))
        );
        assert_eq!(value.result, Some(Type::Object("java/lang/Object".into())));
        assert_eq!(Descriptor::parse("()V").unwrap().parameters.len(), 0);
    }

    #[test]
    fn malformed_void_array_object_and_parameter_limits_are_rejected() {
        for value in [
            "",
            "V",
            "(V)V",
            "([V)V",
            "(I)",
            "()VV",
            "(L;)V",
            "(La//b;)V",
            "(Ljava.lang.String;)V",
            "(I)Vx",
            "([)V",
        ] {
            assert!(Descriptor::parse(value).is_err(), "{value}");
        }
        assert!(Descriptor::parse(&format!("({}I)V", "[".repeat(256))).is_err());
        assert!(Descriptor::parse(&format!("({})V", "J".repeat(128))).is_err());
        assert!(Descriptor::parse(&format!("({})V", "I".repeat(255))).is_ok());
    }

    fn setup(engine: &mut Engine, class: u64, name: &str, descriptor: &str) {
        let name_address = engine.alloc_data(name.len() as u64 + 1, 8).unwrap();
        let descriptor_address = engine.alloc_data(descriptor.len() as u64 + 1, 8).unwrap();
        engine.write(name_address, name.as_bytes()).unwrap();
        engine
            .write(descriptor_address, descriptor.as_bytes())
            .unwrap();
        for (register, value) in [
            (RegisterARM64::X1, class),
            (RegisterARM64::X2, name_address),
            (RegisterARM64::X3, descriptor_address),
        ] {
            engine.uc.reg_write(register, value).unwrap();
        }
    }

    #[test]
    fn valid_lookup_reports_full_metadata_without_fabricating_id() {
        let mut engine = Engine::new().unwrap();
        let class = engine.intern_class("test/Class").unwrap();
        setup(&mut engine, class, "method", "(I)J");
        assert!(
            matches!(crate::jni::call(&mut engine, 33), Err(Error::JavaMethodUnavailable { class, name, descriptor, is_static: false }) if class == "test/Class" && name == "method" && descriptor == "(I)J")
        );
        assert!(matches!(
            crate::jni::call(&mut engine, 113),
            Err(Error::JavaMethodUnavailable {
                is_static: true,
                ..
            })
        ));
    }

    #[test]
    fn invalid_class_and_constructor_lookup_fail_explicitly() {
        let mut engine = Engine::new().unwrap();
        let class = engine.intern_class("test/Class").unwrap();
        for (name, signature, is_static) in [
            ("<init>", "()I", false),
            ("<init>", "()V", true),
            ("<clinit>", "()V", true),
        ] {
            setup(&mut engine, class, name, signature);
            assert!(matches!(
                lookup_method(&mut engine, is_static),
                Err(Error::InvalidJavaMethod(_))
            ));
        }
        setup(&mut engine, 1, "method", "()V");
        assert!(matches!(
            lookup_method(&mut engine, false),
            Err(Error::InvalidJavaMethod(_))
        ));
    }
}
