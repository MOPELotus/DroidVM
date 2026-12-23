//! Ordinary DEX constructor frames keep the original receiver across register moves.
use super::{prepare_frame, Cow, Frame, MethodRef, Register, SourceRef};
use crate::java::{bootstrap, classes, instances::Construction, validate_lookup};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

#[derive(Clone, Copy)]
pub(super) struct Receiver {
    pub(super) id: u64,
    delegated: bool,
    outermost: bool,
}

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaMethod(reason.into())
}

// Android 16 ART runtime/verifier/method_verifier.cc:3655–3679 explicitly
// permits R8 to inline DEX constructors and call Object.<init> on the new
// subclass. Only the invoked body runs. Never skip a framework superclass.
pub(super) fn initialize_object(vm: &mut Engine, id: u64) -> Result<(), Error> {
    initialize_inlined(vm, id, "java/lang/Object", |vm| {
        crate::java::constructors::invoke_super(vm, id, "java/lang/Object", "()V", None)
    })
}

pub(super) fn invoke_reference(
    vm: &mut Engine,
    target: &MemberReference,
    id: u64,
    arg: crate::java::constructors::Arguments,
) -> Result<bool, Error> {
    // ART permits a public Thread(Runnable) call directly on a fresh DEX
    // subclass. Still reject skipping a framework class in the hierarchy.
    if target.owner == "Ljava/lang/Thread;"
        && target.descriptor == "(Ljava/lang/Runnable;)V"
        && vm
            .java_instances
            .values
            .get(&id)
            .is_some_and(|v| v.class != "java/lang/Thread")
    {
        initialize_inlined(vm, id, "java/lang/Thread", |vm| {
            crate::java::constructors::invoke_super(
                vm,
                id,
                "java/lang/Thread",
                &target.descriptor,
                arg,
            )
        })?;
        Ok(true)
    } else {
        crate::java::constructors::invoke_argument(vm, target, id, arg)
    }
}

fn initialize_inlined(
    vm: &mut Engine,
    id: u64,
    target: &str,
    run: impl FnOnce(&mut Engine) -> Result<(), Error>,
) -> Result<(), Error> {
    let instance = vm
        .java_instances
        .values
        .get(&id)
        .ok_or_else(|| invalid("unknown inlined constructor receiver"))?;
    if instance.construction != Construction::Allocated || !instance.constructed_owners.is_empty() {
        return Err(invalid("inlined constructor needs a fresh allocation"));
    }
    validate_inlined_hierarchy(vm, instance.class.clone(), target)?;
    vm.java_instances.values.get_mut(&id).unwrap().construction =
        Construction::Running(vm.current_tid);
    let result = run(vm);
    vm.java_instances.values.get_mut(&id).unwrap().construction = if result.is_ok() {
        Construction::Complete
    } else {
        Construction::Failed
    };
    result
}

fn validate_inlined_hierarchy(vm: &Engine, mut owner: String, target: &str) -> Result<(), Error> {
    let mut depth = 0;
    while owner != target {
        let class = vm
            .java_methods
            .classes
            .get(&owner)
            .ok_or_else(|| invalid("unknown inlined constructor owner"))?;
        if depth >= 128
            || class.source.is_none()
            || bootstrap::owns(&owner)
            || class.definition.access_flags & 0x200 != 0
            || (depth == 0 && class.definition.access_flags & 0x400 != 0)
        {
            return Err(invalid("invalid inlined DEX constructor hierarchy"));
        }
        owner = classes::name(
            class
                .definition
                .parent
                .as_deref()
                .ok_or_else(|| invalid("missing inlined constructor superclass"))?,
        )?;
        depth += 1;
    }
    Ok(())
}

