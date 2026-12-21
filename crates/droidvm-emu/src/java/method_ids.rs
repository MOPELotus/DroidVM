//! Lazy JNI method IDs from pinned bootstrap declarations and the hash-bound APK.
use super::Key;
use crate::{Engine, Error};
fn static_android_method(e: &Engine, key: &Key) -> Result<bool, Error> {
    use super::bootstrap::{charset, environment, log, settings, text_utils};
    if key.is_static
        && key.class == "java/lang/Class"
        && key.name == "forName"
        && matches!(
            key.descriptor.as_str(),
            super::class_queries::EXPLICIT | super::class_queries::WITH_LOADER
        )
    {
        return Ok(e.java_methods.classes.get(&key.class).is_some_and(|c| {
            c.source.is_none()
                && c.bootstrap_shape.is_some()
                && c.definition.methods.iter().any(|m| {
                    m.name == key.name
                        && m.descriptor == key.descriptor
                        && m.access_flags == 9
                        && m.code.is_none()
                })
        }));
    }
    Ok(key.is_static
        && (super::bytecode::synchronized_list::declared_static(
            e,
            &key.class,
            &key.name,
            &key.descriptor,
        )? || super::system_methods::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::arrays::copy_of::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::dex_path::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bootstrap::executors::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bytecode::jni_static::string_value::declared(
                e,
                &key.class,
                &key.name,
                &key.descriptor,
            )?
            || super::bytecode::string_format::declared(
                e,
                &key.class,
                &key.name,
                &key.descriptor,
            )?
            || super::bootstrap::base64::declared(e, &key.class, &key.name, &key.descriptor)?
            || (matches!(
                (key.class.as_str(), key.name.as_str()),
                ("java/util/Locale", "getDefault") | ("java/text/DateFormatSymbols", "getInstance")
            ) && super::bootstrap::date_format::declared(
                e,
                &key.class,
                &key.name,
                &key.descriptor,
            )?)
            || super::bootstrap::choreographer::declared(
                e,
                &key.class,
                &key.name,
                &key.descriptor,
            )?
            || super::bootstrap::uri::accessors::declared(
                e,
                &key.class,
                &key.name,
                &key.descriptor,
                true,
            )?
            || super::bootstrap::trace::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bootstrap::work_source::declared(e, &key.class, &key.name, &key.descriptor)?
            || log::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bootstrap::unmodifiable_map::declared(
                e,
                &key.class,
                &key.name,
                &key.descriptor,
            )?
            || charset::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bootstrap::color::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bootstrap::math_random::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bootstrap::character::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bootstrap::process_name::declared(
                e,
                &key.class,
                &key.name,
                &key.descriptor,
            )?
            || super::bootstrap::looper::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bootstrap::message::declared(e, &key.class, &key.name, &key.descriptor)?
            || environment::declared(e, &key.class, &key.name, &key.descriptor)?
            || text_utils::declared(e, &key.class, &key.name, &key.descriptor)?
            || super::bootstrap::binder::identity::declared(
                e,
                &key.class,
                &key.name,
                &key.descriptor,
            )?
            || super::bootstrap::process::declared(e, &key.class, &key.name, &key.descriptor)?
            || settings::declared(e, &key.class, &key.name, &key.descriptor)?))
}

fn throwable_method(e: &Engine, key: &Key) -> Result<bool, Error> {
    use super::constructors::throwable;
    if key.is_static {
        return Ok(false);
    }
    Ok(throwable::declared(e, key)?
        || throwable::cause::declared(e, &key.class, &key.name, &key.descriptor)?
        || throwable::declares_string_method(e, &key.class, &key.name, &key.descriptor)?)
}

fn bootstrap_instance(e: &Engine, key: &Key) -> Result<bool, Error> {
    if key.is_static {
        return Ok(false);
    }
    let (class, name, signature) = (&key.class, &key.name, &key.descriptor);
    Ok(super::object_equals::declared(e, class, name, signature)?
        || super::bootstrap::read_write_lock::declared(e, class, name, signature)?
        || super::bootstrap::enum_access::declared(e, class, name, signature)?
        || super::bootstrap::class_query_declared(e, class, name, signature)?
        || super::dex_file::declared(e, class, name, signature)?
        || super::dex_path::lookup::declared(e, class, name, signature)?
        || super::bootstrap::looper::thread_declared(e, class, name, signature)?
        || super::bootstrap::message::recycle_declared(e, class, name, signature)?
        || super::bootstrap::hash_map::declared(e, class, name, signature)?
        || super::bootstrap::intent_filter::declared(e, class, name, signature)?
        || super::bootstrap::uri_matcher::declared(e, class, name, signature)?
        || super::bootstrap::uri::accessors::declared(e, class, name, signature, false)?
        || super::bootstrap::uri::builder::declared(e, class, name, signature)?
        || super::map_lookup::declared(e, class, name, signature)?
        || super::builder::declared(e, class, name, signature)?
        || (!matches!(
            (class.as_str(), name.as_str()),
            ("java/util/Locale", "getDefault") | ("java/text/DateFormatSymbols", "getInstance")
        ) && super::bootstrap::date_format::declared(e, class, name, signature)?)
        || super::atomic::declared(e, class, name, signature)?
        || super::bootstrap::random::declared(e, class, name, signature)?
        || super::file_descriptor::declared(e, class, name, signature)?
        || super::native_methods::check_context_declaration(e, class, name, signature)?)
}

