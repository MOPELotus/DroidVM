//! Typed VM instance contents. Handles are not ART heap layout or completed constructors.
use super::values::Value;
use crate::{Engine, Error};
use std::collections::{HashMap, HashSet};
const MAX_INSTANCES: usize = 1024 * 1024;
const MAX_FIELDS: usize = 1024 * 1024;
const MAX_FIELDS_PER_INSTANCE: usize = 65536;
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Construction {
    Allocated,
    Running(u32),
    Failed,
    Complete,
}
type FieldKey = (String, String, String);
#[derive(Debug)]
pub(super) struct Instance {
    pub class: String,
    pub construction: Construction,
    pub host_native_handle: bool,
    pub finalizer: Option<u64>,
    pub identity_hash: Option<u32>,
    pub constructed_owners: HashSet<String>,
    pub fields: HashMap<FieldKey, Value>,
}
#[derive(Debug, Default)]
pub(crate) struct Store {
    pub(super) values: HashMap<u64, Instance>,
    live_fields: usize,
    pub(super) annotations: super::class_queries::annotations::Store,
}
impl Store {
    pub(super) fn retain_fields(
        &mut self,
        id: u64,
        keep: impl Fn(&FieldKey) -> bool,
    ) -> Result<(), Error> {
        let instance = self
            .values
            .get_mut(&id)
            .ok_or_else(|| invalid("missing observation object"))?;
        let before = instance.fields.len();
        instance.fields.retain(|key, _| keep(key));
        self.live_fields -= before - instance.fields.len();
        Ok(())
    }
    pub(super) fn discard_unpublished(&mut self, id: u64) -> bool {
        // Already reachable from FinalizerReference.head even if <init> failed.
        if self.values.get(&id).is_some_and(|v| v.finalizer.is_some()) {
            return false;
        }
        let Some(instance) = self.values.remove(&id) else {
            return false;
        };
        self.live_fields -= instance.fields.len();
        true
    }
}
fn invalid(reason: &str) -> Error {
    Error::InvalidJavaObject(reason.into())
}

pub(super) fn allocate(engine: &mut Engine, caller: &str, descriptor: &str) -> Result<u64, Error> {
    allocate_with(engine, caller, descriptor, Allocation::Managed)
}

// A host-allocated native argument is an opaque handle for the guest body. The
// reference implementation hands the native code an object whose abstract or
// interface type has no implementation in the package. Such an instance is
// never constructed and never enters DEX code, so it may not use new-instance
// semantics; every other allocation keeps rejecting abstract types.
pub(super) fn allocate_native_argument(
    engine: &mut Engine,
    caller: &str,
    descriptor: &str,
) -> Result<u64, Error> {
    allocate_with(engine, caller, descriptor, Allocation::Native)
}

#[derive(Clone, Copy)]
enum Allocation {
    Managed,
    Native,
    Annotation,
}

pub(super) fn annotation_proxy(engine: &mut Engine, descriptor: &str) -> Result<u64, Error> {
    let name = super::classes::name(descriptor)?;
    if !engine
        .java_methods
        .classes
        .get(&name)
        .is_some_and(|c| c.source.is_some() && c.definition.access_flags & 0x2600 == 0x2600)
    {
        return Err(invalid("expected DEX annotation interface"));
    }
    let id = allocate_with(engine, &name, descriptor, Allocation::Annotation)?;
    engine
        .java_instances
        .values
        .get_mut(&id)
        .unwrap()
        .construction = Construction::Complete;
    Ok(id)
}