// Resolve only fresh allocations through ancestors; super()/this() remain exact.
fn declaration(
    vm: &mut Engine,
    owner: &str,
    target: &MemberReference,
    id: u64,
    inherit: bool,
) -> Result<Option<(String, usize, u32)>, Error> {
    let mut declaring = owner.to_string();
    let mut chain = Vec::new();
    let (index, flags) = loop {
        if chain.len() >= 128 || chain.contains(&declaring) {
            return Err(invalid("cyclic or excessive constructor hierarchy"));
        }
        chain.push(declaring.clone());
        crate::java::archive::ensure_loaded(vm, &declaring)?;
        let class = &vm.java_methods.classes[&declaring];
        let mut candidates = class
            .definition
            .methods
            .iter()
            .enumerate()
            .filter(|(_, m)| m.name == "<init>" && m.descriptor == target.descriptor);
        if let Some((index, method)) = candidates.next() {
            let flags = method.access_flags;
            if candidates.next().is_some()
                || flags & (0x10000 | 8) != 0x10000
                || flags & (0x100 | 0x400) != 0
                || method.code.is_none()
            {
                return Err(invalid("invalid constructor declaration"));
            }
            if declaring != owner
                && (flags & 2 != 0
                    || (flags & 5 == 0
                        && chain
                            .iter()
                            .any(|child| !classes::same_package(child, &declaring))))
            {
                return Err(invalid("inaccessible inherited constructor"));
            }
            break (index, flags);
        }
        // Object is represented by the pinned bootstrap constructor inventory,
        // not a fabricated DEX method. Run its existing checked implementation.
        if inherit && declaring == "java/lang/Object" && target.descriptor == "()V" {
            initialize_object(vm, id)?;
            return Ok(None);
        }
        let next = class
            .definition
            .parent
            .as_deref()
            .filter(|_| inherit)
            .ok_or_else(|| invalid("missing constructor declaration"))?;
        declaring = classes::name(next)?;
    };
    Ok(Some((declaring, index, flags)))
}

fn enum_arguments(args: &[Register]) -> Result<(u64, i32), Error> {
    match *args {
        [Register::Reference(label), Register::Word(n)] => Ok((label, n as i32)),
        [Register::Word(0), Register::Word(n)] => Ok((0, n as i32)),
        _ => Err(invalid("invalid Enum constructor arguments")),
    }
}

fn validate_super_call(
    vm: &Engine,
    frame: &Frame<'_>,
    id: u64,
    owner: &str,
    target: &MemberReference,
) -> Result<(), Error> {
    let instance = &vm.java_instances.values[&id];
    let class = &vm.java_methods.classes[frame.class.as_ref()];
    // Once any ancestor has returned, this receiver already went through
    // its one this(...) or super(...) call. Other allocations are independent.
    if instance.construction != Construction::Running(vm.current_tid)
        || !instance.constructed_owners.is_empty()
    {
        return Err(invalid("invalid constructor delegation or superclass call"));
    }
    if frame.class != owner && class.definition.parent.as_deref() != Some(target.owner.as_str()) {
        // ART method_verifier.cc:3668–3682 also permits Object.<init>
        // on uninitialized this inside a surviving DEX constructor.
        if owner != "java/lang/Object" || target.descriptor != "()V" {
            return Err(invalid("invalid constructor delegation or superclass call"));
        }
        validate_inlined_hierarchy(vm, instance.class.clone(), owner)?;
    }
    Ok(())
}

fn prepare_sqlite_helper(
    vm: &mut Engine,
    parent: Option<&Frame<'_>>,
    target: &MemberReference,
    id: u64,
    args: &[Register],
) -> Result<(), Error> {
    use bootstrap::sqlite_open_helper::{self, OWNER};
    if target.name != "<init>"
        || target.descriptor != sqlite_open_helper::CTOR
        || vm.java_instances.values[&id].class == OWNER
    {
        return Err(invalid("unsupported SQLiteOpenHelper constructor"));
    }
    if let Some(frame) = parent {
        validate_super_call(vm, frame, id, OWNER, target)?;
        return sqlite_open_helper::invoke(vm, id, args);
    }
    initialize_inlined(vm, id, OWNER, |vm| sqlite_open_helper::invoke(vm, id, args))
}