fn bootstrap_method(engine: &Engine, key: &Key) -> Result<bool, Error> {
    Ok(super::bootstrap::providers::resolve(
        engine,
        &key.class,
        &key.name,
        &key.descriptor,
        key.is_static,
    )?
    .is_some()
        || super::bootstrap::reentrant_lock::declared(
            engine,
            &key.class,
            &key.name,
            &key.descriptor,
            key.is_static,
        )?
        || super::bootstrap::uuid::declared(
            engine,
            &key.class,
            &key.name,
            &key.descriptor,
            key.is_static,
        )?
        || super::monitor::object::declared(engine, key)?
        || super::bytecode::jni_virtual::profile_method(engine, key)?
        || bootstrap_instance(engine, key)?
        || super::bytecode::cow::jni_declared(engine, key)?
        || static_android_method(engine, key)?
        || throwable_method(engine, key)?
        || super::constructors::declared(engine, key)?
        || (!key.is_static
            && super::file::declared(engine, &key.class, &key.name, &key.descriptor)?)
        || super::thread_current::declared(
            engine,
            &key.class,
            &key.name,
            &key.descriptor,
            key.is_static,
        )?
        || (key.is_static
            && super::access_controller::declared(engine, &key.class, &key.name, &key.descriptor)?)
        || (key.is_static
            && super::system_clock::declared(engine, &key.class, &key.name, &key.descriptor)?)
        || super::boxed::declared(
            engine,
            &key.class,
            &key.name,
            &key.descriptor,
            key.is_static,
        )?
        || (!key.is_static
            && key.class == "java/lang/String"
            && super::native_methods::check_string_declaration(
                engine,
                &key.name,
                &key.descriptor,
            )?))
}

// True means the lookup completed, including a Java exception and a null ID.
pub(super) fn discover(engine: &mut Engine, key: &Key) -> Result<bool, Error> {
    use super::bootstrap::{paint::instance, reference};
    let owner = if key.is_static {
        None
    } else if let Some(declaring) = super::constructors::throwable::lookup_owner(
        engine,
        &key.class,
        &key.name,
        &key.descriptor,
    )? {
        Some(declaring)
    } else if reference::declared(engine, &key.class, &key.name, &key.descriptor)? {
        Some(reference::OWNER)
    } else if super::bootstrap::choreographer::callback::declared(
        engine,
        &key.class,
        &key.name,
        &key.descriptor,
    )? {
        Some(super::bootstrap::choreographer::OWNER)
    } else if instance::declared(engine, &key.class, &key.name, &key.descriptor)? {
        Some(instance::OWNER)
    } else {
        None
    };
    if let Some(owner) = owner {
        super::classes::initialize_engine(engine, &key.class, engine.current_tid)?;
        return publish(
            engine,
            &Key {
                class: owner.into(),
                ..key.clone()
            },
        );
    }
    if bootstrap_method(engine, key)? {
        super::classes::initialize_engine(engine, &key.class, engine.current_tid)?;
        return publish(engine, key);
    }
    if key.class == "java/lang/String" && key.name == "<init>" && !key.is_static {
        let class = engine
            .java_methods
            .classes
            .get(&key.class)
            .ok_or_else(|| Error::JavaClassInitializationUnavailable(key.class.clone()))?;
        if class.source.is_some()
            || class.definition.name != "Ljava/lang/String;"
            || !matches!(
                class.bootstrap_shape.as_ref().map(|s| s.initializer),
                Some(super::bootstrap::shapes::Initializer::String)
            )
        {
            return Err(Error::InvalidJavaMethod(
                "untrusted String declaration".into(),
            ));
        }
        super::classes::initialize_engine(engine, &key.class, engine.current_tid)?;
        if super::string_factories::constructor(&key.descriptor)?.is_none() {
            return Ok(false);
        }
        return publish(engine, key);
    }
    // A symbol or synthetic class mirror alone does not provide trusted declarations.
    if engine.java_methods.archive.is_none() || engine.java_methods.source_apk.is_none() {
        return Ok(false);
    }
    super::archive::ensure_loaded(engine, &key.class)?;
    super::classes::initialize_engine(engine, &key.class, engine.current_tid)?;
    let class = &engine.java_methods.classes[&key.class];
    if class.source.is_none() || super::bootstrap::owns(&key.class) {
        return Err(Error::JavaLinkingUnavailable(format!(
            "unsupported bootstrap JNI method {}->{}{} (static={})",
            key.class, key.name, key.descriptor, key.is_static
        )));
    }
    let candidate = if class.definition.access_flags & 0x200 != 0 {
        super::linking::interface_method(engine, key)?
    } else {
        class_method(engine, &key.class, key)?
    };
    let Some((declaring, flags)) = candidate else {
        return missing(engine, key);
    };
    if (flags & 8 != 0) != key.is_static {
        return missing(engine, key);
    }
    // ArtMethod identity belongs to its declaring class. The queried class
    // must still initialize even when the parent already has an ID.
    publish(
        engine,
        &Key {
            class: declaring,
            ..key.clone()
        },
    )
}