fn allocate_with(
    engine: &mut Engine,
    caller: &str,
    descriptor: &str,
    kind: Allocation,
) -> Result<u64, Error> {
    // new-instance accepts class types, never primitive or array descriptors.
    let parsed = super::Descriptor::parse(&format!("(){descriptor}"))?;
    let Some(super::Type::Object(name)) = parsed.result else {
        return Err(invalid("new-instance requires a class type"));
    };
    let opaque = matches!(kind, Allocation::Native);
    if name == "java/lang/Class" {
        return Err(invalid("class mirrors require VM allocation"));
    }
    if name == "java/lang/String" {
        super::classes::initialize_engine(engine, &name, engine.current_tid)?;
        let id = crate::strings::create(engine, &[])?;
        if !opaque {
            engine.strings.pending_construction.insert(id);
        }
        return Ok(id);
    }
    super::archive::ensure_loaded(engine, &name)?;
    let definition = &engine.java_methods.classes[&name].definition;
    if definition.access_flags & (0x200 | 0x400) != 0 && matches!(kind, Allocation::Managed) {
        return Err(invalid("cannot instantiate an interface or abstract class"));
    }
    if definition.access_flags & 1 == 0 && !super::classes::same_package(caller, &name) {
        return Err(invalid("inaccessible instance class"));
    }
    let mut fields = HashMap::new();
    let mut needs_finalizer = false;
    let mut current = Some(name.clone());
    let mut seen = HashSet::new();
    while let Some(owner) = current {
        if seen.len() >= 128 || !seen.insert(owner.clone()) {
            return Err(invalid("cyclic or excessive instance class hierarchy"));
        }
        super::archive::ensure_loaded(engine, &owner)?;
        let class = &engine.java_methods.classes[&owner].definition;
        needs_finalizer |= engine.java_methods.classes[&owner]
            .bootstrap_shape
            .as_ref()
            .is_some_and(|s| s.declares_finalizer);
        if class.methods.iter().any(|method| {
            owner != "java/lang/Object" && method.name == "finalize" && method.descriptor == "()V"
        }) {
            return Err(invalid(
                "finalizable instance registration is not implemented",
            ));
        }
        for field in class.fields.iter().filter(|field| !field.is_static) {
            if fields.len() >= MAX_FIELDS_PER_INSTANCE {
                return Err(invalid("instance field count exceeds resource limit"));
            }
            let key = (owner.clone(), field.name.clone(), field.descriptor.clone());
            if fields
                .insert(key, Value::zero(&field.descriptor)?)
                .is_some()
            {
                return Err(invalid("duplicate declared instance field"));
            }
        }
        current = class
            .parent
            .as_deref()
            .map(super::classes::name)
            .transpose()?;
        if current.is_none() && owner != "java/lang/Object" {
            return Err(invalid("only Object may lack an instance superclass"));
        }
    }
    if !matches!(kind, Allocation::Annotation) {
        super::classes::initialize_engine(engine, &name, engine.current_tid)?;
    }
    let count = engine
        .java_instances
        .live_fields
        .checked_add(fields.len())
        .filter(|count| *count <= MAX_FIELDS)
        .ok_or_else(|| invalid("live instance field budget exceeded"))?;
    if engine.java_instances.values.len() >= MAX_INSTANCES {
        return Err(invalid("live instance count budget exceeded"));
    }
    let class_reference = engine.intern_class(&name)?;
    set_class_slot(&mut fields, class_reference);
    let object = engine.new_object(0)?;
    engine.java_instances.values.insert(
        object,
        Instance {
            class: name,
            construction: Construction::Allocated,
            host_native_handle: false,
            finalizer: None,
            identity_hash: None,
            constructed_owners: HashSet::new(),
            fields,
        },
    );
    engine.java_instances.live_fields = count;
    if needs_finalizer {
        register_finalizer(engine, object)?;
    }
    Ok(object)
}

fn set_class_slot(fields: &mut HashMap<FieldKey, Value>, class_reference: u64) {
    // Object's VM class slot denotes the actual allocated class, not the declaring root.
    if let Some(value) = fields.get_mut(&(
        "java/lang/Object".into(),
        "shadow$_klass_".into(),
        "Ljava/lang/Class;".into(),
    )) {
        *value = Value::Reference(class_reference);
    }
}

fn register_finalizer(engine: &mut Engine, object: u64) -> Result<(), Error> {
    let node = super::bootstrap::finalizers::register(engine, object).inspect_err(|_| {
        engine.java_instances.discard_unpublished(object);
    })?;
    engine
        .java_instances
        .values
        .get_mut(&object)
        .unwrap()
        .finalizer = Some(node);

    Ok(())
}

pub(crate) fn object_class(engine: &Engine, object: u64) -> Result<u64, Error> {
    let instance = engine
        .java_instances
        .values
        .get(&object)
        .ok_or_else(|| invalid("reference is not a typed VM instance"))?;
    let reference = engine
        .classes
        .get(&instance.class)
        .copied()
        .ok_or_else(|| invalid("instance class identity unavailable"))?;
    let slot = (
        "java/lang/Object".into(),
        "shadow$_klass_".into(),
        "Ljava/lang/Class;".into(),
    );
    if instance.fields.get(&slot) != Some(&Value::Reference(reference)) {
        return Err(invalid(
            "instance VM class slot differs from class identity",
        ));
    }
    Ok(reference)
}