pub(super) fn prepare(
    vm: &mut Engine,
    caller: Option<&Frame<'_>>,
    target: &MemberReference,
    args: &[Register],
) -> Result<Option<Frame<'static>>, Error> {
    validate_lookup(&target.name, &target.descriptor, false)?;
    let owner = classes::name(&target.owner)?;
    let Some(&Register::Reference(id)) = args.first() else {
        return Err(invalid("constructor requires an instance"));
    };
    let instance = vm
        .java_instances
        .values
        .get(&id)
        .ok_or_else(|| invalid("unknown constructor receiver"))?;
    let parent = caller.filter(|frame| frame.constructor.is_some_and(|current| current.id == id));
    if owner == bootstrap::sqlite_open_helper::OWNER {
        prepare_sqlite_helper(vm, parent, target, id, &args[1..])?;
        return Ok(None);
    }
    let delegated = parent.is_some_and(|frame| frame.class == owner);
    let enum_init = owner == "java/lang/Enum"
        && target.name == "<init>"
        && target.descriptor == "(Ljava/lang/String;I)V";
    // ART method_verifier.cc:3655–3682 permits the protected Enum constructor
    // to be called directly on a fresh DEX subclass. Enum.java:141–143
    // stores the original String reference and signed ordinal.
    if enum_init && parent.is_none() {
        let caller = caller.ok_or_else(|| invalid("inlined Enum constructor requires DEX"))?;
        let (name, ordinal) = enum_arguments(&args[1..])?;
        if instance.class == owner
            || instance.construction != Construction::Allocated
            || (name != 0 && !crate::strings::is_string(vm, name))
            // ART mirror/class-inl.h:1295–1311 checks protected access
            // against the declaring class, independent of receiver subtype.
            || (!classes::same_package(&caller.class, &owner)
                && !crate::java::assignability::subtype(vm, &caller.class, &owner)?)
        {
            return Err(invalid("invalid inlined Enum constructor call"));
        }
        initialize_inlined(vm, id, &owner, |vm| {
            crate::java::constructors::class_value::enum_super(vm, id, name, ordinal)
        })?;
        return Ok(None);
    }
    if let Some(frame) = parent {
        validate_super_call(vm, frame, id, &owner, target)?;
        if enum_init {
            let (name, ordinal) = enum_arguments(&args[1..])?;
            crate::java::constructors::class_value::enum_super(vm, id, name, ordinal)?;
            return Ok(None);
        }
        if bootstrap::owns(&owner) {
            let argument = super::jni_new::bootstrap_arguments(vm, &target.descriptor, &args[1..])?;
            crate::java::constructors::invoke_super(vm, id, &owner, &target.descriptor, argument)?;
            return Ok(None);
        }
    } else if instance.construction != Construction::Allocated || instance.class != owner {
        return Err(invalid(
            "constructor requires a fresh receiver of its declaring class",
        ));
    }
    let class = vm
        .java_methods
        .classes
        .get(&owner)
        .ok_or_else(|| invalid("constructor owner not loaded"))?;
    if bootstrap::owns(&owner)
        || class.definition.name != target.owner
        || class.definition.access_flags & 0x200 != 0
        || (parent.is_some() && !delegated && class.definition.access_flags & 0x10 != 0)
    {
        return Err(invalid("unsupported constructor class"));
    }
    let Some((declaring, index, flags)) = declaration(vm, &owner, target, id, parent.is_none())?
    else {
        return Ok(None);
    };
    let class = &vm.java_methods.classes[&declaring];
    let source = class
        .source
        .clone()
        .ok_or_else(|| invalid("constructor lacks DEX source"))?;
    if let Some(frame) = caller {
        let package = classes::same_package(&frame.class, &declaring);
        if (!package && class.definition.access_flags & 1 == 0)
            || (flags & 2 != 0 && frame.class != declaring)
            || (!package && flags & 1 == 0 && !(parent.is_some() && flags & 4 != 0))
        {
            return Err(invalid("inaccessible DEX constructor"));
        }
    }
    let mut frame = prepare_frame(
        Cow::Owned(declaring),
        MethodRef::Loaded(class.definition.clone(), index),
        Some(SourceRef::Loaded(source)),
        args,
        Some(vm),
        false,
    )?;
    frame.constructor = Some(Receiver {
        id,
        delegated,
        outermost: parent.is_none(),
    });
    Ok(Some(frame))
}