// Android 16 libcore Object.java, source hash in profiles/android-36/bootstrap.json.
// Reflection metadata is separate from the virtual dispatch table. Listing
// a member here does not publish JNI IDs or authorize executing its body.
pub(super) const OBJECT_EXECUTABLES: &[(&str, &str, u32)] = &[
    ("<init>", "()V", 0x10001),
    ("getClass", "()Ljava/lang/Class;", 0x11),
    ("hashCode", "()I", 1),
    ("identityHashCode", "(Ljava/lang/Object;)I", 8),
    ("equals", "(Ljava/lang/Object;)Z", 1),
    ("clone", "()Ljava/lang/Object;", 4),
    ("toString", "()Ljava/lang/String;", 1),
    ("notify", "()V", 0x111),
    ("notifyAll", "()V", 0x111),
    ("wait", "()V", 0x11),
    ("wait", "(J)V", 0x11),
    ("wait", "(JI)V", 0x111),
    ("finalize", "()V", 4),
];

pub(super) fn object_declares(name: &str, descriptor: &str) -> bool {
    // max-target-o declarations still participate in linkage checks.
    matches!(
        (name, descriptor),
        ("identityHashCodeNative", "(Ljava/lang/Object;)I")
            | ("internalClone", "()Ljava/lang/Object;")
    ) || OBJECT_EXECUTABLES
        .iter()
        .any(|&(n, d, _)| (n, d) == (name, descriptor))
}

// Class initialization has already loaded the superclass chain. A hole in
// the profile or an unexamined copied method is not evidence of absence.
fn class_method(engine: &Engine, queried: &str, key: &Key) -> Result<Option<(String, u32)>, Error> {
    let unresolved =
        || Error::JavaLinkingUnavailable("JNI inherited/copied method resolution".into());
    let mut name = queried.to_owned();
    let mut same_package = true;
    let mut interfaces = false;
    for depth in 0..128 {
        let class = engine
            .java_methods
            .classes
            .get(&name)
            .ok_or_else(unresolved)?;
        let def = &class.definition;
        if def.name != format!("L{name};")
            || def.access_flags & 0x200 != 0
            || (depth != 0 && def.access_flags & 0x10 != 0)
        {
            return Err(unresolved());
        }
        if name == "java/lang/Object" {
            super::bootstrap::validate_object(engine)?;
            if key.name == "equals"
                && key.descriptor == super::object_equals::SIGNATURE
                && !interfaces
            {
                return Ok(Some((name, 1)));
            }
            return if !interfaces
                && def.interfaces.is_empty()
                && class.source.is_none()
                && class.bootstrap_shape.is_none()
                && def.access_flags == 1
                && def.parent.is_none()
                && !object_declares(&key.name, &key.descriptor)
            {
                Ok(None)
            } else {
                Err(unresolved())
            };
        }
        if class.source.is_none() || super::bootstrap::owns(&name) {
            return Err(unresolved());
        }
        let mut matches = def
            .methods
            .iter()
            .filter(|m| m.name == key.name && m.descriptor == key.descriptor);
        if let Some(method) = matches.next() {
            let flags = method.access_flags;
            // ART IsInheritedMethod requires an uninterrupted package path.
            // Do not guess copied interface methods or direct-only members.
            if matches.next().is_some()
                || (depth != 0
                    && (key.name == "<init>"
                        || flags & 2 != 0
                        || (flags & 5 == 0 && !same_package)))
            {
                return Err(unresolved());
            }
            return Ok(Some((name, flags)));
        }
        interfaces |= !def.interfaces.is_empty();
        let parent = super::classes::name(def.parent.as_deref().ok_or_else(unresolved)?)?;
        same_package &= super::classes::same_package(&name, &parent);
        name = parent;
    }
    Err(unresolved())
}

