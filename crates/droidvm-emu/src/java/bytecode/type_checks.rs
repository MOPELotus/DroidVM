//! DEX 21c check-cast and 22c instance-of. Android 16 ART
//! `interpreter_switch_impl-inl.h` and `method_verifier.cc`.
use super::{Frame, Register};
use crate::java::{assignability, instances::Construction, types};
use crate::{Engine, Error};

impl Frame<'_> {
    pub(super) fn type_check(
        &mut self,
        engine: &mut Engine,
        instruction: u16,
    ) -> Result<(), Error> {
        let packed = usize::from(instruction >> 8);
        let (input, destination) = match instruction as u8 {
            0x1f => (packed, None),
            0x20 => (packed >> 4, Some(packed & 15)),
            opcode => return Err(self.unsupported(opcode)),
        };
        if destination.is_some_and(|index| index >= self.registers.len()) {
            return Err(self.invalid("instance-of destination out of bounds"));
        }
        let object = match self.get(input)? {
            Register::Reference(id) => id,
            Register::Word(0) => 0,
            _ => return Err(self.invalid("type check requires a reference")),
        };
        let index = self.unit(1)?;
        let descriptor = self
            .source
            .as_deref()
            .ok_or_else(|| self.invalid("type check caller DEX source unavailable"))?
            .dex()?
            .type_descriptor(usize::from(index))
            .map_err(|_| self.invalid("invalid type check index or descriptor"))?;
        if !descriptor.starts_with(['L', '[']) {
            return Err(self.invalid("type check requires a class or array target"));
        }

        // Validate before resolution can intern a new mirror at a bogus input address.
        if let Some(instance) = engine.java_instances.values.get(&object) {
            match instance.construction {
                Construction::Complete => {}
                Construction::Running(tid)
                    if tid == engine.current_tid
                        && instance.constructed_owners.contains("java/lang/Object") => {}
                _ => return Err(self.invalid("type check on an uninitialized reference")),
            }
        } else if object != 0 {
            assignability::reference(engine, object, "Ljava/lang/Object;")?;
        }

        // Resolve and check accessibility even for null. Neither instruction
        // triggers active initialization or changes the object's runtime type.
        types::resolve(engine, &self.class, &descriptor)?;
        let matches = object != 0 && assignability::reference(engine, object, &descriptor)?;
        if let Some(destination) = destination {
            self.set(destination, Register::Word(u32::from(matches)))
        } else if object == 0 || matches {
            Ok(())
        } else {
            // Do not dispatch a host error into a Java catch block.
            Err(Error::JavaLinkingUnavailable(format!(
                "check-cast to {descriptor} in {}->{}{} at code unit {} needs a VM ClassCastException",
                self.class, self.method.name, self.method.descriptor, self.pc
            )))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bytecode::{
        tests::{frame, invocation_source, method},
        Returned, SourceRef,
    };
    use crate::java::{
        arrays,
        classes::{RuntimeClass, State},
        constructors, instances,
    };
    use droidvm_apk::dex::{Class, MemberReference};
    use Register::{Reference, Uninitialized, Word};

    const CAST: &[u16] = &[0x011f, 3, 0x000e]; // check-cast v1, type@3
    const TEST: &[u16] = &[0x1020, 3, 0x000e]; // instance-of v0, v1, type@3

    fn execute(
        engine: &mut Engine,
        caller: &str,
        target: Option<&str>,
        units: &[u16],
        registers: &mut [Register],
    ) -> Result<(), Error> {
        let source = target.map(invocation_source);
        let body = method(registers.len() as u16, units);
        let mut f = frame(&body);
        f.class = caller.to_owned().into();
        f.source = source.as_ref().map(SourceRef::Borrowed);
        f.registers.copy_from_slice(registers);
        let result = f.run_with_engine(Some(engine));
        if result.is_err() {
            assert_eq!(f.registers.as_slice(), registers);
        }
        assert_eq!(result?, Returned::Void);
        registers.copy_from_slice(&f.registers);
        Ok(())
    }

    #[test]
    fn network_interface_enumeration_element_passes_dex_check_cast() {
        use super::super::{cow, network_interface};
        let mut e = Engine::new().unwrap();
        e.configure_ipv6_interfaces(vec![crate::properties::Inet6Interface {
            address: [0; 16],
            index: 2,
            prefix_len: 64,
            scope: 0,
            flags: 0,
            name: "wlan0".into(),
        }])
        .unwrap();
        let Returned::Reference(en) = network_interface::enumerate(&mut e).unwrap() else {
            panic!()
        };
        let target = MemberReference {
            owner: format!("L{};", cow::ENUM),
            name: "nextElement".into(),
            descriptor: "()Ljava/lang/Object;".into(),
        };
        let Some(Returned::Reference(id)) =
            cow::invoke(&mut e, cow::ENUM, &target, en, true).unwrap()
        else {
            panic!()
        };
        let mut registers = [Word(0), Reference(id)];
        execute(
            &mut e,
            "Example",
            Some("Ljava/net/NetworkInterface;"),
            CAST,
            &mut registers,
        )
        .unwrap();
        assert_eq!(registers[1], Reference(id));
    }

    #[test]
    fn null_cast_preserves_the_source_and_null_instance_of_is_false() {
        let mut engine = Engine::new().unwrap();
        for value in [Word(0), Reference(0)] {
            let mut registers = [Word(7), value];
            let target = Some("Ljava/lang/String;");
            execute(&mut engine, "Example", target, CAST, &mut registers).unwrap();
            assert_eq!(registers, [Word(7), value]);
            execute(&mut engine, "Example", target, TEST, &mut registers).unwrap();
            assert_eq!(registers, [Word(0), value]);
        }
        assert_eq!(
            engine.java_methods.classes["java/lang/String"].state,
            State::Uninitialized
        );
    }

    #[test]
    fn real_interfaces_mirrors_and_covariant_arrays_are_checked_by_identity() {
        let mut engine = Engine::new().unwrap();
        let text = engine.new_string("hello").unwrap();
        let mirror = engine.intern_class("java/lang/String").unwrap();
        let matrix = arrays::allocate(&mut engine, "Example", "[[B", 1).unwrap();
        let row = arrays::allocate(&mut engine, "Example", "[B", 1).unwrap();
        for (object, target) in [
            (text, "Ljava/io/Serializable;"),
            (mirror, "Ljava/lang/Class;"),
            (matrix, "[Ljava/lang/Object;"),
            (row, "Ljava/lang/Cloneable;"),
            (row, "[B"),
        ] {
            let mut registers = [Uninitialized, Reference(object)];
            execute(&mut engine, "Example", Some(target), CAST, &mut registers).unwrap();
            assert_eq!(registers, [Uninitialized, Reference(object)]);
            execute(&mut engine, "Example", Some(target), TEST, &mut registers).unwrap();
            assert_eq!(registers, [Word(1), Reference(object)]);
        }
        assert_eq!(
            engine.java_methods.classes["java/lang/String"].state,
            State::Uninitialized
        );
    }

    #[test]
    fn mismatches_yield_false_or_require_an_actual_class_cast_exception() {
        let mut engine = Engine::new().unwrap();
        let row = arrays::allocate(&mut engine, "Example", "[B", 1).unwrap();
        for target in ["[Z", "[[B", "[Ljava/lang/Object;", "Ljava/util/List;"] {
            let mut registers = [Word(99), Reference(row)];
            let error =
                execute(&mut engine, "Example", Some(target), CAST, &mut registers).unwrap_err();
            assert!(matches!(error, Error::JavaLinkingUnavailable(message)
                if message.contains("ClassCastException") && message.contains(target)));
            execute(&mut engine, "Example", Some(target), TEST, &mut registers).unwrap();
            assert_eq!(registers, [Word(0), Reference(row)]);
        }
    }

    #[test]
    fn type_resolution_and_access_checks_apply_to_null_and_array_leaf_types() {
        let mut engine = Engine::new().unwrap();
        let hidden = Class {
            name: "Lp/Hidden;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: 0,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![],
        };
        engine
            .java_methods
            .classes
            .insert("p/Hidden".into(), RuntimeClass::new(hidden).unwrap());
        for operation in [CAST, TEST] {
            for target in ["Lp/Hidden;", "[[Lp/Hidden;"] {
                let mut registers = [Word(9), Word(0)];
                assert!(matches!(
                    execute(
                        &mut engine,
                        "q/Caller",
                        Some(target),
                        operation,
                        &mut registers
                    ),
                    Err(Error::InvalidJavaType(_))
                ));
                execute(
                    &mut engine,
                    "p/Caller",
                    Some(target),
                    operation,
                    &mut registers,
                )
                .unwrap();
            }
            assert!(matches!(
                execute(&mut engine, "p/Caller", Some("Lp/Missing;"), operation, &mut [Word(9), Word(0)]),
                Err(Error::JavaClassInitializationUnavailable(name)) if name == "p/Missing"
            ));
        }
        assert_eq!(
            engine.java_methods.classes["p/Hidden"].state,
            State::Uninitialized
        );
    }

    #[test]
    fn a_new_instance_must_be_initialized_before_its_type_can_be_tested() {
        let mut engine = Engine::new().unwrap();
        let owner = "Ljava/lang/Object;";
        let id = instances::allocate(&mut engine, "Example", owner).unwrap();
        let mut registers = [Word(99), Reference(id)];
        for operation in [CAST, TEST] {
            assert!(matches!(
                execute(
                    &mut engine,
                    "Example",
                    Some(owner),
                    operation,
                    &mut registers
                ),
                Err(Error::InvalidJavaBytecode { .. })
            ));
        }
        let ctor = MemberReference {
            owner: owner.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        };
        assert!(constructors::invoke(&mut engine, &ctor, id).unwrap());
        execute(&mut engine, "Example", Some(owner), CAST, &mut registers).unwrap();
        execute(&mut engine, "Example", Some(owner), TEST, &mut registers).unwrap();
        assert_eq!(registers, [Word(1), Reference(id)]);
    }

    #[test]
    fn check_cast_uses_all_eight_register_bits_and_instance_of_can_alias() {
        let mut engine = Engine::new().unwrap();
        let text = engine.new_string("value").unwrap();
        let mut registers = [Uninitialized; 256];
        registers[255] = Reference(text);
        // If check-cast truncates v255 to four bits it will read the wrong type.
        registers[15] = Reference(arrays::allocate(&mut engine, "Example", "[B", 1).unwrap());
        execute(
            &mut engine,
            "Example",
            Some("Ljava/lang/String;"),
            &[0xff1f, 3, 0xff20, 3, 0x000e],
            &mut registers,
        )
        .unwrap();
        assert_eq!(registers[255], Reference(text));
        assert_eq!(registers[15], Word(0));
    }

    #[test]
    fn malformed_operands_and_unknown_handles_are_not_negative_type_tests() {
        let mut engine = Engine::new().unwrap();
        let owner = Some("Ljava/lang/Object;");
        for operation in [CAST, TEST] {
            for target in [None, Some("I"), Some("V"), Some("[V"), Some("Lbad")] {
                assert!(execute(
                    &mut engine,
                    "Example",
                    target,
                    operation,
                    &mut [Word(9), Word(0)]
                )
                .is_err());
            }
            for source in [
                Uninitialized,
                Word(7),
                Reference(123),
                Reference(engine.objects.next),
            ] {
                assert!(execute(
                    &mut engine,
                    "Example",
                    owner,
                    operation,
                    &mut [Word(9), source]
                )
                .is_err());
            }
        }
        for units in [
            &[0x011f][..],
            &[0x1020],
            &[0x011f, 4, 0x000e],
            &[0x1020, 4, 0x000e],
            &[0x021f, 3, 0x000e],
            &[0x1220, 3, 0x000e],
            &[0x2020, 3, 0x000e],
        ] {
            assert!(matches!(
                execute(
                    &mut engine,
                    "Example",
                    owner,
                    units,
                    &mut [Word(9), Word(0)]
                ),
                Err(Error::InvalidJavaBytecode { .. })
            ));
        }
        assert!(engine.java_methods.primitive_classes.is_empty());
    }
}
