//! Class constant resolution and mirror identity, without active class initialization.
use crate::{Engine, Error};
fn invalid(reason: &str) -> Error {
    Error::InvalidJavaType(reason.into())
}
fn primitive_name(kind: u8) -> Option<&'static str> {
    Some(match kind {
        b'Z' => "boolean",
        b'B' => "byte",
        b'C' => "char",
        b'S' => "short",
        b'I' => "int",
        b'J' => "long",
        b'F' => "float",
        b'D' => "double",
        b'V' => "void",
        _ => return None,
    })
}
// ART PrettyDescriptor for resolved reference types, including primitive arrays.
pub(super) fn pretty_reference(descriptor: &str) -> Result<String, Error> {
    let base = descriptor.trim_start_matches('[');
    let dimensions = descriptor.len() - base.len();
    let mut name = if let Some(class) = base.strip_prefix('L').and_then(|s| s.strip_suffix(';')) {
        class.replace('/', ".")
    } else if dimensions != 0 && base.len() == 1 && base != "V" {
        primitive_name(base.as_bytes()[0])
            .ok_or_else(|| invalid("unknown array component"))?
            .into()
    } else {
        return Err(invalid("expected resolved reference descriptor"));
    };
    name.push_str(&"[]".repeat(dimensions));
    Ok(name)
}

pub(super) fn pretty_method(target: &droidvm_apk::dex::MemberReference) -> Result<String, Error> {
    fn pretty(ty: &super::Type) -> Result<String, Error> {
        match ty {
            super::Type::Object(name) => Ok(name.replace('/', ".")),
            super::Type::Primitive(kind) => Ok(primitive_name(*kind)
                .ok_or_else(|| invalid("invalid primitive"))?
                .into()),
            super::Type::Array(dim, base) => Ok(pretty(base)? + &"[]".repeat(usize::from(*dim))),
        }
    }
    let desc = super::Descriptor::parse(&target.descriptor)?;
    let result = desc
        .result
        .as_ref()
        .map(pretty)
        .transpose()?
        .unwrap_or_else(|| "void".into());
    let args = desc
        .parameters
        .iter()
        .map(pretty)
        .collect::<Result<Vec<_>, _>>()?
        .join(", ");
    let owner = pretty_reference(&target.owner)?;
    Ok(format!("{result} {owner}.{}({args})", target.name))
}

fn primitive(engine: &mut Engine, kind: u8) -> Result<u64, Error> {
    if let Some(&mirror) = engine.java_methods.primitive_classes.get(&kind) {
        return Ok(mirror);
    }
    let name = primitive_name(kind).ok_or_else(|| invalid("unknown primitive class"))?;
    engine
        .java_methods
        .primitive_classes
        .try_reserve(1)
        .map_err(|_| Error::Allocation("primitive class registry allocation failed".into()))?;
    let mirror = engine.new_object(name.len() + 1)?;
    engine.write(mirror + crate::jni::OBJ_HEADER, name.as_bytes())?;
    engine.java_methods.primitive_classes.insert(kind, mirror);
    Ok(mirror)
}
pub(crate) fn mirror_name(engine: &Engine, id: u64) -> Option<&str> {
    engine
        .classes
        .iter()
        .find_map(|(name, &value)| (id == value).then_some(name.as_str()))
        .or_else(|| {
            engine
                .java_methods
                .primitive_classes
                .iter()
                .find_map(|(&kind, &value)| (id == value).then_some(kind))
                .and_then(primitive_name)
        })
}

impl Engine {
    /// Stable identity of a Class mirror in this standalone VM. This models
    /// fresh objects only, without importing hashes from an ART boot image.
    pub fn class_identity_hash(&mut self, mirror: u64) -> Result<u32, Error> {
        if !is_mirror(self, mirror) {
            return Err(Error::InvalidJavaObject("expected a Class mirror".into()));
        }
        if let Some(&hash) = self.java_methods.identity_hashes.get(&mirror) {
            return Ok(hash);
        }
        let hash = self.next_identity_hash()?;
        self.java_methods.identity_hashes.insert(mirror, hash);
        Ok(hash)
    }