pub(super) fn owner_matches(engine: &Engine, mirror: u64, key: &Key) -> bool {
    if engine.classes.get(&key.class) == Some(&mirror) {
        return true;
    }
    let Some((queried, _)) = engine.classes.iter().find(|(_, id)| **id == mirror) else {
        return false;
    };
    // A subclass can resolve the same ID, but a new declaration
    // with the same signature is a different method.
    matches!(class_method(engine, queried, key), Ok(Some((owner, flags))) if owner == key.class && (flags & 8 != 0) == key.is_static)
}

// ART runtime/jni/jni_internal.cc, FindMethodJNI and ThrowNoSuchMethodError.
fn missing(engine: &mut Engine, key: &Key) -> Result<bool, Error> {
    let kind = if key.is_static {
        "static"
    } else {
        "non-static"
    };
    let message = format!(
        "no {kind} method \"L{};.{}{}\"",
        key.class, key.name, key.descriptor
    );
    let throwable = super::constructors::throwable::no_such_method(engine, &message)?;
    crate::jni::raise(engine, throwable)?;
    engine.set_ret(0)?;
    Ok(true)
}

fn publish(engine: &mut Engine, key: &Key) -> Result<bool, Error> {
    let id = intern(engine, key)?;
    engine.set_ret(id)?;
    Ok(true)
}

// ThrowNew performs an internal GetMethodID without returning the ID in X0.
pub(super) fn intern(engine: &mut Engine, key: &Key) -> Result<u64, Error> {
    if let Some(&id) = engine.java_methods.ids.get(key) {
        return Ok(id);
    }
    if engine.java_methods.ids.len() >= 1024 * 1024 {
        return Err(Error::InvalidJavaMethod(
            "JNI method ID resource limit".into(),
        ));
    }
    engine.java_methods.ids.try_reserve(1).map_err(|_| {
        Error::InvalidJavaMethod("host JNI method registry allocation failed".into())
    })?;
    let id = 0x1000_0000_u64 + engine.java_methods.ids.len() as u64;
    engine.java_methods.ids.insert(key.clone(), id);
    Ok(id)
}

