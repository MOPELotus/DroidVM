//! Minimal initialization shape for the initial Android 16 guest profile.
//! This does not register method IDs or implement Object methods/allocation.
mod application;
pub(super) mod array_map;
mod art_offsets;
pub(super) mod base64;
mod base_locale;
pub(super) mod character;
pub(super) mod charset;
pub(super) mod choreographer;
pub(super) use charset::table::mutation as hash_map;
mod class_not_found;
mod class_value;
pub(in crate::java) mod json_object;
pub(super) use class_value::new_default;
pub(super) mod activity_manager;
mod activity_thread;
mod asset_manager;
mod atomic_long;
mod attribution;
pub(super) mod binder;
pub(in crate::java) mod binder_holder;
mod binder_internal;
pub(super) mod blocking_queue;
pub(super) mod boolean;
pub(super) mod build;
mod build_version;
pub(super) mod bundle;
mod cleaner;
pub(super) mod color;
mod combined_queue;
mod compatibility;
pub(super) mod concurrent_map;
pub(super) mod configuration;
mod content_resolver;
mod context_params;
pub(super) mod cursor;
pub(in crate::java) mod cursor_window;
pub(super) mod date_time;
mod ddm_stage;
pub(super) mod display_adjustments;
mod display_metrics;
mod empty_collections;
pub(super) mod enum_access;
#[cfg(test)]
mod enum_tests;
pub(super) mod environment;
pub(super) mod executors;
mod file;
mod file_descriptor;
mod file_offsets;
#[cfg(test)]
mod file_tests;
pub(super) mod finalizers;
pub(super) mod handler;
mod instrumentation;
mod integer;
mod intent;
pub(super) mod intent_filter;
pub(crate) mod ipc_cache;
pub(super) mod launcher_callbacks;
pub(super) mod launcher_listener;
pub(super) mod local_activity;
mod locale;
pub(super) mod locale_list;
pub(crate) mod log;
mod long_sparse_array;
pub(super) mod looper;
pub(super) mod math_random;
pub(super) mod message;
pub(in crate::java) mod native_paint;
mod native_registry;
pub(super) mod paint;
mod parcelling;
pub(in crate::java) mod perfetto;
mod pools;
pub(super) mod process;
pub(super) mod process_name;
pub(super) mod properties;
pub(super) mod random;
mod rate_limiting_cache;
pub(super) mod read_write_lock;
pub(super) mod reentrant_lock;
pub(super) mod reference;
pub(super) mod reference_updater;
pub(in crate::java) mod regex_pattern;
pub(super) mod resource_collections;
mod resources;
mod resources_impl;
mod resources_manager;
pub(super) mod runtime;
pub(super) mod service;
mod service_manager;
mod skip_list;
mod system_cleaner;
mod time_styles;
pub(super) mod time_unit;
pub(super) mod trace;
mod transaction_executor;
mod typed_value;
pub(super) mod unmodifiable_map;
pub(super) mod uri_matcher;
mod user_handle;
use ipc_cache::user_profile_cache;
pub(super) use user_profile_cache::new_cache as new_user_profile_cache;
pub(super) mod calendar;
pub(super) mod cipher;
pub(super) mod digest;
pub(super) mod key_store;
pub(super) mod mac;
pub(super) mod number_format;
pub(super) mod providers;
pub(super) mod signature;
pub(super) mod time_zone;
mod user_manager_cache;
pub(super) mod uuid;
mod weak_map;
mod wide_number;
pub(super) mod work_source;
pub(super) use integer::cache::value_of;
mod invoke;
pub(super) mod provider;
pub(super) mod readers;
pub(super) mod settings;
pub(super) mod shapes;
pub(super) mod sqlite_configuration;
pub(super) mod sqlite_connection;
pub(super) mod sqlite_connection_pool;
pub(super) mod sqlite_database;
pub(crate) mod sqlite_debug;
pub(super) mod sqlite_global;
pub(super) mod sqlite_open_helper;
pub(super) mod sqlite_operation;
pub(super) mod sqlite_session;
pub(super) mod sqlite_statement;
mod sqlite_wal;
mod standard_streams;
pub(super) mod streams;
mod string;
mod synchronized_map;
mod system;
pub(super) mod text_utils;
mod thread;
mod thread_group;
#[cfg(test)]
mod thread_group_tests;
#[cfg(test)]
mod thread_tests;
mod unsafe_singleton;
pub(in crate::java) mod uri;
mod vm;
pub(super) mod widget_listeners;
use super::classes::{RuntimeClass, State};
use droidvm_apk::dex::{Class, Field};
use std::{collections::HashMap, sync::Arc};

