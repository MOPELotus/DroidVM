//! Initialization ordering for source-verified class definitions.
//! Guest exceptions persist across attempts. Unsupported bytecode remains retryable.
mod interfaces;
use super::values::Value;
use crate::{Engine, Error};
use droidvm_apk::dex::Class;
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum State {
    Uninitialized,
    Initializing(u32),
    Erroneous(u64),
    FailureUnavailable,
    Initialized,
}

#[derive(Clone, Debug)]
pub(super) struct RuntimeClass {
    pub definition: Arc<Class>,
    pub source: Option<Arc<super::source::Source>>,
    pub bootstrap_shape: Option<super::bootstrap::shapes::Shape>,
    pub state: State,
    pub fields: HashMap<(String, String), Value>,
    pub static_values_applied: bool,
    // Host input stored on the Settings.System runtime class.
    pub android_id: Option<Arc<str>>,
}

fn package(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |(pkg, _)| pkg)
}
pub(super) fn same_package(a: &str, b: &str) -> bool {
    super::bootstrap::owns(a) == super::bootstrap::owns(b) && package(a) == package(b)
}

// A class may only extend a non-final class visible to its defining loader.
// Check each edge before the parent can run a class initializer.
pub(super) fn check_superclass(child: &str, parent: &str, flags: u32) -> Result<(), Error> {
    if flags & (0x200 | 0x10) != 0 || (flags & 1 == 0 && !same_package(child, parent)) {
        return Err(Error::InvalidJavaMethod(format!(
            "invalid or inaccessible superclass {parent} of {child}"
        )));
    }
    Ok(())
}

pub(super) fn name(descriptor: &str) -> Result<String, Error> {
    descriptor
        .strip_prefix('L')
        .and_then(|text| text.strip_suffix(';'))
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
        .ok_or_else(|| Error::InvalidJavaMethod("invalid class descriptor".into()))
}

impl RuntimeClass {
    pub fn declares_defaults(&self) -> bool {
        self.bootstrap_shape.as_ref().map_or_else(
            || {
                self.definition.methods.iter().any(|method| {
                    method.access_flags & (0x400 | 8 | 2) == 0 && !method.name.starts_with('<')
                })
            },
            |shape| shape.defaults,
        )
    }
    pub fn new(definition: Class) -> Result<Self, Error> {
        let mut fields = HashMap::new();
        for field in definition.fields.iter().filter(|field| field.is_static) {
            if field.initial_value.is_none() {
                return Err(Error::InvalidJavaMethod(
                    "missing static initial value".into(),
                ));
            }
            let value = Value::zero(&field.descriptor)?;
            if fields
                .insert((field.name.clone(), field.descriptor.clone()), value)
                .is_some()
            {
                return Err(Error::InvalidJavaMethod("duplicate static field".into()));
            }
        }
        Ok(Self {
            definition: Arc::new(definition),
            source: None,
            bootstrap_shape: None,
            state: State::Uninitialized,
            fields,
            static_values_applied: false,
            android_id: None,
        })
    }
}

pub(super) fn initialize_engine(engine: &mut Engine, class: &str, tid: u32) -> Result<(), Error> {
    initialize_inner(engine, class, tid, &mut HashSet::new())
}

fn initialize_inner(
    engine: &mut Engine,
    class: &str,
    tid: u32,
    path: &mut HashSet<String>,
) -> Result<(), Error> {
    if engine.java_methods.initialization_depth >= 128 {
        return Err(Error::InvalidJavaMethod(
            "class initialization nesting limit".into(),
        ));
    }
    engine.java_methods.initialization_depth += 1;
    let result = initialize_step(engine, class, tid, path);
    engine.java_methods.initialization_depth -= 1;
    result
}

