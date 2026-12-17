//! Default-method interface initialization in declaration order, ancestors first.
use crate::{Engine, Error};
use std::collections::HashSet;

#[derive(Default)]
struct Walk {
    visited: HashSet<String>,
    active: HashSet<String>,
}
impl Walk {
    fn visit(
        &mut self,
        engine: &mut Engine,
        interface: &str,
        tid: u32,
        class_path: &mut HashSet<String>,
    ) -> Result<(), Error> {
        if self.visited.contains(interface) {
            return Ok(());
        }
        if engine.java_methods.initialization_depth >= 128 {
            return Err(Error::InvalidJavaMethod(
                "interface initialization nesting limit".into(),
            ));
        }
        engine.java_methods.initialization_depth += 1;
        let result = self.visit_step(engine, interface, tid, class_path);
        engine.java_methods.initialization_depth -= 1;
        result
    }
    fn visit_step(
        &mut self,
        engine: &mut Engine,
        interface: &str,
        tid: u32,
        class_path: &mut HashSet<String>,
    ) -> Result<(), Error> {
        if self.visited.contains(interface) {
            return Ok(());
        }
        if self.active.len() >= 128
            || self.visited.len() >= 4096
            || !self.active.insert(interface.into())
        {
            return Err(Error::InvalidJavaMethod(
                "cyclic or excessive interface initialization graph".into(),
            ));
        }
        let result = (|| {
            super::super::archive::ensure_loaded(engine, interface)?;
            let definition = engine.java_methods.classes[interface].definition.clone();
            if definition.access_flags & 0x200 == 0 {
                return Err(Error::InvalidJavaMethod(
                    "non-interface in interface hierarchy".into(),
                ));
            }
            for parent in &definition.interfaces {
                self.visit(engine, &super::name(parent)?, tid, class_path)?;
            }
            // Private instance helpers, static methods and abstract declarations do
            // not make an interface a default-method initialization dependency.
            if engine.java_methods.classes[interface].declares_defaults() {
                super::initialize_inner(engine, interface, tid, class_path)?;
            }
            Ok(())
        })();
        self.active.remove(interface);
        if result.is_ok() {
            self.visited.insert(interface.into());
        }
        result
    }
}