fn instance_field(name: &str, descriptor: &str) -> Field {
    Field {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags: 0x82,
        is_static: false,
        initial_value: None,
        initial_value_explicit: false,
    }
}

pub(super) fn owns(name: &str) -> bool {
    name == "java/lang/Object" || shapes::owns(name)
}

pub(super) fn initial_classes() -> HashMap<String, RuntimeClass> {
    let mut classes = HashMap::from([("java/lang/Object".into(), object())]);
    for (name, class) in shapes::definitions() {
        assert!(
            classes.insert(name, class).is_none(),
            "duplicate bootstrap class"
        );
    }
    classes
}
pub(super) fn initialize(engine: &mut crate::Engine, name: &str) -> Result<bool, crate::Error> {
    shapes::initialize(engine, name)
}

pub(super) fn validate_object(e: &crate::Engine) -> Result<(), crate::Error> {
    use crate::Error;
    // Object's inventory is pinned separately in bootstrap.json.
    let class = e
        .java_methods
        .classes
        .get("java/lang/Object")
        .ok_or_else(|| Error::InvalidJavaMethod("missing Object declaration".into()))?;
    if class.source.is_some()
        || class.bootstrap_shape.is_some()
        || class.definition.name != "Ljava/lang/Object;"
        || class.definition.parent.is_some()
        || class.definition.access_flags != 1
        || class.definition.methods.len() != 3
        || !class.definition.methods.iter().any(|m| {
            m.name == "hashCode" && m.descriptor == "()I" && m.access_flags == 1 && m.code.is_none()
        })
        || !class.definition.methods.iter().any(|m| {
            m.name == "toString"
                && m.descriptor == "()Ljava/lang/String;"
                && m.access_flags == 1
                && m.code.is_none()
        })
        || !class.definition.methods.iter().any(|m| {
            m.name == "equals"
                && m.descriptor == super::object_equals::SIGNATURE
                && m.access_flags == 1
                && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "untrusted Object declaration".into(),
        ));
    }
    Ok(())
}