fn initialize_step(
    engine: &mut Engine,
    class: &str,
    tid: u32,
    path: &mut HashSet<String>,
) -> Result<(), Error> {
    if path.len() >= 256 || !path.insert(class.into()) {
        return Err(Error::InvalidJavaMethod(
            "cyclic or excessive class hierarchy".into(),
        ));
    }
    super::archive::ensure_loaded(engine, class)?;
    let entry = engine
        .java_methods
        .classes
        .get_mut(class)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(class.into()))?;
    match entry.state {
        State::Initialized => {
            path.remove(class);
            return Ok(());
        }
        State::Initializing(owner) if owner == tid => {
            path.remove(class);
            return Ok(());
        }
        State::Initializing(owner) => {
            return Err(Error::JavaClassInitializationBlocked {
                class: class.into(),
                owner,
            })
        }
        State::Erroneous(cause) => {
            let object =
                super::constructors::throwable::initialization_error(engine, cause, Some(class))?;
            return Err(Error::UncaughtJavaException { object });
        }
        State::FailureUnavailable => {
            return Err(Error::JavaClassInitializationUnavailable(class.into()));
        }
        State::Uninitialized => {}
    }
    if entry.bootstrap_shape.as_ref().is_some_and(|shape| {
        use super::bootstrap::shapes::Initializer;
        matches!(shape.initializer, Initializer::Unavailable)
            || (matches!(shape.initializer, Initializer::System)
                && engine.java_property_plan.is_none())
    }) {
        return Err(Error::JavaClassInitializationUnavailable(class.into()));
    }
    entry.state = State::Initializing(tid);
    let definition = Arc::clone(&entry.definition);
    let result = (|| {
        // Direct interface initialization does not initialize its superclass or
        // superinterfaces. A class initializes its parent, then only those
        // interface ancestors which declare default methods.
        if definition.access_flags & 0x200 == 0 {
            if let Some(parent) = &definition.parent {
                let parent = name(parent)?;
                super::archive::ensure_loaded(engine, &parent)?;
                check_superclass(
                    class,
                    &parent,
                    engine.java_methods.classes[&parent].definition.access_flags,
                )?;
                initialize_inner(engine, &parent, tid, path)?;
            } else if class != "java/lang/Object" {
                return Err(Error::InvalidJavaMethod(
                    "only Object may lack a superclass".into(),
                ));
            }
            interfaces::initialize_defaults(engine, &definition.interfaces, tid, path)?;
        }
        if !engine.java_methods.classes[class].static_values_applied {
            let mut resolved = Vec::new();
            for field in definition
                .fields
                .iter()
                .filter(|field| field.is_static && field.initial_value_explicit)
            {
                let seed = field.initial_value.as_ref().ok_or_else(|| {
                    Error::InvalidJavaMethod("missing static initial value".into())
                })?;
                let value = Value::materialize(engine, class, seed)?;
                resolved.push(((field.name.clone(), field.descriptor.clone()), value));
            }
            let entry = engine.java_methods.classes.get_mut(class).unwrap();
            entry.fields.extend(resolved);
            entry.static_values_applied = true;
        }
        if !super::bootstrap::initialize(engine, class)? {
            if let Some(method) = definition
                .methods
                .iter()
                .find(|method| method.name == "<clinit>")
            {
                let source = engine.java_methods.classes[class].source.clone();
                super::bytecode::execute_with_source(
                    class,
                    method,
                    source.as_deref(),
                    Some(engine),
                )?;
            }
        }
        Ok(())
    })();
    path.remove(class);
    finish_initialization(engine, class, result)
}

