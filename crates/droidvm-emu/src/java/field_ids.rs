//! JNI field identity from loaded declarations, independent of bytecode access control.
use crate::{Engine, Error};
use std::collections::HashSet;
pub(super) mod access;
const ID_BASE: u64 = 0x2000_0000;
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Key {
    pub(in crate::java) owner: String,
    pub(in crate::java) name: String,
    pub(in crate::java) descriptor: String,
    pub(in crate::java) is_static: bool,
}
fn invalid(reason: &str) -> Error {
    Error::InvalidJavaField(reason.into())
}
// Android 16 `hiddenapi-flags.csv` classifies each member by its dex flag, not
// by its Java access flags: `art/runtime/hidden_api.cc`
// `ShouldDenyAccessToMember` returns early for `kAccPublicApi`, which
// `CreateRuntimeFlags_Impl` sets only for `ApiList::Value::kSdk`. A
// `public static final` field can still be blocked (`Ljava/lang/String;->EMPTY`)
// and a private one can still be allowed (`Ljava/lang/String;->count`), so the
// access flags are no substitute for the member list.
//
// This is the pinned `sdk` subset of that list for bootstrap classes. Every
// entry is `public-api,sdk,system-api,test-api` in the Android 16 release list
// whose `sha256` is
// `9102af02fe6ab68b92464bdff5e5b09f3bd62c65d1130aaf85d3296f17d38074`.
// A member outside this table stays denied: refusing a readable field is an
// explicit gap, while publishing an ID for a blocked one would report a result
// the real runtime rejects.
const PUBLIC_BOOTSTRAP_FIELDS: &[(&str, &str, &str, bool)] = &[
    (
        "android/content/pm/PackageInfo",
        "packageName",
        "Ljava/lang/String;",
        false,
    ),
    (
        "android/content/pm/PackageInfo",
        "versionName",
        "Ljava/lang/String;",
        false,
    ),
    ("android/content/pm/PackageInfo", "versionCode", "I", false),
    (
        "java/util/concurrent/locks/ReentrantLock",
        "serialVersionUID",
        "J",
        true,
    ),
    // TimeUnit constants additionally carry core-platform-api.
    (
        "java/util/concurrent/TimeUnit",
        "DAYS",
        "Ljava/util/concurrent/TimeUnit;",
        true,
    ),
    (
        "java/util/concurrent/TimeUnit",
        "HOURS",
        "Ljava/util/concurrent/TimeUnit;",
        true,
    ),
    (
        "java/util/concurrent/TimeUnit",
        "MICROSECONDS",
        "Ljava/util/concurrent/TimeUnit;",
        true,
    ),
    (
        "java/util/concurrent/TimeUnit",
        "MILLISECONDS",
        "Ljava/util/concurrent/TimeUnit;",
        true,
    ),
    (
        "java/util/concurrent/TimeUnit",
        "MINUTES",
        "Ljava/util/concurrent/TimeUnit;",
        true,
    ),
    (
        "java/util/concurrent/TimeUnit",
        "NANOSECONDS",
        "Ljava/util/concurrent/TimeUnit;",
        true,
    ),
    (
        "java/util/concurrent/TimeUnit",
        "SECONDS",
        "Ljava/util/concurrent/TimeUnit;",
        true,
    ),
    ("java/util/UUID", "serialVersionUID", "J", true),
    ("android/os/Process", "BLUETOOTH_UID", "I", true),
    ("android/os/Process", "FIRST_APPLICATION_UID", "I", true),
    ("android/os/Process", "INVALID_PID", "I", true),
    ("android/os/Process", "INVALID_UID", "I", true),
    ("android/os/Process", "LAST_APPLICATION_UID", "I", true),
    ("android/os/Process", "PHONE_UID", "I", true),
    ("android/os/Process", "ROOT_UID", "I", true),
    ("android/os/Process", "SHELL_UID", "I", true),
    ("android/os/Process", "SIGNAL_KILL", "I", true),
    ("android/os/Process", "SIGNAL_QUIT", "I", true),
    ("android/os/Process", "SIGNAL_USR1", "I", true),
    ("android/os/Process", "SYSTEM_UID", "I", true),
    ("android/os/Process", "THREAD_PRIORITY_AUDIO", "I", true),
    (
        "android/os/Process",
        "THREAD_PRIORITY_BACKGROUND",
        "I",
        true,
    ),
    ("android/os/Process", "THREAD_PRIORITY_DEFAULT", "I", true),
    ("android/os/Process", "THREAD_PRIORITY_DISPLAY", "I", true),
    (
        "android/os/Process",
        "THREAD_PRIORITY_FOREGROUND",
        "I",
        true,
    ),
    (
        "android/os/Process",
        "THREAD_PRIORITY_LESS_FAVORABLE",
        "I",
        true,
    ),
    ("android/os/Process", "THREAD_PRIORITY_LOWEST", "I", true),
    (
        "android/os/Process",
        "THREAD_PRIORITY_MORE_FAVORABLE",
        "I",
        true,
    ),
    (
        "android/os/Process",
        "THREAD_PRIORITY_URGENT_AUDIO",
        "I",
        true,
    ),
    (
        "android/os/Process",
        "THREAD_PRIORITY_URGENT_DISPLAY",
        "I",
        true,
    ),
    ("android/os/Process", "THREAD_PRIORITY_VIDEO", "I", true),
    ("android/os/Process", "WIFI_UID", "I", true),
    ("android/os/Build", "MODEL", "Ljava/lang/String;", true),
    (
        "android/os/Build",
        "MANUFACTURER",
        "Ljava/lang/String;",
        true,
    ),
    ("android/os/Build", "BRAND", "Ljava/lang/String;", true),
    ("android/os/Build", "DEVICE", "Ljava/lang/String;", true),
    ("android/os/Build", "BOARD", "Ljava/lang/String;", true),
    ("android/os/Build", "PRODUCT", "Ljava/lang/String;", true),
    ("android/os/Build", "HARDWARE", "Ljava/lang/String;", true),
    ("android/os/Build", "ID", "Ljava/lang/String;", true),
    ("android/os/Build", "TYPE", "Ljava/lang/String;", true),
    ("android/os/Build", "TAGS", "Ljava/lang/String;", true),
    (
        "android/os/Build",
        "FINGERPRINT",
        "Ljava/lang/String;",
        true,
    ),
    ("android/os/Build", "UNKNOWN", "Ljava/lang/String;", true),
    ("android/os/Build$VERSION", "SDK_INT", "I", true),
    (
        "android/os/Build$VERSION",
        "SDK",
        "Ljava/lang/String;",
        true,
    ),
    (
        "android/os/Build$VERSION",
        "RELEASE",
        "Ljava/lang/String;",
        true,
    ),
    (
        "android/os/Build$VERSION",
        "INCREMENTAL",
        "Ljava/lang/String;",
        true,
    ),
    (
        "android/content/pm/ApplicationInfo",
        "nativeLibraryDir",
        "Ljava/lang/String;",
        false,
    ),
    (
        "android/content/pm/ApplicationInfo",
        "targetSdkVersion",
        "I",
        false,
    ),
];