pub(super) fn initialize_defaults(
    engine: &mut Engine,
    interfaces: &[String],
    tid: u32,
    class_path: &mut HashSet<String>,
) -> Result<(), Error> {
    let mut walk = Walk::default();
    for descriptor in interfaces {
        walk.visit(engine, &super::name(descriptor)?, tid, class_path)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::super::{RuntimeClass, State};
    use super::*;
    use droidvm_apk::dex::{Class, Code, Field, InitialValue, Method};
    fn method(name: &str, flags: u32) -> Method {
        Method {
            name: name.into(),
            descriptor: "()V".into(),
            access_flags: flags,
            code: (flags & 0x400 == 0).then(|| Code {
                registers: u16::from(flags & 8 == 0),
                incoming: u16::from(flags & 8 == 0),
                outgoing: 0,
                tries: 0,
                exceptions: None,
                units: vec![0x0e],
            }),
        }
    }
    fn definition(name: &str, is_interface: bool, parents: &[&str], default: bool) -> Class {
        Class {
            name: format!("L{name};"),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: parents.iter().map(|name| format!("L{name};")).collect(),
            access_flags: if is_interface { 0x601 } else { 1 },
            static_values_offset: 0,
            fields: vec![],
            methods: if default {
                vec![method("run", 1)]
            } else {
                vec![]
            },
        }
    }
    fn install(engine: &mut Engine, class: Class) {
        engine.java_methods.classes.insert(
            super::super::name(&class.name).unwrap(),
            RuntimeClass::new(class).unwrap(),
        );
    }
    fn init(engine: &mut Engine, name: &str) -> Result<(), Error> {
        super::super::initialize_engine(engine, name, 1)
    }
    #[test]
    fn abstract_static_and_private_methods_do_not_initialize_marker_interfaces() {
        let mut engine = Engine::new().unwrap();
        let mut marker = definition("Marker", true, &[], false);
        marker.methods = vec![
            method("abstractCall", 0x401),
            method("staticCall", 9),
            method("privateCall", 2),
        ];
        let mut clinit = method("<clinit>", 8);
        clinit.code = None;
        marker.methods.push(clinit);
        install(&mut engine, marker);
        install(&mut engine, definition("Child", false, &["Marker"], false));
        init(&mut engine, "Child").unwrap();
        assert_eq!(
            engine.java_methods.classes["Child"].state,
            State::Initialized
        );
        assert_eq!(
            engine.java_methods.classes["Marker"].state,
            State::Uninitialized
        );
        assert_eq!(
            engine.java_methods.classes["java/lang/Object"].state,
            State::Initialized
        );
    }
    #[test]
    fn direct_interface_initialization_does_not_initialize_parents_or_object() {
        let mut engine = Engine::new().unwrap();
        let mut parent = definition("Parent", true, &[], true);
        let mut clinit = method("<clinit>", 8);
        clinit.code = None;
        parent.methods.push(clinit);
        install(&mut engine, parent);
        install(&mut engine, definition("Child", true, &["Parent"], false));
        init(&mut engine, "Child").unwrap();
        assert_eq!(
            engine.java_methods.classes["Child"].state,
            State::Initialized
        );
        assert_eq!(
            engine.java_methods.classes["Parent"].state,
            State::Uninitialized
        );
        assert_eq!(
            engine.java_methods.classes["java/lang/Object"].state,
            State::Uninitialized
        );
        // Direct initialization of Child did not recursively initialize Parent;
        // a later implementing class must still walk through Child to Parent.
        install(
            &mut engine,
            definition("Implementor", false, &["Child"], false),
        );
        assert!(
            matches!(init(&mut engine, "Implementor"), Err(Error::JavaBytecodeExecutionUnavailable {class, ..}) if class == "Parent")
        );
        assert_eq!(
            engine.java_methods.classes["Child"].state,
            State::Initialized
        );
        assert_eq!(
            engine.java_methods.classes["Implementor"].state,
            State::Uninitialized
        );
    }
    #[test]
    fn diamond_traverses_marker_ancestors_and_does_not_repeat_initialized_defaults() {
        let mut engine = Engine::new().unwrap();
        let mut base = definition("Base", true, &[], true);
        base.fields.push(Field {
            name: "value".into(),
            descriptor: "I".into(),
            access_flags: 25,
            is_static: true,
            initial_value: Some(InitialValue::Int(1)),
            initial_value_explicit: true,
        });
        install(&mut engine, base);
        install(&mut engine, definition("Left", true, &["Base"], false));
        install(&mut engine, definition("Right", true, &["Base"], true));
        install(
            &mut engine,
            definition("Child", false, &["Left", "Right"], false),
        );
        init(&mut engine, "Child").unwrap();
        for name in ["Base", "Right", "Child"] {
            assert_eq!(engine.java_methods.classes[name].state, State::Initialized);
        }
        assert_eq!(
            engine.java_methods.classes["Left"].state,
            State::Uninitialized
        );
        let key = ("value".into(), "I".into());
        engine
            .java_methods
            .classes
            .get_mut("Base")
            .unwrap()
            .fields
            .insert(key.clone(), super::super::Value::Int(9));
        install(
            &mut engine,
            definition("Other", false, &["Right", "Left"], false),
        );
        init(&mut engine, "Other").unwrap();
        assert_eq!(
            engine.java_methods.classes["Base"].fields[&key],
            super::super::Value::Int(9)
        );
    }
    #[test]
    fn declaration_order_and_missing_backend_preserve_prior_initialization() {
        let mut engine = Engine::new().unwrap();
        install(&mut engine, definition("Ancestor", true, &[], true));
        let mut first = definition("First", true, &["Ancestor"], true);
        let mut clinit = method("<clinit>", 8);
        // Complete const-method-type encoding; execution remains unavailable.
        clinit.code.as_mut().unwrap().registers = 1;
        clinit.code.as_mut().unwrap().units = vec![0x00ff, 0];
        first.methods.push(clinit);
        install(&mut engine, first);
        let mut second = definition("Second", true, &[], true);
        let mut clinit = method("<clinit>", 8);
        clinit.code = None;
        second.methods.push(clinit);
        install(&mut engine, second);
        install(
            &mut engine,
            definition("Child", false, &["First", "Second"], false),
        );
        assert!(
            matches!(init(&mut engine, "Child"), Err(Error::UnsupportedJavaBytecode {class, ..}) if class == "First")
        );
        assert_eq!(
            engine.java_methods.classes["Ancestor"].state,
            State::Initialized
        );
        for name in ["Child", "First", "Second"] {
            assert_eq!(
                engine.java_methods.classes[name].state,
                State::Uninitialized
            );
        }
        assert_eq!(engine.java_methods.initialization_depth, 0);
    }
    #[test]
    fn malformed_missing_and_cyclic_interface_graphs_do_not_initialize_the_class() {
        for scenario in 0..4 {
            let mut engine = Engine::new().unwrap();
            install(&mut engine, definition("Child", false, &["First"], false));
            match scenario {
                0 => {}
                1 => install(&mut engine, definition("First", false, &[], false)),
                2 => {
                    install(&mut engine, definition("First", true, &["Second"], false));
                    install(&mut engine, definition("Second", true, &["First"], false));
                }
                _ => {
                    install(&mut engine, definition("First", true, &[], false));
                    let child = engine.java_methods.classes.get_mut("Child").unwrap();
                    std::sync::Arc::get_mut(&mut child.definition)
                        .unwrap()
                        .parent = Some("LFirst;".into());
                }
            }
            assert!(init(&mut engine, "Child").is_err());
            assert_eq!(
                engine.java_methods.classes["Child"].state,
                State::Uninitialized
            );
            assert_eq!(engine.java_methods.initialization_depth, 0);
        }
    }
    #[test]
    fn interface_depth_limit_unwinds_the_shared_initialization_budget() {
        let mut engine = Engine::new().unwrap();
        for index in 0..130 {
            let name = format!("I{index}");
            let parents = if index == 0 {
                vec![]
            } else {
                vec![format!("I{}", index - 1)]
            };
            let references: Vec<&str> = parents.iter().map(String::as_str).collect();
            install(&mut engine, definition(&name, true, &references, false));
        }
        install(&mut engine, definition("Child", false, &["I129"], false));
        assert!(
            matches!(init(&mut engine, "Child"), Err(Error::InvalidJavaMethod(message)) if message.contains("nesting limit"))
        );
        assert_eq!(engine.java_methods.initialization_depth, 0);
        assert_eq!(
            engine.java_methods.classes["Child"].state,
            State::Uninitialized
        );
        for index in 0..130 {
            assert_eq!(
                engine.java_methods.classes[&format!("I{index}")].state,
                State::Uninitialized
            );
        }
    }
    #[test]
    fn default_interface_thread_wait_does_not_turn_into_class_success() {
        let mut engine = Engine::new().unwrap();
        install(&mut engine, definition("Default", true, &[], true));
        engine
            .java_methods
            .classes
            .get_mut("Default")
            .unwrap()
            .state = State::Initializing(2);
        install(&mut engine, definition("Child", false, &["Default"], false));
        assert!(matches!(
            init(&mut engine, "Child"),
            Err(Error::JavaClassInitializationBlocked { owner: 2, .. })
        ));
        assert_eq!(
            engine.java_methods.classes["Default"].state,
            State::Initializing(2)
        );
        assert_eq!(
            engine.java_methods.classes["Child"].state,
            State::Uninitialized
        );
        assert_eq!(engine.java_methods.initialization_depth, 0);
    }
}