fn finish_initialization(
    engine: &mut Engine,
    class: &str,
    result: Result<(), Error>,
) -> Result<(), Error> {
    let state = match result {
        Ok(()) => State::Initialized,
        Err(Error::UncaughtJavaException { object }) => {
            // Never replay a completed throw, even if its wrapper needs a
            // managed stack trace the VM cannot yet represent.
            engine.java_methods.classes.get_mut(class).unwrap().state = State::FailureUnavailable;
            let object =
                super::constructors::throwable::initialization_error(engine, object, None)?;
            engine.java_methods.classes.get_mut(class).unwrap().state = State::Erroneous(object);
            return Err(Error::UncaughtJavaException { object });
        }
        Err(_) => State::Uninitialized,
    };
    engine.java_methods.classes.get_mut(class).unwrap().state = state;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use droidvm_apk::dex::{InitialValue, Method};
    fn initialize(
        classes: &mut HashMap<String, RuntimeClass>,
        class: &str,
        tid: u32,
    ) -> Result<(), Error> {
        let mut engine = Engine::new().unwrap();
        engine.java_methods.classes = std::mem::take(classes);
        let result = initialize_engine(&mut engine, class, tid);
        *classes = std::mem::take(&mut engine.java_methods.classes);
        result
    }
    fn class(name: &str, parent: Option<&str>) -> RuntimeClass {
        RuntimeClass::new(Class {
            name: format!("L{name};"),
            parent: parent.map(|p| format!("L{p};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![],
        })
        .unwrap()
    }
    #[test]
    fn string_seeds_become_shared_references_only_during_initialization() {
        use droidvm_apk::dex::Field;
        let mut child = class("Child", Some("java/lang/Object"));
        let definition = Arc::get_mut(&mut child.definition).unwrap();
        for name in ["first", "second"] {
            definition.fields.push(Field {
                name: name.into(),
                descriptor: "Ljava/lang/String;".into(),
                access_flags: 8,
                is_static: true,
                initial_value: Some(InitialValue::String {
                    utf16: vec![65, 0, 0xd800],
                    text: None,
                }),
                initial_value_explicit: true,
            });
        }
        let child = RuntimeClass::new(Arc::try_unwrap(child.definition).unwrap()).unwrap();
        assert!(child.fields.values().all(|v| *v == Value::Reference(0)));
        let mut engine = Engine::new().unwrap();
        engine.java_methods.classes.insert("Child".into(), child);
        let canonical = engine.intern_utf16_string(&[65, 0, 0xd800]).unwrap();
        initialize_engine(&mut engine, "Child", 1).unwrap();
        let child = &engine.java_methods.classes["Child"];
        assert_eq!(child.state, State::Initialized);
        assert!(child.static_values_applied);
        assert!(child
            .fields
            .values()
            .all(|v| *v == Value::Reference(canonical)));
        assert_eq!(
            engine.java_methods.classes["java/lang/Object"].state,
            State::Initialized
        );
        initialize_engine(&mut engine, "Child", 1).unwrap();
    }

    fn seeded_child(fields: Vec<droidvm_apk::dex::Field>) -> RuntimeClass {
        RuntimeClass::new(Class {
            name: "LChild;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields,
            methods: vec![],
        })
        .unwrap()
    }
    fn field(
        name: &str,
        descriptor: &str,
        seed: InitialValue,
        explicit: bool,
    ) -> droidvm_apk::dex::Field {
        droidvm_apk::dex::Field {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 8,
            is_static: true,
            initial_value: Some(seed),
            initial_value_explicit: explicit,
        }
    }
    #[test]
    fn encoded_values_wait_for_parent_and_omitted_fields_are_not_reassigned() {
        let mut engine = Engine::new().unwrap();
        engine.java_methods.classes.remove("java/lang/Object");
        let mut child = seeded_child(vec![
            field("delay", "J", InitialValue::Long(5000), true),
            field("count", "I", InitialValue::Int(0), false),
        ]);
        assert_eq!(child.fields[&("delay".into(), "J".into())], Value::Long(0));
        // An earlier initialization dependency can write a field omitted from encoded values.
        child
            .fields
            .insert(("count".into(), "I".into()), Value::Int(9));
        engine.java_methods.classes.insert("Child".into(), child);
        assert!(initialize_engine(&mut engine, "Child", 1).is_err());
        assert!(!engine.java_methods.classes["Child"].static_values_applied);
        assert_eq!(
            engine.java_methods.classes["Child"].fields[&("delay".into(), "J".into())],
            Value::Long(0)
        );
        engine
            .java_methods
            .classes
            .insert("java/lang/Object".into(), super::super::bootstrap::object());
        initialize_engine(&mut engine, "Child", 1).unwrap();
        assert_eq!(
            engine.java_methods.classes["Child"].fields[&("delay".into(), "J".into())],
            Value::Long(5000)
        );
        assert_eq!(
            engine.java_methods.classes["Child"].fields[&("count".into(), "I".into())],
            Value::Int(9)
        );
    }
    #[test]
    fn missing_clinit_backend_preserves_materialized_values_without_claiming_success() {
        let mut child = seeded_child(vec![field(
            "text",
            "Ljava/lang/String;",
            InitialValue::String {
                utf16: vec![65],
                text: Some("A".into()),
            },
            true,
        )]);
        Arc::get_mut(&mut child.definition)
            .unwrap()
            .methods
            .push(Method {
                name: "<clinit>".into(),
                descriptor: "()V".into(),
                access_flags: 8,
                code: None,
            });
        let mut engine = Engine::new().unwrap();
        engine.java_methods.classes.insert("Child".into(), child);
        assert!(matches!(
            initialize_engine(&mut engine, "Child", 1),
            Err(Error::JavaBytecodeExecutionUnavailable { .. })
        ));
        let canonical = engine.intern_utf16_string(&[65]).unwrap();
        let key = ("text".into(), "Ljava/lang/String;".into());
        let child = engine.java_methods.classes.get_mut("Child").unwrap();
        assert_eq!(child.fields[&key], Value::Reference(canonical));
        assert_eq!(child.state, State::Uninitialized);
        assert!(child.static_values_applied);
        child.fields.insert(key.clone(), Value::Reference(0));
        assert!(initialize_engine(&mut engine, "Child", 1).is_err());
        assert_eq!(
            engine.java_methods.classes["Child"].fields[&key],
            Value::Reference(0)
        );
    }
    #[test]
    fn unresolved_class_constant_does_not_publish_a_partial_field_batch() {
        let child = seeded_child(vec![
            field("number", "I", InitialValue::Int(42), true),
            field(
                "type",
                "Ljava/lang/Class;",
                InitialValue::Type("LMissing;".into()),
                true,
            ),
        ]);
        let mut engine = Engine::new().unwrap();
        engine.java_methods.classes.insert("Child".into(), child);
        assert!(initialize_engine(&mut engine, "Child", 1).is_err());
        let child = &engine.java_methods.classes["Child"];
        assert!(!child.static_values_applied);
        assert_eq!(child.state, State::Uninitialized);
        assert_eq!(child.fields[&("number".into(), "I".into())], Value::Int(0));
        assert_eq!(
            child.fields[&("type".into(), "Ljava/lang/Class;".into())],
            Value::Reference(0)
        );
    }
    #[test]
    fn child_caches_its_own_failure_when_a_parent_was_already_erroneous() {
        let mut e = Engine::new().unwrap();
        let cause = crate::java::constructors::throwable::no_such_method(&mut e, "parent").unwrap();
        let mut parent = class("Parent", Some("java/lang/Object"));
        parent.state = State::Erroneous(cause);
        e.java_methods.classes.insert("Parent".into(), parent);
        e.java_methods
            .classes
            .insert("Child".into(), class("Child", Some("Parent")));
        let tid = e.current_tid;
        let mut previous = cause;
        for expected_name in ["Parent", "Child"] {
            let Err(Error::UncaughtJavaException { object }) =
                initialize_engine(&mut e, "Child", tid)
            else {
                panic!("expected initialization failure");
            };
            let failure = &e.java_instances.values[&object];
            assert_eq!(failure.class, "java/lang/NoClassDefFoundError");
            let get = |key: &str, desc: &str| {
                let Value::Reference(id) =
                    failure.fields[&("java/lang/Throwable".into(), key.into(), desc.into())]
                else {
                    panic!("expected reference");
                };
                id
            };
            assert_eq!(get("cause", "Ljava/lang/Throwable;"), previous);
            let message = get("detailMessage", "Ljava/lang/String;");
            assert_eq!(
                crate::strings::contents(&e, message).unwrap().as_ref(),
                expected_name.encode_utf16().collect::<Vec<_>>()
            );
            assert_eq!(
                e.java_methods.classes["Parent"].state,
                State::Erroneous(cause)
            );
            assert_eq!(
                e.java_methods.classes["Child"].state,
                State::Erroneous(if expected_name == "Parent" {
                    object
                } else {
                    previous
                })
            );
            assert!(!e.java_methods.classes["Child"].static_values_applied);
            assert_eq!(e.java_methods.initialization_depth, 0);
            previous = object;
        }
    }

    #[test]
    fn invalid_parent_edges_do_not_run_initializers_or_publish_static_values() {
        for (child, parent, flags) in [
            ("pkg/Child", "pkg/Final", 0x11),
            ("pkg/Child", "pkg/Interface", 0x601),
            ("pkg/Child", "other/Hidden", 0),
            // Matching text alone cannot grant package access across loaders.
            ("java/lang/Child", "java/lang/Number", 0x400),
        ] {
            let mut base = class(parent, Some("java/lang/Object"));
            Arc::get_mut(&mut base.definition).unwrap().access_flags = flags;
            let mut classes = HashMap::from([
                ("java/lang/Object".into(), class("java/lang/Object", None)),
                (parent.into(), base),
                (child.into(), class(child, Some(parent))),
            ]);
            assert!(matches!(
                initialize(&mut classes, child, 1),
                Err(Error::InvalidJavaMethod(_))
            ));
            assert!(classes
                .values()
                .all(|entry| entry.state == State::Uninitialized && !entry.static_values_applied));
        }
    }

    #[test]
    fn package_private_abstract_parent_in_the_same_loader_can_initialize() {
        let mut base = class("pkg/Parent", Some("java/lang/Object"));
        Arc::get_mut(&mut base.definition).unwrap().access_flags = 0x400;
        let mut classes = HashMap::from([
            ("java/lang/Object".into(), class("java/lang/Object", None)),
            ("pkg/Parent".into(), base),
            ("pkg/Child".into(), class("pkg/Child", Some("pkg/Parent"))),
        ]);
        initialize(&mut classes, "pkg/Child", 1).unwrap();
        assert!(classes
            .values()
            .all(|entry| entry.state == State::Initialized));
    }

    #[test]
    fn empty_initializers_follow_superclasses_and_repeat_safely() {
        let mut classes = HashMap::from([
            ("java/lang/Object".into(), class("java/lang/Object", None)),
            ("Child".into(), class("Child", Some("java/lang/Object"))),
        ]);
        initialize(&mut classes, "Child", 1).unwrap();
        assert_eq!(classes["java/lang/Object"].state, State::Initialized);
        assert_eq!(classes["Child"].state, State::Initialized);
        initialize(&mut classes, "Child", 1).unwrap();
    }
    #[test]
    fn reentrancy_is_thread_specific_and_foreign_thread_requires_wait() {
        let mut entry = class("java/lang/Object", None);
        entry.state = State::Initializing(1);
        let mut classes = HashMap::from([("java/lang/Object".into(), entry)]);
        initialize(&mut classes, "java/lang/Object", 1).unwrap();
        assert_eq!(classes["java/lang/Object"].state, State::Initializing(1));
        assert!(matches!(
            initialize(&mut classes, "java/lang/Object", 2),
            Err(Error::JavaClassInitializationBlocked { owner: 1, .. })
        ));
    }
    #[test]
    fn missing_code_backend_does_not_mark_child_initialized() {
        let mut child = class("Child", Some("java/lang/Object"));
        child.definition = Arc::new(Class {
            methods: vec![Method {
                name: "<clinit>".into(),
                descriptor: "()V".into(),
                access_flags: 8,
                code: None,
            }],
            name: "LChild;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
        });
        let mut classes = HashMap::from([
            ("java/lang/Object".into(), class("java/lang/Object", None)),
            ("Child".into(), child),
        ]);
        assert!(matches!(
            initialize(&mut classes, "Child", 1),
            Err(Error::JavaBytecodeExecutionUnavailable { .. })
        ));
        assert_eq!(classes["Child"].state, State::Uninitialized);
        assert_eq!(classes["java/lang/Object"].state, State::Initialized);
    }
    #[test]
    fn initialization_nesting_limit_unwinds_states_and_depth() {
        let mut engine = Engine::new().unwrap();
        for index in 0..130 {
            let name = format!("C{index}");
            let parent = if index == 0 {
                "java/lang/Object".into()
            } else {
                format!("C{}", index - 1)
            };
            engine
                .java_methods
                .classes
                .insert(name.clone(), class(&name, Some(&parent)));
        }
        assert!(
            matches!(initialize_engine(&mut engine, "C129", 1), Err(Error::InvalidJavaMethod(message)) if message.contains("nesting limit"))
        );
        assert_eq!(engine.java_methods.initialization_depth, 0);
        assert!(engine
            .java_methods
            .classes
            .values()
            .all(|class| class.state == State::Uninitialized));
        initialize_engine(&mut engine, "java/lang/Object", 1).unwrap();
        assert_eq!(engine.java_methods.initialization_depth, 0);
    }
    #[test]
    fn superclass_cycles_and_missing_definitions_fail_closed() {
        let mut classes = HashMap::from([
            ("A".into(), class("A", Some("B"))),
            ("B".into(), class("B", Some("A"))),
        ]);
        assert!(matches!(
            initialize(&mut classes, "A", 1),
            Err(Error::InvalidJavaMethod(_))
        ));
        assert!(classes
            .values()
            .all(|entry| entry.state == State::Uninitialized));
        classes.remove("B");
        assert!(matches!(
            initialize(&mut classes, "A", 1),
            Err(Error::JavaClassInitializationUnavailable(_))
        ));
        assert_eq!(classes["A"].state, State::Uninitialized);
    }
}