pub(super) fn class_query_declared(
    e: &crate::Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, crate::Error> {
    // Each arm keeps its exact descriptor. Merging them would accept a wrong
    // signature for an owner whose declared access flags happen to match.
    #[allow(clippy::match_same_arms)]
    let flags = match (owner, name, descriptor) {
        ("java/lang/Object", "hashCode", "()I")
        | ("java/lang/Object", "toString", "()Ljava/lang/String;")
        | ("java/lang/Object", "getClass", "()Ljava/lang/Class;") => {
            validate_object(e)?;
            return Ok(true);
        }
        ("java/lang/Class", "getSuperclass", "()Ljava/lang/Class;")
        | ("java/lang/Class", "newInstance", "()Ljava/lang/Object;")
        | ("java/lang/Class", "getClassLoader", "()Ljava/lang/ClassLoader;")
        | ("java/lang/Class", "getName" | "toString", "()Ljava/lang/String;")
        | ("java/lang/Class", "isPrimitive" | "isInterface", "()Z")
        | (
            "java/lang/Class",
            "getDeclaredConstructors" | "getConstructors",
            "()[Ljava/lang/reflect/Constructor;",
        )
        | ("java/lang/Class", "getDeclaredFields", "()[Ljava/lang/reflect/Field;")
        | ("java/lang/Class", "isAssignableFrom" | "isAnnotationPresent", "(Ljava/lang/Class;)Z")
        | (
            "java/lang/Class",
            "getAnnotation",
            "(Ljava/lang/Class;)Ljava/lang/annotation/Annotation;",
        )
        | (
            "java/lang/Class",
            "getDeclaredConstructor" | "getConstructor",
            "([Ljava/lang/Class;)Ljava/lang/reflect/Constructor;",
        )
        | (
            "java/lang/Class",
            "getDeclaredMethod" | "getMethod",
            "(Ljava/lang/String;[Ljava/lang/Class;)Ljava/lang/reflect/Method;",
        )
        | (
            "java/lang/Class",
            "getField" | "getDeclaredField",
            "(Ljava/lang/String;)Ljava/lang/reflect/Field;",
        )
        | (
            "java/lang/reflect/Constructor"
            | "java/lang/reflect/Method"
            | "java/lang/reflect/Field",
            "setAccessible",
            "(Z)V",
        )
        | (
            "java/lang/reflect/Constructor"
            | "java/lang/reflect/Method"
            | "java/lang/reflect/Field",
            "isAccessible",
            "()Z",
        )
        | ("java/lang/reflect/Field", "get", "(Ljava/lang/Object;)Ljava/lang/Object;")
        | ("java/lang/reflect/Field", "set", "(Ljava/lang/Object;Ljava/lang/Object;)V")
        | (
            "java/lang/reflect/Constructor",
            "newInstance",
            "([Ljava/lang/Object;)Ljava/lang/Object;",
        )
        | (
            "java/lang/reflect/Method",
            "invoke",
            "(Ljava/lang/Object;[Ljava/lang/Object;)Ljava/lang/Object;",
        ) => 17,
        ("java/lang/ClassLoader", "loadClass", "(Ljava/lang/String;)Ljava/lang/Class;") => 1025,
        _ => return Ok(false),
    };
    if !e.java_methods.classes.get(owner).is_some_and(|class| {
        class.source.is_none()
            && class.bootstrap_shape.is_some()
            && class.definition.name == format!("L{owner};")
            && class.definition.access_flags == flags
            && (name != "isAssignableFrom"
                || class.definition.methods.iter().any(|m| {
                    m.name == name
                        && m.descriptor == descriptor
                        && m.access_flags == 1
                        && m.code.is_none()
                }))
    }) {
        return Err(crate::Error::InvalidJavaMethod(format!(
            "untrusted {owner} declaration"
        )));
    }
    Ok(true)
}

pub(super) fn object() -> RuntimeClass {
    // Android's source removes the desktop JDK registerNatives static block.
    // No static fields or <clinit> remain; initialization uses the ordinary state machine.
    RuntimeClass {
        definition: Arc::new(Class {
            name: "Ljava/lang/Object;".into(),
            parent: None,
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![
                instance_field("shadow$_klass_", "Ljava/lang/Class;"),
                instance_field("shadow$_monitor_", "I"),
            ],
            methods: super::native_methods::definitions("java/lang/Object"),
        }),
        source: None,
        bootstrap_shape: None,
        state: State::Uninitialized,
        fields: HashMap::new(),
        static_values_applied: false,
        android_id: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, Error, RegisterARM64};
    #[test]
    fn root_shape_matches_pinned_source_evidence() {
        let record: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../profiles/android-36/bootstrap.json"
        ))
        .unwrap();
        assert_eq!(
            record["source_sha256"],
            "43ec675b826efa75ad7f5995043dce4123251a4c208d4c12ea3c65af255685d1"
        );
        assert_eq!(record["class"]["has_clinit"], false);
        let root = object();
        assert_eq!(root.state, State::Uninitialized);
        assert!(root.fields.is_empty());
        assert!(root.definition.parent.is_none());
        assert_eq!(root.definition.methods.len(), 3);
        let hash = &root.definition.methods[2];
        assert_eq!(hash.name, "hashCode");
        assert_eq!(hash.descriptor, "()I");
        assert_eq!(hash.access_flags, 1);
        assert!(hash.code.is_none());
        let text = &root.definition.methods[1];
        assert_eq!(text.name, "toString");
        assert_eq!(text.descriptor, "()Ljava/lang/String;");
        assert_eq!(text.access_flags, 1);
        assert!(text.code.is_none());
        let equals = &root.definition.methods[0];
        assert_eq!(equals.name, "equals");
        assert_eq!(equals.descriptor, super::super::object_equals::SIGNATURE);
        assert_eq!(equals.access_flags, 1);
        assert!(equals.code.is_none());
        for (field, expected) in root
            .definition
            .fields
            .iter()
            .zip(record["class"]["instance_fields"].as_array().unwrap())
        {
            assert_eq!(field.name, expected["name"]);
            assert_eq!(field.descriptor, expected["descriptor"]);
            assert_eq!(
                field.access_flags,
                expected["access_flags"].as_u64().unwrap() as u32
            );
            assert!(!field.is_static);
        }
    }
    #[test]
    fn bootstrap_is_initialized_normally_without_granting_method_ids() {
        let mut engine = Engine::new().unwrap();
        let root = "java/lang/Object";
        assert_eq!(
            engine.java_methods.classes[root].state,
            State::Uninitialized
        );
        super::super::classes::initialize_engine(&mut engine, root, 1).unwrap();
        assert_eq!(engine.java_methods.classes[root].state, State::Initialized);
        assert!(engine.java_methods.ids.is_empty());
        let class = engine.intern_class(root).unwrap();
        let name = engine.alloc_data(16, 8).unwrap();
        engine.write(name, b"undeclared\0").unwrap();
        let signature = engine.alloc_data(8, 8).unwrap();
        engine.write(signature, b"()I\0").unwrap();
        for (reg, value) in [
            (RegisterARM64::X1, class),
            (RegisterARM64::X2, name),
            (RegisterARM64::X3, signature),
        ] {
            engine.uc.reg_write(reg, value).unwrap();
        }
        assert!(matches!(
            crate::jni::call(&mut engine, 33),
            Err(Error::JavaMethodUnavailable { .. })
        ));
    }
}

pub(super) mod date_format;