#[cfg(test)]
mod tests {
    use super::super::classes::{RuntimeClass, State};
    use super::*;
    use droidvm_apk::dex::{Class, Field, InitialValue, Method};
    fn definition(name: &str, parent: &str) -> Class {
        Class {
            name: format!("L{name};"),
            parent: Some(format!("L{parent};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![],
        }
    }
    fn field(name: &str, descriptor: &str) -> Field {
        Field {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 0,
            is_static: false,
            initial_value: None,
            initial_value_explicit: false,
        }
    }
    fn install(engine: &mut Engine, definition: Class) {
        engine.java_methods.classes.insert(
            super::super::classes::name(&definition.name).unwrap(),
            RuntimeClass::new(definition).unwrap(),
        );
    }
    #[test]
    fn inherited_fields_preserve_declaring_identity_and_exact_defaults() {
        let mut engine = Engine::new().unwrap();
        let mut parent = definition("pkg/Parent", "java/lang/Object");
        parent.fields = vec![field("hidden", "I"), field("ratio", "F")];
        let mut child = definition("pkg/Child", "pkg/Parent");
        child.fields = vec![
            field("hidden", "I"),
            field("wide", "J"),
            field("next", "Ljava/lang/Object;"),
        ];
        child.fields.push(Field {
            name: "global".into(),
            descriptor: "I".into(),
            access_flags: 8,
            is_static: true,
            initial_value: Some(InitialValue::Int(7)),
            initial_value_explicit: true,
        });
        install(&mut engine, parent);
        install(&mut engine, child);
        let object = allocate(&mut engine, "pkg/Caller", "Lpkg/Child;").unwrap();
        let instance = &engine.java_instances.values[&object];
        for owner in ["pkg/Child", "pkg/Parent"] {
            assert_eq!(
                instance.fields[&(owner.into(), "hidden".into(), "I".into())],
                Value::Int(0)
            );
        }
        assert_eq!(
            instance.fields[&("pkg/Parent".into(), "ratio".into(), "F".into())],
            Value::FloatBits(0)
        );
        assert_eq!(
            instance.fields[&("pkg/Child".into(), "wide".into(), "J".into())],
            Value::Long(0)
        );
        assert_eq!(
            instance.fields[&(
                "pkg/Child".into(),
                "next".into(),
                "Ljava/lang/Object;".into()
            )],
            Value::Reference(0)
        );
        assert!(!instance.fields.keys().any(|(_, name, _)| name == "global"));
        assert_eq!(
            engine.java_methods.classes["pkg/Child"].state,
            State::Initialized
        );
        let class = object_class(&engine, object).unwrap();
        assert_eq!(class, engine.intern_class("pkg/Child").unwrap());
        engine
            .uc
            .reg_write(crate::RegisterARM64::X1, object)
            .unwrap();
        crate::jni::call(&mut engine, 31).unwrap();
        assert_eq!(engine.reg(0).unwrap(), class);
        assert!(object_class(&engine, 0).is_err());
    }
    #[test]
    fn access_invalid_types_and_uninstantiable_classes_do_not_allocate() {
        let mut engine = Engine::new().unwrap();
        for (name, flags) in [
            ("pkg/Interface", 0x201),
            ("pkg/Abstract", 0x401),
            ("pkg/Private", 0),
        ] {
            let mut class = definition(name, "java/lang/Object");
            class.access_flags = flags;
            install(&mut engine, class);
            assert!(allocate(&mut engine, "other/Caller", &format!("L{name};")).is_err());
            assert_eq!(
                engine.java_methods.classes[name].state,
                State::Uninitialized
            );
        }
        for descriptor in ["I", "[I", "[Ljava/lang/Object;", "V"] {
            assert!(allocate(&mut engine, "pkg/Caller", descriptor).is_err());
        }
        assert!(engine.java_instances.values.is_empty());
    }
    #[test]
    fn missing_initialization_or_hierarchy_and_finalization_support_fail_explicitly() {
        let mut engine = Engine::new().unwrap();
        let mut class = definition("pkg/Code", "java/lang/Object");
        class.methods.push(Method {
            name: "<clinit>".into(),
            descriptor: "()V".into(),
            access_flags: 8,
            code: None,
        });
        install(&mut engine, class);
        assert!(matches!(
            allocate(&mut engine, "pkg/Caller", "Lpkg/Code;"),
            Err(Error::JavaBytecodeExecutionUnavailable { .. })
        ));
        install(&mut engine, definition("pkg/MissingParent", "pkg/Missing"));
        assert!(allocate(&mut engine, "pkg/Caller", "Lpkg/MissingParent;").is_err());
        let mut class = definition("pkg/Finalizable", "java/lang/Object");
        class.methods.push(Method {
            name: "finalize".into(),
            descriptor: "()V".into(),
            access_flags: 4,
            code: None,
        });
        install(&mut engine, class);
        assert!(matches!(
            allocate(&mut engine, "pkg/Caller", "Lpkg/Finalizable;"),
            Err(Error::InvalidJavaObject(_))
        ));
        assert!(engine.java_instances.values.is_empty());
    }
    #[test]
    fn package_private_allocation_requires_the_same_defining_loader() {
        let mut e = Engine::new().unwrap();
        let mut hidden = definition("java/lang/Hidden", "java/lang/Object");
        hidden.access_flags = 0;
        install(&mut e, hidden);
        assert!(allocate(&mut e, "java/lang/String", "Ljava/lang/Hidden;").is_err());
        assert_eq!(
            e.java_methods.classes["java/lang/Hidden"].state,
            State::Uninitialized
        );
        assert!(e.java_instances.values.is_empty());
        let id = allocate(&mut e, "java/lang/App", "Ljava/lang/Hidden;").unwrap();
        assert_eq!(e.java_instances.values[&id].class, "java/lang/Hidden");
    }

    #[test]
    fn runtime_package_boundaries_apply_to_constants_arrays_and_members() {
        use crate::java::{arrays, fields, linking, types};
        use droidvm_apk::dex::MemberReference;
        let mut e = Engine::new().unwrap();
        let boot = "java/lang/String";
        let peer = "java/lang/App";
        let mut hidden = definition("java/lang/Hidden", "java/lang/Object");
        hidden.access_flags = 0;
        install(&mut e, hidden);
        for ty in ["Ljava/lang/Hidden;", "[[Ljava/lang/Hidden;"] {
            assert!(types::resolve(&mut e, boot, ty).is_err());
            assert!(types::resolve(&mut e, peer, ty).is_ok());
        }
        let array = "[Ljava/lang/Hidden;";
        assert!(arrays::allocate(&mut e, boot, array, 1).is_err());
        assert!(arrays::allocate(&mut e, peer, array, 1).is_ok());
        assert_eq!(
            e.java_methods.classes["java/lang/Hidden"].state,
            State::Uninitialized
        );

        let mut owner = definition("java/lang/Holder", "java/lang/Object");
        owner.methods.push(Method {
            name: "call".into(),
            descriptor: "()V".into(),
            access_flags: 8,
            code: None,
        });
        owner.fields.push(Field {
            name: "n".into(),
            descriptor: "I".into(),
            access_flags: 8,
            is_static: true,
            initial_value: Some(InitialValue::Int(7)),
            initial_value_explicit: true,
        });
        install(&mut e, owner);
        let method = MemberReference {
            owner: "Ljava/lang/Holder;".into(),
            name: "call".into(),
            descriptor: "()V".into(),
        };
        let field = MemberReference {
            owner: method.owner.clone(),
            name: "n".into(),
            descriptor: "I".into(),
        };
        assert!(linking::static_method(&mut e, boot, &method).is_err());
        assert!(fields::read(&mut e, boot, &field, 0).is_err());
        assert_eq!(
            e.java_methods.classes["java/lang/Holder"].state,
            State::Uninitialized
        );
        assert_eq!(
            linking::static_method(&mut e, peer, &method).unwrap(),
            "java/lang/Holder"
        );
        assert_eq!(
            fields::read(&mut e, peer, &field, 0).unwrap(),
            fields::Operand::Word(7)
        );
    }

    #[test]
    fn field_budget_failure_keeps_initialized_class_but_publishes_no_object() {
        let mut engine = Engine::new().unwrap();
        install(&mut engine, definition("pkg/Child", "java/lang/Object"));
        engine.java_instances.live_fields = MAX_FIELDS;
        let cursor = engine.objects.next;
        assert!(allocate(&mut engine, "pkg/Caller", "Lpkg/Child;").is_err());
        assert_eq!(engine.objects.next, cursor);
        assert_eq!(
            engine.java_methods.classes["pkg/Child"].state,
            State::Initialized
        );
        assert_eq!(engine.java_instances.live_fields, MAX_FIELDS);
        assert!(engine.java_instances.values.is_empty());
    }
}