    /// Identity hashing bypasses virtual hashCode. Restrict this path to
    /// class mirrors and live typed instances sharing one ART sequence.
    pub fn managed_identity_hash(&mut self, object: u64) -> Result<u32, Error> {
        let Some(instance) = self.java_instances.values.get(&object) else {
            return self.class_identity_hash(object);
        };
        if let Some(hash) = instance.identity_hash {
            return Ok(hash);
        }
        let hash = self.next_identity_hash()?;
        self.java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .identity_hash = Some(hash);
        Ok(hash)
    }

    fn next_identity_hash(&mut self) -> Result<u32, Error> {
        let methods = &mut self.java_methods;
        // Android 16 runtime/mirror/object.cc:44,174–181 and lock_word.h:127.
        // Initialize the standalone sequence lazily at the first request.
        let mut seed = if let Some(seed) = methods.next_hash {
            seed
        } else {
            let (wall, _) = self.guest_clock.ok_or_else(|| {
                Error::Clock("identity hashing requires Engine::configure_clock".into())
            })?;
            987_654_321_u32.wrapping_add(wall.as_secs() as u32)
        };
        let hash = loop {
            let value = seed & 0x0fff_ffff;
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            if value != 0 {
                break value;
            }
        };
        methods.next_hash = Some(seed);

        Ok(hash)
    }
}