#[cfg(test)]
mod tests {
    mod constructor_tests;
    mod inherited_tests;
    mod interface_tests;
    use super::*;
    use crate::RegisterARM64;
    use std::{io::Write, sync::Arc};
    fn leb(mut value: u32) -> Vec<u8> {
        let mut bytes = vec![];
        loop {
            let byte = (value & 127) as u8;
            value >>= 7;
            bytes.push(byte | if value == 0 { 0 } else { 128 });
            if value == 0 {
                return bytes;
            }
        }
    }
    fn align(bytes: &mut Vec<u8>) {
        while bytes.len() % 4 != 0 {
            bytes.push(0);
        }
    }
    fn dex(name: &str, flags: u32, clinit: &[u16]) -> Vec<u8> {
        let with_clinit = !clinit.is_empty();
        let mut bytes = super::super::tests::minimal_dex();
        let mut strings: Vec<u32> = (0..4)
            .map(|i| u32::from_le_bytes(bytes[112 + i * 4..116 + i * 4].try_into().unwrap()))
            .collect();
        let units: Vec<u16> = name.encode_utf16().collect();
        strings[3] = bytes.len() as u32;
        bytes.extend(leb(units.len() as u32));
        bytes.extend(droidvm_apk::mutf8::encode(&units));
        bytes.push(0);
        if with_clinit {
            strings.push(bytes.len() as u32);
            bytes.push(8);
            bytes.extend_from_slice(b"<clinit>\0");
        }
        align(&mut bytes);
        let strings_offset = bytes.len() as u32;
        for offset in &strings {
            bytes.extend_from_slice(&offset.to_le_bytes());
        }
        bytes[56..60].copy_from_slice(&(strings.len() as u32).to_le_bytes());
        bytes[60..64].copy_from_slice(&strings_offset.to_le_bytes());
        let mut initializer = 0;
        if with_clinit {
            align(&mut bytes);
            initializer = bytes.len() as u32;
            for value in [1_u16, 0, 0, 0] {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
            bytes.extend_from_slice(&0_u32.to_le_bytes());
            bytes.extend_from_slice(&(clinit.len() as u32).to_le_bytes());
            for unit in clinit {
                bytes.extend_from_slice(&unit.to_le_bytes());
            }
        }
        align(&mut bytes);
        let methods_offset = bytes.len() as u32;
        for index in 0..if with_clinit { 2 } else { 1 } {
            bytes.extend_from_slice(&0_u16.to_le_bytes());
            bytes.extend_from_slice(&0_u16.to_le_bytes());
            bytes.extend_from_slice(&(3_u32 + index).to_le_bytes());
        }
        bytes[88..92].copy_from_slice(&(if with_clinit { 2_u32 } else { 1 }).to_le_bytes());
        bytes[92..96].copy_from_slice(&methods_offset.to_le_bytes());
        let direct = flags & (8 | 2 | 0x10000) != 0;
        let data = bytes.len() as u32;
        bytes.extend([
            0,
            0,
            u8::from(direct) + u8::from(with_clinit),
            u8::from(!direct),
        ]);
        let code = if flags & (0x100 | 0x400) != 0 {
            0
        } else {
            512_u32
        };
        if flags & 8 != 0 {
            bytes[514..516].fill(0);
        }
        if direct {
            bytes.extend(leb(0));
            bytes.extend(leb(flags));
            bytes.extend(leb(code));
        }
        if with_clinit {
            bytes.extend(leb(1));
            bytes.extend(leb(65544));
            bytes.extend(leb(initializer));
        }
        if !direct {
            bytes.extend(leb(0));
            bytes.extend(leb(flags));
            bytes.extend(leb(code));
        }
        bytes[184..188].copy_from_slice(&data.to_le_bytes());
        let length = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&length.to_le_bytes());
        bytes
    }
    fn anchor(engine: &mut Engine, bytes: &[u8]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let apk = dir.path().join("fixture.apk");
        let contract = dir.path().join("anchor.json");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&apk).unwrap());
        writer
            .start_file("classes.dex", zip::write::SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
        writer.finish().unwrap();
        let hash = super::super::digest(std::fs::File::open(&apk).unwrap()).unwrap();
        let dex_hash = super::super::digest(bytes).unwrap();
        let record = serde_json::json!({"schema":1,"coverage":"Hash anchor with no predeclared method IDs.","apk_sha256":hash,"dex":"classes.dex","dex_sha256":dex_hash,"classes":[]});
        std::fs::write(&contract, serde_json::to_vec(&record).unwrap()).unwrap();
        engine.load_java_contract(&contract, &apk).unwrap();
        dir
    }
    fn setup(engine: &mut Engine, name: &str, signature: &str) -> u64 {
        let class = engine.intern_class("test/Class").unwrap();
        let mut pointers = vec![];
        for text in [name, signature] {
            let mut bytes = droidvm_apk::mutf8::encode(&text.encode_utf16().collect::<Vec<_>>());
            bytes.push(0);
            let pointer = engine.alloc_data(bytes.len() as u64, 8).unwrap();
            engine.write(pointer, &bytes).unwrap();
            pointers.push(pointer);
        }
        for (register, value) in [
            (RegisterARM64::X1, class),
            (RegisterARM64::X2, pointers[0]),
            (RegisterARM64::X3, pointers[1]),
        ] {
            engine.uc.reg_write(register, value).unwrap();
        }
        pointers[0]
    }
    fn string_id(e: &mut Engine, desc: &str) -> Result<u64, Error> {
        setup(e, "<init>", desc);
        let owner = e.intern_class("java/lang/String")?;
        e.uc.reg_write(RegisterARM64::X1, owner)?;
        crate::jni::call(e, 33)?;
        e.reg(0)
    }

    #[test]
    fn string_constructor_ids_are_stable_and_do_not_initialize_factory_or_lookup() {
        use crate::java::classes::State;
        let mut e = Engine::new().unwrap();
        let profile: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../profiles/android-36/string-factories.json"
        ))
        .unwrap();
        let mut ids = std::collections::HashSet::new();
        for row in profile["mappings"].as_array().unwrap() {
            let desc = row["constructor_descriptor"].as_str().unwrap();
            let id = string_id(&mut e, desc).unwrap();
            assert_ne!(id, 0);
            assert!(ids.insert(id));
            assert_eq!(string_id(&mut e, desc).unwrap(), id);
        }
        assert_eq!(ids.len(), 17);
        assert!(matches!(
            string_id(&mut e, "([ZI)V"),
            Err(Error::JavaMethodUnavailable { .. })
        ));
        assert_eq!(e.java_methods.ids.len(), 17);
        assert_eq!(
            e.java_methods.classes["java/lang/String"].state,
            State::Initialized
        );
        for class in [
            "java/lang/StringFactory",
            "java/lang/invoke/MethodHandles$Lookup",
        ] {
            assert_eq!(e.java_methods.classes[class].state, State::Uninitialized);
        }
    }

    #[test]
    fn unsupported_bootstrap_lookup_names_the_declaration_without_publishing_an_id() {
        let mut e = Engine::new().unwrap();
        let _apk = anchor(&mut e, &dex("go", 1, &[]));
        setup(&mut e, "unknown", "([I)Z");
        let owner = e.intern_class("java/lang/String").unwrap();
        e.uc.reg_write(RegisterARM64::X1, owner).unwrap();
        assert!(
            matches!(crate::jni::call(&mut e,33),Err(Error::JavaLinkingUnavailable(detail))
            if detail.contains("java/lang/String->unknown([I)Z (static=false)"))
        );
        assert!(e.java_methods.ids.is_empty());
    }

    #[test]
    fn string_ids_require_trusted_source_and_successful_initialization() {
        use crate::java::classes::State;
        let mut e = Engine::new().unwrap();
        let name = "java/lang/String";
        e.java_methods.classes.get_mut(name).unwrap().state = State::Initializing(2);
        assert!(matches!(
            string_id(&mut e, "()V"),
            Err(Error::JavaClassInitializationBlocked { owner: 2, .. })
        ));
        let c = e.java_methods.classes.get_mut(name).unwrap();
        c.state = State::Uninitialized;
        c.bootstrap_shape = None;
        assert!(matches!(
            string_id(&mut e, "()V"),
            Err(Error::InvalidJavaMethod(_))
        ));
        assert!(e.java_methods.ids.is_empty());
    }

    fn query(engine: &mut Engine, name: &str, is_static: bool) -> Result<u64, Error> {
        setup(engine, name, "()V");
        crate::jni::call(engine, if is_static { 113 } else { 33 })?;
        engine.reg(0)
    }
    fn assert_missing(e: &mut Engine, name: &str, is_static: bool) {
        let count = e.java_methods.ids.len();
        assert_eq!(query(e, name, is_static).unwrap(), 0);
        crate::jni::call(e, 228).unwrap();
        assert_eq!(e.reg(0).unwrap(), 1);
        crate::jni::call(e, 15).unwrap();
        let pending = e.reg(0).unwrap();
        let instance = &e.java_instances.values[&pending];
        assert_eq!(instance.class, "java/lang/NoSuchMethodError");
        let field = (
            "java/lang/Throwable".into(),
            "detailMessage".into(),
            "Ljava/lang/String;".into(),
        );
        let super::super::values::Value::Reference(id) = instance.fields[&field] else {
            panic!()
        };
        let kind = if is_static { "static" } else { "non-static" };
        let message = format!("no {kind} method \"Ltest/Class;.{name}()V\"");
        assert_eq!(
            String::from_utf16(&crate::strings::contents(e, id).unwrap()).unwrap(),
            message
        );
        assert!(matches!(
            query(e, "method", false),
            Err(Error::JniContext(_))
        ));
        assert_eq!(crate::jni::pending(e), Some(pending));
        crate::jni::call(e, 17).unwrap();
        assert_eq!(crate::jni::pending(e), None);
        assert_eq!(e.java_methods.ids.len(), count);
    }

    #[test]
    fn unresolved_inheritance_is_never_reported_as_no_such_method() {
        let mut e = Engine::new().unwrap();
        let _dir = anchor(&mut e, &dex("method", 1, &[]));
        for (name, desc) in [
            ("hashCode", "()I"),
            ("wait", "(JI)V"),
            ("internalClone", "()Ljava/lang/Object;"),
        ] {
            setup(&mut e, name, desc);
            assert!(matches!(
                crate::jni::call(&mut e, 33),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
        let source = e.java_methods.classes["test/Class"].source.clone().unwrap();
        let definition = || {
            source
                .dex()
                .unwrap()
                .class("Ltest/Class;")
                .unwrap()
                .unwrap()
        };
        for parent in ["Ltest/Class;", "Ljava/lang/String;", "Ltest/Unknown;"] {
            let mut def = definition();
            def.parent = Some(parent.into());
            e.java_methods
                .classes
                .get_mut("test/Class")
                .unwrap()
                .definition = Arc::new(def);
            assert!(matches!(
                query(&mut e, "missing", false),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
        let mut def = definition();
        def.interfaces.push("Ltest/Interface;".into());
        e.java_methods
            .classes
            .get_mut("test/Class")
            .unwrap()
            .definition = Arc::new(def);
        assert!(matches!(
            query(&mut e, "missing", false),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert!(e.java_methods.ids.is_empty());
        assert_eq!(crate::jni::pending(&e), None);
    }

    #[test]
    fn unlisted_apk_methods_resolve_lazily_with_stable_ids_from_the_private_snapshot() {
        let mut engine = Engine::new().unwrap();
        let bytes = dex("method", 1, &[]);
        let dir = anchor(&mut engine, &bytes);
        assert!(engine.java_methods.ids.is_empty());
        assert!(!engine.java_methods.classes.contains_key("test/Class"));
        std::fs::write(dir.path().join("fixture.apk"), b"replaced original APK").unwrap();
        let id = query(&mut engine, "method", false).unwrap();
        assert_ne!(id, 0);
        assert_eq!(query(&mut engine, "method", false).unwrap(), id);
        assert_eq!(engine.java_methods.ids.len(), 1);
        assert_eq!(
            engine.java_methods.classes["test/Class"].state,
            super::super::classes::State::Initialized
        );
        assert_eq!(
            engine.java_methods.classes["test/Class"]
                .source
                .as_ref()
                .unwrap()
                .sha256,
            super::super::digest(&bytes[..]).unwrap()
        );
        assert_missing(&mut engine, "method", true);
        assert_missing(&mut engine, "missing", false);
        assert_missing(&mut engine, "数😀", true);
        assert_eq!(query(&mut engine, "method", false).unwrap(), id);
        assert_eq!(engine.java_methods.ids.len(), 1);
    }
    #[test]
    fn declared_native_static_method_id_does_not_pretend_to_invoke_the_method_body() {
        let mut engine = Engine::new().unwrap();
        let _dir = anchor(&mut engine, &dex("method", 0x109, &[]));
        assert_ne!(query(&mut engine, "method", true).unwrap(), 0);
        let method = &engine.java_methods.classes["test/Class"].definition.methods[0];
        assert!(method.code.is_none());
        assert_eq!(method.access_flags, 0x109);
        assert_missing(&mut engine, "method", false);
        assert_eq!(engine.java_methods.ids.len(), 1);
    }
    #[test]
    fn get_method_id_runs_a_balanced_class_mirror_monitor_once_before_publication() {
        let mut engine = Engine::new().unwrap();
        let clinit = [
            0x001c, 0,      // const-class v0, Ltest/Class;
            0x001d, // monitor-enter v0
            0x001e, // monitor-exit v0
            0x000e, // return-void
        ];
        let _dir = anchor(&mut engine, &dex("method", 1, &clinit));
        crate::jni::install_jvm(&mut engine).unwrap();
        crate::jni::install_env(&mut engine).unwrap();
        let mirror = engine.intern_class("test/Class").unwrap();
        assert!(engine.java_methods.ids.is_empty());
        let id = query(&mut engine, "method", false).unwrap();
        assert_ne!(id, 0);
        assert_eq!(engine.java_methods.execution_steps, 4);
        assert_eq!(engine.java_methods.execution_depth, 0);
        assert_eq!(engine.java_methods.initialization_depth, 0);
        assert_eq!(
            engine.java_methods.classes["test/Class"].state,
            super::super::classes::State::Initialized
        );
        assert_eq!(engine.classes["test/Class"], mirror);
        assert!(!super::super::monitor::contended(&mut engine, mirror).unwrap());
        assert_eq!(crate::jni::pending(&engine), None);

        engine.java_methods.execution_steps = 0;
        assert_eq!(query(&mut engine, "method", false).unwrap(), id);
        assert_eq!(engine.java_methods.execution_steps, 0);
        assert_eq!(engine.java_methods.ids.len(), 1);
    }

    #[test]
    fn unsupported_class_initializer_prevents_publication_even_without_a_matching_method() {
        let mut engine = Engine::new().unwrap();
        // Resolve a Class literal before unsupported const-method-type v0, proto@0.
        let clinit = [0x001c, 0, 0x00ff, 0, 0x000e];
        let _dir = anchor(&mut engine, &dex("method", 1, &clinit));
        assert!(
            matches!(query(&mut engine,"method",false),Err(Error::UnsupportedJavaBytecode{method,opcode:0xff,..}) if method=="<clinit>")
        );
        assert!(engine.java_methods.ids.is_empty());
        assert_eq!(
            engine.java_methods.classes["test/Class"].state,
            super::super::classes::State::Uninitialized
        );
        assert!(query(&mut engine, "missing", false).is_err());
        assert!(engine.java_methods.ids.is_empty());
        assert_eq!(engine.java_methods.initialization_depth, 0);
    }
    #[test]
    fn alloc_object_preserves_a_failed_class_and_returns_null_with_pending_error() {
        use super::super::{archive, classes::State, constructors::throwable};
        let mut e = Engine::new().unwrap();
        let _dir = anchor(&mut e, &dex("method", 1, &[]));
        archive::ensure_loaded(&mut e, "test/Class").unwrap();
        let original = throwable::no_such_method(&mut e, "original").unwrap();
        let mirror = e.intern_class("test/Class").unwrap();
        e.java_methods.classes.get_mut("test/Class").unwrap().state = State::Erroneous(original);
        e.uc.reg_write(RegisterARM64::X1, mirror).unwrap();
        e.set_ret(42).unwrap();
        crate::jni::call(&mut e, 27).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        let error = crate::jni::pending(&e).unwrap();
        assert_eq!(
            e.java_instances.values[&error].class,
            "java/lang/NoClassDefFoundError"
        );
        assert_eq!(
            e.java_methods.classes["test/Class"].state,
            State::Erroneous(original)
        );
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|instance| instance.class == "test/Class"));
    }

    #[test]
    fn erroneous_class_method_queries_return_null_and_leave_the_failure_pending() {
        use super::super::{archive, classes::State, constructors::throwable};
        use crate::jni;
        let mut e = Engine::new().unwrap();
        let _dir = anchor(&mut e, &dex("method", 1, &[]));
        archive::ensure_loaded(&mut e, "test/Class").unwrap();
        let original = throwable::no_such_method(&mut e, "original").unwrap();
        e.java_methods.classes.get_mut("test/Class").unwrap().state = State::Erroneous(original);
        for is_static in [false, true] {
            e.set_ret(42).unwrap();
            assert_eq!(query(&mut e, "method", is_static).unwrap(), 0);
            assert!(e.java_methods.ids.is_empty());
            let error = jni::pending(&e).unwrap();
            assert_eq!(
                e.java_instances.values[&error].class,
                "java/lang/NoClassDefFoundError"
            );
            jni::call(&mut e, 15).unwrap();
            assert_eq!(e.reg(0).unwrap(), error);
            jni::call(&mut e, 17).unwrap();
            assert_eq!(jni::pending(&e), None);
            assert_eq!(
                e.java_methods.classes["test/Class"].state,
                State::Erroneous(original)
            );
        }
    }

    #[test]
    fn mirror_or_detached_dex_without_apk_anchor_cannot_generate_an_id() {
        let mut engine = Engine::new().unwrap();
        assert!(matches!(
            query(&mut engine, "method", false),
            Err(Error::JavaMethodUnavailable { .. })
        ));
        let source = Arc::new(
            super::super::source::Source::from_bytes("classes.dex".into(), dex("method", 1, &[]))
                .unwrap(),
        );
        let definition = source
            .dex()
            .unwrap()
            .class("Ltest/Class;")
            .unwrap()
            .unwrap();
        let mut class = super::super::classes::RuntimeClass::new(definition).unwrap();
        class.source = Some(source);
        engine
            .java_methods
            .classes
            .insert("test/Class".into(), class);
        assert!(query(&mut engine, "method", false).is_err());
        assert!(engine.java_methods.ids.is_empty());
    }
    #[test]
    fn method_lookup_uses_strict_mutf8_for_unicode_names_and_rejects_invalid_bytes() {
        let mut engine = Engine::new().unwrap();
        let _dir = anchor(&mut engine, &dex("数😀", 1, &[]));
        let id = query(&mut engine, "数😀", false).unwrap();
        assert_ne!(id, 0);
        let pointer = setup(&mut engine, "数😀", "()V");
        engine.write(pointer, &[0xf0, 0x9f, 0x98, 0x80, 0]).unwrap();
        assert!(matches!(
            crate::jni::call(&mut engine, 33),
            Err(Error::InvalidJavaMethod(_))
        ));
        setup(&mut engine, "数😀", "()V");
        engine.uc.reg_write(RegisterARM64::X2, 0).unwrap();
        assert!(crate::jni::call(&mut engine, 33).is_err());
        assert_eq!(engine.java_methods.ids.len(), 1);
        assert_eq!(query(&mut engine, "数😀", false).unwrap(), id);
    }
}

#[test]
fn bootstrap_lookup_rejects_the_opposite_method_kind() {
    let e = Engine::new().unwrap();
    for (owner, class) in &e.java_methods.classes {
        if class.source.is_some() {
            continue;
        }
        for method in &class.definition.methods {
            let wrong = Key {
                class: owner.clone(),
                name: method.name.clone(),
                descriptor: method.descriptor.clone(),
                is_static: method.access_flags & 8 == 0,
            };
            assert!(
                !bootstrap_method(&e, &wrong).unwrap(),
                "incorrect JNI lookup for {owner}.{}{}",
                method.name,
                method.descriptor
            );
        }
    }
}