// True when the Android 16 member list classifies this bootstrap field as
// public API, so application JNI may resolve and read it.
fn public_bootstrap_field(owner: &str, name: &str, descriptor: &str, is_static: bool) -> bool {
    PUBLIC_BOOTSTRAP_FIELDS
        .iter()
        .any(|(class, field, ty, staticness)| {
            *class == owner && *field == name && *ty == descriptor && *staticness == is_static
        })
}

fn resolve_type(engine: &mut Engine, descriptor: &str) -> Result<(), Error> {
    let parsed = super::Descriptor::parse(&format!("(){descriptor}"))
        .map_err(|_| invalid("invalid JNI field descriptor"))?;
    let Some(mut ty) = parsed.result.as_ref() else {
        return Err(invalid("void is not a field type"));
    };
    while let super::Type::Array(_, leaf) = ty {
        ty = leaf;
    }
    if let super::Type::Object(class) = ty {
        super::archive::ensure_loaded(engine, class)?;
    }
    Ok(())
}
struct Search<'a> {
    name: &'a str,
    descriptor: &'a str,
    is_static: bool,
    active: HashSet<String>,
    visited: HashSet<String>,
}
impl Search<'_> {
    fn find(&mut self, engine: &mut Engine, owner: &str) -> Result<Option<Key>, Error> {
        if self.visited.contains(owner) {
            return Ok(None);
        }
        if self.active.len() >= 256
            || self.visited.len() >= 65536
            || !self.active.insert(owner.into())
        {
            return Err(invalid("cyclic or excessive JNI field hierarchy"));
        }
        let result = self.step(engine, owner);
        self.active.remove(owner);
        if result.is_ok() {
            self.visited.insert(owner.into());
        }
        result
    }
    fn step(&mut self, engine: &mut Engine, owner: &str) -> Result<Option<Key>, Error> {
        super::archive::ensure_loaded(engine, owner)?;
        let definition = engine.java_methods.classes[owner].definition.clone();
        if definition.name != format!("L{owner};")
            || (definition.parent.is_none() != (owner == "java/lang/Object"))
        {
            return Err(invalid("incomplete JNI field class hierarchy"));
        }
        for field in &definition.fields {
            if field.name == self.name && field.descriptor == self.descriptor {
                if field.is_static != (field.access_flags & 8 != 0) {
                    return Err(invalid("inconsistent JNI field declaration"));
                }
                if field.is_static == self.is_static {
                    if super::bootstrap::owns(owner)
                        && !public_bootstrap_field(
                            owner,
                            self.name,
                            self.descriptor,
                            self.is_static,
                        )
                    {
                        return Err(Error::JavaLinkingUnavailable(
                            "bootstrap JNI hidden-API field policy".into(),
                        ));
                    }
                    return Ok(Some(Key {
                        owner: owner.into(),
                        name: self.name.into(),
                        descriptor: self.descriptor.into(),
                        is_static: self.is_static,
                    }));
                }
            }
        }
        if self.is_static {
            for interface in &definition.interfaces {
                let interface = super::classes::name(interface)?;
                super::archive::ensure_loaded(engine, &interface)?;
                if engine.java_methods.classes[&interface]
                    .definition
                    .access_flags
                    & 0x200
                    == 0
                {
                    return Err(invalid("non-interface in JNI field interface list"));
                }
                if let Some(field) = self.find(engine, &interface)? {
                    return Ok(Some(field));
                }
            }
        }
        if let Some(parent) = &definition.parent {
            return self.find(engine, &super::classes::name(parent)?);
        }
        Ok(None)
    }
}
pub(crate) fn lookup(engine: &mut Engine, is_static: bool) -> Result<(), Error> {
    if crate::jni::pending(engine).is_some() {
        return Err(Error::JniContext(
            "JNI field lookup with pending exception".into(),
        ));
    }
    let class_pointer = engine.arg(0)?;
    let class = engine
        .classes
        .iter()
        .find(|(_, pointer)| **pointer == class_pointer)
        .map(|(class, _)| class.clone())
        .ok_or_else(|| invalid("unknown field lookup class reference"))?;
    let name_pointer = engine.arg(1)?;
    let signature_pointer = engine.arg(2)?;
    if name_pointer == 0 || signature_pointer == 0 {
        return Err(invalid("null field lookup name or signature"));
    }
    // ART FindFieldJNI initializes the queried class before resolving the type or searching.
    super::classes::initialize_engine(engine, &class, engine.current_tid)?;
    let name = super::lookup_text::read(engine, name_pointer, invalid)?;
    let descriptor = super::lookup_text::read(engine, signature_pointer, invalid)?;
    if name.is_empty() || name.contains(['.', ';', '[', '/', '<', '>', '\0']) {
        return Err(invalid("invalid JNI field name"));
    }
    resolve_type(engine, &descriptor)?;
    let mut search = Search {
        name: &name,
        descriptor: &descriptor,
        is_static,
        active: HashSet::new(),
        visited: HashSet::new(),
    };
    let Some(key) = search.find(engine, &class)? else {
        // Object's two Android shadow fields are pinned in full. Other SDK
        // shapes can omit fields, so a miss there is not evidence of absence.
        if search
            .visited
            .iter()
            .any(|owner| owner != "java/lang/Object" && super::bootstrap::owns(owner))
        {
            return Err(Error::JavaFieldUnavailable {
                class,
                name,
                descriptor,
                is_static,
            });
        }
        let message =
            format!(r#"no "{descriptor}" field "{name}" in class "L{class};" or its superclasses"#);
        let error = super::constructors::throwable::no_such_field(engine, &message)?;
        crate::jni::raise(engine, error)?;
        return engine.set_ret(0);
    };
    intern(engine, key, Engine::set_ret)
}

// UnixFileSystem_md.c initIDs resolves only File.path from a trusted boot
// library. This does not change application JNI hidden-API policy.
pub(super) fn init_file_path(engine: &mut Engine) -> Result<(), Error> {
    let owner = "java/io/File";
    let class = &engine.java_methods.classes[owner];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || !class.definition.fields.iter().any(|f| {
            !f.is_static
                && f.name == "path"
                && f.descriptor == "Ljava/lang/String;"
                && f.access_flags == 18
        })
    {
        return Err(invalid("untrusted File.path declaration"));
    }
    engine.intern_class(owner)?;
    super::classes::initialize_engine(engine, owner, engine.current_tid)?;
    resolve_type(engine, "Ljava/lang/String;")?;
    let key = Key {
        owner: owner.into(),
        name: "path".into(),
        descriptor: "Ljava/lang/String;".into(),
        is_static: false,
    };
    intern(engine, key, |_, _| Ok(()))
}

fn intern(
    engine: &mut Engine,
    key: Key,
    publish: impl FnOnce(&mut Engine, u64) -> Result<(), Error>,
) -> Result<(), Error> {
    if let Some(&id) = engine.java_methods.field_ids.get(&key) {
        return publish(engine, id);
    }
    if engine.java_methods.field_ids.len() >= 1024 * 1024 {
        return Err(invalid("JNI field ID resource limit"));
    }
    engine
        .java_methods
        .field_ids
        .try_reserve(1)
        .map_err(|_| invalid("host JNI field registry allocation failed"))?;
    engine
        .java_methods
        .field_keys
        .try_reserve(1)
        .map_err(|_| invalid("host JNI field index allocation failed"))?;
    let id = ID_BASE + engine.java_methods.field_keys.len() as u64;
    let key = std::sync::Arc::new(key);
    // Do not publish a new ID when the guest return register cannot be written.
    publish(engine, id)?;
    engine.java_methods.field_keys.push(key.clone());
    engine.java_methods.field_ids.insert(key, id);
    Ok(())
}

#[cfg(test)]
mod exception_tests;
#[cfg(test)]
mod primitive_tests;
#[cfg(test)]
mod reference_tests;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        java::{
            classes::{RuntimeClass, State},
            values::Value,
        },
        RegisterARM64,
    };
    use droidvm_apk::dex::{Class, Field, InitialValue, Method};
    pub(super) fn field(name: &str, descriptor: &str, flags: u32) -> Field {
        Field {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: flags,
            is_static: flags & 8 != 0,
            initial_value: if flags & 8 != 0 {
                Some(if descriptor == "I" {
                    InitialValue::Int(7)
                } else {
                    InitialValue::Null
                })
            } else {
                None
            },
            initial_value_explicit: flags & 8 != 0,
        }
    }
    pub(super) fn install(
        engine: &mut Engine,
        name: &str,
        parent: &str,
        interfaces: &[&str],
        flags: u32,
        fields: Vec<Field>,
    ) {
        let definition = Class {
            name: format!("L{name};"),
            parent: Some(format!("L{parent};")),
            interfaces: interfaces.iter().map(|name| format!("L{name};")).collect(),
            access_flags: flags,
            static_values_offset: 0,
            fields,
            methods: vec![],
        };
        engine
            .java_methods
            .classes
            .insert(name.into(), RuntimeClass::new(definition).unwrap());
    }
    fn cstr(engine: &mut Engine, text: &str) -> u64 {
        let mut bytes = droidvm_apk::mutf8::encode(&text.encode_utf16().collect::<Vec<_>>());
        bytes.push(0);
        let pointer = engine.alloc_data(bytes.len() as u64, 8).unwrap();
        engine.write(pointer, &bytes).unwrap();
        pointer
    }
    fn setup(engine: &mut Engine, class: &str, name: &str, descriptor: &str) -> (u64, u64) {
        let class = engine.intern_class(class).unwrap();
        let name = cstr(engine, name);
        let descriptor = cstr(engine, descriptor);
        for (register, value) in [
            (RegisterARM64::X1, class),
            (RegisterARM64::X2, name),
            (RegisterARM64::X3, descriptor),
        ] {
            engine.uc.reg_write(register, value).unwrap();
        }
        (name, descriptor)
    }
    pub(super) fn query(
        engine: &mut Engine,
        class: &str,
        name: &str,
        descriptor: &str,
        is_static: bool,
    ) -> Result<u64, Error> {
        setup(engine, class, name, descriptor);
        crate::jni::call(engine, if is_static { 144 } else { 94 })?;
        engine.reg(0)
    }
    fn assert_missing(e: &mut Engine, class: &str, name: &str, descriptor: &str, is_static: bool) {
        assert_eq!(query(e, class, name, descriptor, is_static).unwrap(), 0);
        let thrown = crate::jni::pending(e).unwrap();
        assert_eq!(
            e.java_instances.values[&thrown].class,
            "java/lang/NoSuchFieldError"
        );
        crate::jni::call(e, 17).unwrap();
    }
    #[test]
    fn jni_ids_follow_declaring_field_identity_visibility_kind_and_shadowing() {
        let mut engine = Engine::new().unwrap();
        install(
            &mut engine,
            "pkg/Base",
            "java/lang/Object",
            &[],
            1,
            vec![field("secret", "I", 2), field("value", "I", 8)],
        );
        install(
            &mut engine,
            "pkg/Child",
            "pkg/Base",
            &[],
            1,
            vec![field("value", "I", 1)],
        );
        let base = query(&mut engine, "pkg/Base", "secret", "I", false).unwrap();
        assert_eq!(
            query(&mut engine, "pkg/Child", "secret", "I", false).unwrap(),
            base
        ); // JNI permits application private fields
        let instance = query(&mut engine, "pkg/Child", "value", "I", false).unwrap();
        let inherited_static = query(&mut engine, "pkg/Child", "value", "I", true).unwrap();
        assert_ne!(instance, inherited_static);
        assert_ne!(base, instance);
        assert_eq!(
            query(&mut engine, "pkg/Base", "value", "I", true).unwrap(),
            inherited_static
        );
        assert_eq!(
            query(&mut engine, "pkg/Child", "value", "I", false).unwrap(),
            instance
        );
        assert_eq!(engine.java_methods.field_ids.len(), 3);
        assert_missing(&mut engine, "pkg/Base", "value", "I", false);
        assert_missing(&mut engine, "pkg/Child", "value", "J", false);
        assert_eq!(engine.java_methods.field_ids.len(), 3);
        assert_eq!(
            engine.java_methods.classes["pkg/Child"].state,
            State::Initialized
        );
        let cloned = engine.java_methods.clone();
        assert_eq!(cloned.field_ids, engine.java_methods.field_ids);
        let abi: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/android16-jni.json")).unwrap();
        assert_eq!(abi["slots"][94], "GetFieldID");
        assert_eq!(abi["slots"][144], "GetStaticFieldID");
    }
    #[test]
    fn static_interfaces_search_before_superclass_without_initializing_field_owner() {
        let mut engine = Engine::new().unwrap();
        install(
            &mut engine,
            "pkg/Root",
            "java/lang/Object",
            &[],
            0x601,
            vec![field("choice", "I", 25)],
        );
        install(
            &mut engine,
            "pkg/Left",
            "java/lang/Object",
            &["pkg/Root"],
            0x601,
            vec![],
        );
        install(
            &mut engine,
            "pkg/Right",
            "java/lang/Object",
            &["pkg/Root"],
            0x601,
            vec![field("choice", "I", 25)],
        );
        install(
            &mut engine,
            "pkg/Base",
            "java/lang/Object",
            &[],
            1,
            vec![field("choice", "I", 8)],
        );
        install(
            &mut engine,
            "pkg/Child",
            "pkg/Base",
            &["pkg/Left", "pkg/Right"],
            1,
            vec![],
        );
        let id = query(&mut engine, "pkg/Child", "choice", "I", true).unwrap();
        assert!(engine
            .java_methods
            .field_ids
            .iter()
            .any(|(key, value)| key.owner == "pkg/Root" && *value == id));
        for name in ["pkg/Root", "pkg/Left", "pkg/Right"] {
            assert_eq!(
                engine.java_methods.classes[name].state,
                State::Uninitialized
            );
        }
        assert_eq!(
            query(&mut engine, "pkg/Root", "choice", "I", true).unwrap(),
            id
        );
        assert_eq!(
            engine.java_methods.classes["pkg/Root"].state,
            State::Initialized
        );
        // A shared diamond is not a cycle.
        assert_missing(&mut engine, "pkg/Child", "missing", "I", true);
        assert_missing(&mut engine, "pkg/Child", "choice", "I", false);
        assert_eq!(engine.java_methods.field_ids.len(), 1);
    }
    #[test]
    fn queried_class_initializes_before_misses_and_types_resolve_without_initializing_them() {
        let mut engine = Engine::new().unwrap();
        install(
            &mut engine,
            "pkg/Holder",
            "java/lang/Object",
            &[],
            1,
            vec![
                field("marker", "I", 8),
                field("text", "[Ljava/lang/String;", 1),
                field("unknown", "Lmissing/Type;", 1),
            ],
        );
        assert_missing(&mut engine, "pkg/Holder", "absent", "I", false);
        assert_eq!(
            engine.java_methods.classes["pkg/Holder"].state,
            State::Initialized
        );
        assert_eq!(
            engine.java_methods.classes["pkg/Holder"].fields[&("marker".into(), "I".into())],
            Value::Int(7)
        );
        assert_ne!(
            query(
                &mut engine,
                "pkg/Holder",
                "text",
                "[Ljava/lang/String;",
                false
            )
            .unwrap(),
            0
        );
        assert_eq!(
            engine.java_methods.classes["java/lang/String"].state,
            State::Uninitialized
        );
        assert!(query(
            &mut engine,
            "pkg/Holder",
            "unknown",
            "Lmissing/Type;",
            false
        )
        .is_err());
        assert_eq!(engine.java_methods.field_ids.len(), 1);
        let class = engine.java_methods.classes.get_mut("pkg/Holder").unwrap();
        class.state = State::Uninitialized;
        std::sync::Arc::get_mut(&mut class.definition)
            .unwrap()
            .methods
            .push(Method {
                name: "<clinit>".into(),
                descriptor: "()V".into(),
                access_flags: 8,
                code: None,
            });
        assert!(matches!(
            query(
                &mut engine,
                "pkg/Holder",
                "text",
                "[Ljava/lang/String;",
                false
            ),
            Err(Error::JavaBytecodeExecutionUnavailable { .. })
        ));
        assert_eq!(engine.java_methods.field_ids.len(), 1);
        assert_eq!(engine.java_methods.initialization_depth, 0);
    }
    #[test]
    fn invalid_inputs_and_unavailable_initialization_never_publish_field_ids() {
        let mut engine = Engine::new().unwrap();
        install(
            &mut engine,
            "pkg/Holder",
            "java/lang/Object",
            &[],
            1,
            vec![field("字😀", "I", 1)],
        );
        assert_ne!(
            query(&mut engine, "pkg/Holder", "字😀", "I", false).unwrap(),
            0
        );
        for (name, descriptor) in [
            ("", "I"),
            ("bad/name", "I"),
            ("字😀", "V"),
            ("字😀", "(I)V"),
            ("字😀", "[V"),
        ] {
            assert!(query(&mut engine, "pkg/Holder", name, descriptor, false).is_err());
        }
        for (register, value) in [
            (RegisterARM64::X1, 0),
            (RegisterARM64::X1, 1),
            (RegisterARM64::X2, 0),
            (RegisterARM64::X3, 0),
        ] {
            setup(&mut engine, "pkg/Holder", "字😀", "I");
            engine.uc.reg_write(register, value).unwrap();
            assert!(crate::jni::call(&mut engine, 94).is_err());
        }
        let (pointer, _) = setup(&mut engine, "pkg/Holder", "字😀", "I");
        engine.write(pointer, &[0xf0, 0x9f, 0x98, 0x80, 0]).unwrap();
        assert!(crate::jni::call(&mut engine, 94).is_err()); // standard 4-byte UTF-8 is not MUTF-8
        let buffer = engine.alloc_data(4096, 8).unwrap();
        engine.write(buffer, &vec![65; 4096]).unwrap();
        setup(&mut engine, "pkg/Holder", "字😀", "I");
        engine.uc.reg_write(RegisterARM64::X2, buffer).unwrap();
        assert!(crate::jni::call(&mut engine, 94).is_err());
        assert_eq!(engine.java_methods.field_ids.len(), 1);
        assert!(matches!(
            query(&mut engine, "java/lang/String", "value", "[C", false),
            Err(Error::JavaFieldUnavailable { .. })
        ));
        assert!(matches!(
            query(&mut engine, "java/lang/String", "count", "I", false),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert!(matches!(
            query(&mut engine, "java/util/ArrayList", "size", "I", false),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(engine.java_methods.field_ids.len(), 1);
    }
    #[test]
    fn static_interface_cycles_are_errors_and_do_not_yield_placeholder_ids() {
        let mut engine = Engine::new().unwrap();
        install(
            &mut engine,
            "pkg/A",
            "java/lang/Object",
            &["pkg/B"],
            0x601,
            vec![],
        );
        install(
            &mut engine,
            "pkg/B",
            "java/lang/Object",
            &["pkg/A"],
            0x601,
            vec![],
        );
        assert!(
            matches!(query(&mut engine,"pkg/A","missing","I",true),Err(Error::InvalidJavaField(reason)) if reason.contains("cyclic"))
        );
        assert!(engine.java_methods.field_ids.is_empty());
    }
    #[test]
    fn jni_exposes_all_seven_units_but_not_the_values_array() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let owner = "java/util/concurrent/TimeUnit";
        for name in [
            "NANOSECONDS",
            "MICROSECONDS",
            "MILLISECONDS",
            "SECONDS",
            "MINUTES",
            "HOURS",
            "DAYS",
        ] {
            assert_ne!(
                query(&mut e, owner, name, "Ljava/util/concurrent/TimeUnit;", true).unwrap(),
                0
            );
        }
        assert!(query(
            &mut e,
            owner,
            "$VALUES",
            "[Ljava/util/concurrent/TimeUnit;",
            true
        )
        .is_err());
    }
    #[test]
    fn every_public_bootstrap_field_resolves_only_with_its_declared_kind() {
        let mut e = Engine::new().unwrap();
        e.properties = crate::properties::Store::device_fixture();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        for &(owner, name, descriptor, is_static) in PUBLIC_BOOTSTRAP_FIELDS {
            let id = query(&mut e, owner, name, descriptor, is_static).unwrap();
            assert_ne!(id, 0, "{owner}.{name} {descriptor}");
            assert!(
                matches!(
                    query(&mut e, owner, name, descriptor, !is_static),
                    Err(Error::JavaFieldUnavailable { .. })
                ),
                "wrong JNI field kind for {owner}.{name} {descriptor}"
            );
        }
    }

    #[test]
    fn only_members_classified_as_public_api_resolve_on_bootstrap_classes() {
        // Build$VERSION.SDK_INT is `public-api,sdk,system-api,test-api` in the
        // Android 16 member list, so ART resolves it for application JNI.
        let mut engine = Engine::new().unwrap();
        engine.properties = crate::properties::Store::device_fixture();
        let id = query(
            &mut engine,
            "android/os/Build$VERSION",
            "SDK_INT",
            "I",
            true,
        )
        .expect("public bootstrap field must resolve");
        assert_ne!(id, 0);
        // The value comes from the verified device profile, not a default.
        assert_eq!(
            engine.java_methods.classes["android/os/Build$VERSION"].fields
                [&("SDK_INT".into(), "I".into())],
            Value::Int(36)
        );
        // A field the member list blocks stays unavailable even though its
        // Java access flags are public static final.
        assert!(matches!(
            query(
                &mut engine,
                "java/lang/String",
                "EMPTY",
                "Ljava/lang/String;",
                true
            ),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        // The same class and name with a different staticness is a different
        // member and is not in the table. An instance lookup of a static
        // field misses the declaration entirely.
        assert!(matches!(
            query(
                &mut engine,
                "android/os/Build$VERSION",
                "SDK_INT",
                "I",
                false
            ),
            Err(Error::JavaFieldUnavailable { .. })
        ));
        // A non-bootstrap class is unaffected by the table.
        install(
            &mut engine,
            "pkg/Holder",
            "java/lang/Object",
            &[],
            1,
            vec![field("SDK_INT", "I", 9)],
        );
        assert_ne!(
            query(&mut engine, "pkg/Holder", "SDK_INT", "I", true).unwrap(),
            0
        );
    }
}