pub(super) fn is_mirror(engine: &Engine, object: u64) -> bool {
    engine.classes.values().any(|&mirror| mirror == object)
        || engine
            .java_methods
            .primitive_classes
            .values()
            .any(|&mirror| mirror == object)
}
pub(super) fn resolve(engine: &mut Engine, caller: &str, descriptor: &str) -> Result<u64, Error> {
    let parsed = super::Descriptor::parse(&format!("(){descriptor}"))
        .map_err(|_| invalid("invalid Class constant descriptor"))?;
    let Some(ty) = parsed.result else {
        return primitive(engine, b'V');
    };
    if let super::Type::Primitive(kind) = ty {
        return primitive(engine, kind);
    }
    let mut leaf = &ty;
    while let super::Type::Array(_, component) = leaf {
        leaf = component;
    }
    if let super::Type::Object(name) = leaf {
        super::archive::ensure_loaded(engine, name)?;
        if engine.java_methods.classes[name].definition.access_flags & 1 == 0
            && !super::classes::same_package(caller, name)
        {
            return Err(invalid("inaccessible Class constant component"));
        }
    }
    let identity = if let super::Type::Object(name) = &ty {
        name.as_str()
    } else {
        descriptor
    };
    engine.intern_class(identity)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        classes::{RuntimeClass, State},
        values::Value,
    };
    use droidvm_apk::dex::{Class, Field, InitialValue, Method};
    fn install(engine: &mut Engine, name: &str, flags: u32) {
        let definition = Class {
            name: format!("L{name};"),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: flags,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![Method {
                name: "<clinit>".into(),
                descriptor: "()V".into(),
                access_flags: 8,
                code: None,
            }],
        };
        engine
            .java_methods
            .classes
            .insert(name.into(), RuntimeClass::new(definition).unwrap());
    }
    #[test]
    fn first_guest_hash_seeds_from_whole_wall_seconds_and_does_not_reseed() {
        use std::time::Duration;
        let mut e = Engine::new().unwrap();
        let a = e.intern_class("java/lang/Object").unwrap();
        let b = e.intern_class("java/lang/Class").unwrap();
        assert!(matches!(e.class_identity_hash(a), Err(Error::Clock(_))));
        assert_eq!(e.java_methods.next_hash, None);
        e.configure_clock(Duration::from_millis(1_700_000_001_999), Duration::ZERO)
            .unwrap();
        let seed = 987_654_321_u32.wrapping_add(1_700_000_001);
        assert_eq!(e.class_identity_hash(a).unwrap(), seed & 0x0fff_ffff);
        e.configure_clock(Duration::from_secs(21), Duration::from_secs(3))
            .unwrap();
        let next = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        assert_eq!(e.class_identity_hash(b).unwrap(), next & 0x0fff_ffff);
    }

    #[test]
    fn class_hash_skips_zero_and_reuses_the_first_value_without_advancing() {
        let mut e = Engine::new().unwrap();
        let first = e.intern_class("java/lang/Object").unwrap();
        let second = e.intern_class("java/lang/Class").unwrap();
        e.java_methods.next_hash = Some(0x1000_0000);
        assert!(e.class_identity_hash(0).is_err());
        assert_eq!(e.java_methods.next_hash, Some(0x1000_0000));
        assert_eq!(e.class_identity_hash(first).unwrap(), 12_345);
        let next = e.java_methods.next_hash;
        assert_eq!(e.class_identity_hash(first).unwrap(), 12_345);
        assert_eq!(e.java_methods.next_hash, next);
        assert_eq!(e.class_identity_hash(second).unwrap(), 0x03dc_167e);
        assert_eq!(e.class_identity_hash(first).unwrap(), 12_345);
    }

    #[test]
    fn managed_and_class_identities_draw_from_one_sequence() {
        let mut e = Engine::new().unwrap();
        let object =
            crate::java::bootstrap::new_default(&mut e, "java/lang/Object", "Ljava/lang/Object;")
                .unwrap();
        let class = e.intern_class("java/lang/Object").unwrap();
        e.java_methods.next_hash = Some(0);
        assert!(e.managed_identity_hash(0).is_err());
        assert!(e.class_identity_hash(object).is_err());
        assert_eq!(e.managed_identity_hash(object).unwrap(), 12345);
        assert_eq!(e.managed_identity_hash(class).unwrap(), 0x03dc_167e);
        let next = e.java_methods.next_hash;
        assert_eq!(e.class_identity_hash(class).unwrap(), 0x03dc_167e);
        assert_eq!(e.managed_identity_hash(object).unwrap(), 12345);
        assert!(e.java_instances.discard_unpublished(object));
        assert!(e.managed_identity_hash(object).is_err());
        assert!(!e.java_methods.identity_hashes.contains_key(&object));
        assert_eq!(e.java_methods.next_hash, next);
    }

    #[test]
    fn primitive_and_void_mirrors_are_canonical_and_do_not_alias_reference_class_names() {
        let mut engine = Engine::new().unwrap();
        install(&mut engine, "I", 1);
        let reference = resolve(&mut engine, "Caller", "LI;").unwrap();
        let mut identities = std::collections::HashSet::new();
        for (descriptor, name) in [
            ("Z", "boolean"),
            ("B", "byte"),
            ("C", "char"),
            ("S", "short"),
            ("I", "int"),
            ("J", "long"),
            ("F", "float"),
            ("D", "double"),
            ("V", "void"),
        ] {
            let mirror = resolve(&mut engine, "Caller", descriptor).unwrap();
            assert_ne!(mirror, reference);
            assert!(identities.insert(mirror));
            assert_eq!(engine.class_name(mirror).unwrap(), name);
            assert_eq!(resolve(&mut engine, "Caller", descriptor).unwrap(), mirror);
            assert!(super::super::assignability::reference(
                &mut engine,
                mirror,
                "Ljava/lang/Class;"
            )
            .unwrap());
        }
        assert_eq!(engine.class_name(reference).unwrap(), "I");
        assert_eq!(engine.java_methods.primitive_classes.len(), 9);
        assert_eq!(engine.java_methods.classes["I"].state, State::Uninitialized);
        assert_eq!(
            engine.java_methods.clone().primitive_classes,
            engine.java_methods.primitive_classes
        );
    }
    #[test]
    fn reference_and_array_resolution_checks_access_without_running_initializers() {
        let mut engine = Engine::new().unwrap();
        install(&mut engine, "p/Hidden", 0);
        let reference = resolve(&mut engine, "p/Caller", "Lp/Hidden;").unwrap();
        assert_eq!(reference, engine.intern_class("p/Hidden").unwrap());
        let array = resolve(&mut engine, "p/Caller", "[[Lp/Hidden;").unwrap();
        let instance =
            super::super::arrays::allocate(&mut engine, "p/Caller", "[[Lp/Hidden;", 0).unwrap();
        assert_eq!(
            super::super::object_class(&mut engine, instance).unwrap(),
            array
        );
        assert!(super::super::arrays::length(&engine, array).is_err());
        let cursor = engine.objects.next;
        for descriptor in ["Lp/Hidden;", "[Lp/Hidden;", "[[Lp/Hidden;"] {
            assert!(resolve(&mut engine, "other/Caller", descriptor).is_err());
        }
        assert_eq!(engine.objects.next, cursor);
        for name in ["p/Hidden", "java/lang/Object"] {
            assert_eq!(
                engine.java_methods.classes[name].state,
                State::Uninitialized
            );
        }
    }
    #[test]
    fn get_object_class_and_encoded_type_values_share_identity_for_mirrors_strings_and_instances() {
        let mut engine = Engine::new().unwrap();
        let class = resolve(&mut engine, "Caller", "Ljava/lang/Class;").unwrap();
        assert_eq!(
            super::super::object_class(&mut engine, class).unwrap(),
            class
        );
        let primitive = resolve(&mut engine, "Caller", "I").unwrap();
        assert_eq!(
            super::super::object_class(&mut engine, primitive).unwrap(),
            class
        );
        assert_eq!(
            Value::materialize(&mut engine, "Caller", &InitialValue::Type("I".into())).unwrap(),
            Value::Reference(primitive)
        );
        let string = engine.new_string("test").unwrap();
        let string_type = resolve(&mut engine, "Caller", "Ljava/lang/String;").unwrap();
        assert_eq!(
            super::super::object_class(&mut engine, string).unwrap(),
            string_type
        );
        let array_list_type = resolve(&mut engine, "Caller", "Ljava/util/ArrayList;").unwrap();
        assert_eq!(
            engine.java_methods.classes["java/util/ArrayList"].state,
            State::Uninitialized
        );
        let instance =
            super::super::instances::allocate(&mut engine, "Caller", "Ljava/util/ArrayList;")
                .unwrap();
        assert_eq!(
            super::super::object_class(&mut engine, instance).unwrap(),
            array_list_type
        );
        assert_eq!(
            engine.java_methods.classes["java/lang/Class"].state,
            State::Uninitialized
        );
        engine
            .uc
            .reg_write(crate::RegisterARM64::X1, primitive)
            .unwrap();
        crate::jni::call(&mut engine, 31).unwrap();
        assert_eq!(engine.reg(0).unwrap(), class);
    }
    #[test]
    fn invalid_missing_and_resource_failure_do_not_publish_mirrors() {
        let mut engine = Engine::new().unwrap();
        let cursor = engine.objects.next;
        for descriptor in [
            "",
            "int",
            "Vx",
            "[V",
            "[",
            "Lmissing/Type;",
            "L;",
            "Lpkg/Bad[Name;",
        ] {
            assert!(resolve(&mut engine, "Caller", descriptor).is_err());
        }
        assert!(resolve(&mut engine, "Caller", &format!("{}I", "[".repeat(256))).is_err());
        assert!(engine.classes.is_empty());
        assert!(engine.java_methods.primitive_classes.is_empty());
        assert_eq!(engine.objects.next, cursor);
        engine.objects.next = u64::MAX;
        assert!(resolve(&mut engine, "Caller", "I").is_err());
        assert!(engine.java_methods.primitive_classes.is_empty());
        assert_eq!(engine.objects.next, u64::MAX);
        engine.objects.next = cursor;
        assert_eq!(resolve(&mut engine, "Caller", "I").unwrap(), cursor);
    }
    #[test]
    fn class_seed_initialization_resolves_but_does_not_initialize_the_referenced_class() {
        let mut engine = Engine::new().unwrap();
        install(&mut engine, "Other", 1);
        let definition = Class {
            name: "LHolder;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![Field {
                name: "type".into(),
                descriptor: "Ljava/lang/Class;".into(),
                access_flags: 9,
                is_static: true,
                initial_value: Some(InitialValue::Type("LOther;".into())),
                initial_value_explicit: true,
            }],
            methods: vec![],
        };
        engine
            .java_methods
            .classes
            .insert("Holder".into(), RuntimeClass::new(definition).unwrap());
        super::super::classes::initialize_engine(&mut engine, "Holder", 1).unwrap();
        let expected = resolve(&mut engine, "Holder", "LOther;").unwrap();
        assert_eq!(
            engine.java_methods.classes["Holder"].fields
                [&("type".into(), "Ljava/lang/Class;".into())],
            Value::Reference(expected)
        );
        assert_eq!(
            engine.java_methods.classes["Other"].state,
            State::Uninitialized
        );
        assert_eq!(
            engine.java_methods.classes["Holder"].state,
            State::Initialized
        );
    }
}