impl Frame<'_> {
    pub(super) fn begin_constructor(&self, vm: &mut Engine) {
        if let Some(Receiver { id, .. }) = self.constructor {
            let instance = vm.java_instances.values.get_mut(&id).unwrap();
            instance.construction = Construction::Running(vm.current_tid);
        }
    }

    pub(super) fn finish_constructor(&self, vm: &mut Engine) -> Result<(), Error> {
        if let Some(Receiver {
            id,
            delegated,
            outermost,
        }) = self.constructor
        {
            let instance = vm.java_instances.values.get_mut(&id).unwrap();
            let parent = vm.java_methods.classes[self.class.as_ref()]
                .definition
                .parent
                .as_deref()
                .ok_or_else(|| invalid("missing constructor superclass"))?;
            // Only the checked Object call above can leave exactly the
            // root completed. Never record skipped DEX constructors as run.
            let root_only = instance.constructed_owners.len() == 1
                && instance.constructed_owners.contains("java/lang/Object");
            if instance.construction != Construction::Running(vm.current_tid)
                || !(root_only
                    || instance
                        .constructed_owners
                        .contains(&classes::name(parent)?))
                || (!delegated && !instance.constructed_owners.insert(self.class.to_string()))
            {
                return Err(invalid(
                    "constructor returned without completing its superclass",
                ));
            }
            // A this(...) callee leaves the rest of the calling constructor
            // body to run before the declaring class is complete. Only the
            // outer invocation completes the allocation, including when its
            // symbolic owner resolves to an ancestor declaration.
            if !delegated && outermost {
                instance.construction = Construction::Complete;
            }
        }
        Ok(())
    }

    pub(super) fn abort_constructor(&self, vm: &mut Engine) {
        if let Some(Receiver { id, .. }) = self.constructor {
            // A throwing constructor can already have exposed this to other code.
            // Never turn the partially initialized object into a fresh allocation.
            vm.java_instances.values.get_mut(&id).unwrap().construction = Construction::Failed;
        }
    }
}

#[cfg(test)]
mod tests {
    mod inlined_enum;
    mod sqlite;
    mod thread;
    use super::*;
    use crate::java::{classes::RuntimeClass, instances, source::Source};
    use droidvm_apk::dex::Class;
    use std::sync::Arc;

    fn source(owner: &str) -> Source {
        let mut bytes = crate::java::tests::minimal_dex();
        for (index, text) in [(0, owner), (2, "V"), (3, "<init>")] {
            let offset = bytes.len() as u32;
            bytes[112 + index * 4..116 + index * 4].copy_from_slice(&offset.to_le_bytes());
            bytes.push(text.len() as u8);
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        }
        bytes[96..104].fill(0);
        let length = bytes.len() as u32;
        bytes[32..36].copy_from_slice(&length.to_le_bytes());
        Source::from_bytes("constructors.dex".into(), bytes).unwrap()
    }

    fn install(e: &mut Engine, name: &str, parent: &str, flags: Option<u32>) {
        let methods = flags
            .map(|flags| {
                let mut m = super::super::tests::method(1, &[0x1070, 0, 0, 0x000e]);
                m.name = "<init>".into();
                m.access_flags = flags;
                m.code.as_mut().unwrap().incoming = 1;
                m.code.as_mut().unwrap().outgoing = 1;
                m
            })
            .into_iter()
            .collect();
        let mut class = RuntimeClass::new(Class {
            name: format!("L{name};"),
            parent: Some(format!("L{parent};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods,
        })
        .unwrap();
        class.source = Some(Arc::new(source(&format!("L{parent};"))));
        e.java_methods.classes.insert(name.into(), class);
    }

    fn setup(mid: bool, base_flags: Option<u32>, own: bool) -> (Engine, u64) {
        let mut e = Engine::new().unwrap();
        install(&mut e, "test/Base", "java/lang/Object", base_flags);
        if mid {
            install(&mut e, "test/Mid", "test/Base", None);
        }
        install(
            &mut e,
            "test/Empty",
            if mid { "test/Mid" } else { "test/Base" },
            own.then_some(0x10001),
        );
        let id = instances::allocate(&mut e, "test/Caller", "Ltest/Empty;").unwrap();
        (e, id)
    }

    fn target() -> MemberReference {
        MemberReference {
            owner: "Ltest/Empty;".into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
        }
    }

    fn run_inherited(mid: bool) {
        let (mut e, id) = setup(mid, Some(0x10001), false);
        let mut f = prepare(&mut e, None, &target(), &[Register::Reference(id)])
            .unwrap()
            .unwrap();
        assert_eq!(f.class, "test/Base");
        assert_eq!(f.constructor.unwrap().id, id);
        f.begin_constructor(&mut e);
        f.run_with_engine(Some(&mut e)).unwrap();
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.class, "test/Empty");
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance.constructed_owners.contains("test/Base"));
        assert!(instance.constructed_owners.contains("java/lang/Object"));
    }

    #[test]
    fn empty_subclass_executes_real_base_constructor() {
        run_inherited(false);
    }
    #[test]
    fn multiple_empty_levels_resolve_base_constructor() {
        run_inherited(true);
    }
    #[test]
    fn missing_descriptor_fails_explicitly() {
        let (mut e, id) = setup(true, Some(0x10001), false);
        let mut reference = target();
        reference.descriptor = "(I)V".into();
        assert!(
            matches!(prepare(&mut e, None, &reference, &[Register::Reference(id), Register::Word(1)]), Err(Error::InvalidJavaMethod(s)) if s == "missing constructor declaration")
        );
    }
    #[test]
    fn private_ancestor_is_not_inherited() {
        let (mut e, id) = setup(false, Some(0x10002), false);
        assert!(
            matches!(prepare(&mut e, None, &target(), &[Register::Reference(id)]), Err(Error::InvalidJavaMethod(s)) if s == "inaccessible inherited constructor")
        );
    }
    #[test]
    fn own_declaration_precedes_ancestor() {
        let (mut e, id) = setup(false, Some(0x10001), true);
        let mut f = prepare(&mut e, None, &target(), &[Register::Reference(id)])
            .unwrap()
            .unwrap();
        assert_eq!(f.class, "test/Empty");
        assert_eq!(f.constructor.unwrap().id, id);
        f.begin_constructor(&mut e);
        f.run_with_engine(Some(&mut e)).unwrap();
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Complete
        );
        assert!(e.java_instances.values[&id]
            .constructed_owners
            .contains("test/Empty"));
    }
    #[test]
    fn dex_constructor_can_inline_dex_ancestors_but_must_run_object_once() {
        let (mut e, id) = setup(true, Some(0x10001), true);
        e.java_methods.classes.get_mut("test/Empty").unwrap().source =
            Some(Arc::new(source("Ljava/lang/Object;")));
        let mut f = prepare(&mut e, None, &target(), &[Register::Reference(id)])
            .unwrap()
            .unwrap();
        f.begin_constructor(&mut e);
        f.run_with_engine(Some(&mut e)).unwrap();
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.construction, Construction::Complete);
        assert_eq!(instance.constructed_owners.len(), 2);
        assert!(instance.constructed_owners.contains("java/lang/Object"));
        assert!(instance.constructed_owners.contains("test/Empty"));
    }

    #[test]
    fn inlined_object_constructor_runs_once_for_the_actual_dex_receiver() {
        for opcode in [0x1070, 0x0176] {
            let (mut e, id) = setup(true, None, false);
            let mut method = super::super::tests::method(1, &[opcode, 0, 0, 0x000e]);
            method.code.as_mut().unwrap().outgoing = 1;
            let mut f = super::super::tests::frame(&method);
            f.source = Some(SourceRef::Loaded(Arc::new(source("Ljava/lang/Object;"))));
            f.registers[0] = Register::Reference(id);
            f.run_with_engine(Some(&mut e)).unwrap();
            let instance = &e.java_instances.values[&id];
            assert_eq!(instance.class, "test/Empty");
            assert_eq!(instance.construction, Construction::Complete);
            assert_eq!(instance.constructed_owners.len(), 1);
            assert!(instance.constructed_owners.contains("java/lang/Object"));
            assert!(initialize_object(&mut e, id).is_err());
        }
    }

    #[test]
    fn inlined_object_constructor_cannot_skip_bootstrap_or_resume_failed_objects() {
        let (mut e, id) = setup(false, None, false);
        for state in [Construction::Running(e.current_tid), Construction::Failed] {
            e.java_instances.values.get_mut(&id).unwrap().construction = state;
            assert!(initialize_object(&mut e, id).is_err());
        }
        let list = instances::allocate(&mut e, "test/Caller", "Ljava/util/ArrayList;").unwrap();
        assert!(initialize_object(&mut e, list).is_err());
        assert_eq!(
            e.java_instances.values[&list].construction,
            Construction::Allocated
        );
    }

    #[test]
    fn pinned_object_constructor_completes_empty_subclass() {
        let (mut e, id) = setup(true, None, false);
        assert!(prepare(&mut e, None, &target(), &[Register::Reference(id)])
            .unwrap()
            .is_none());
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Complete
        );
        assert_eq!(e.java_instances.values[&id].class, "test/Empty");
    }
}
