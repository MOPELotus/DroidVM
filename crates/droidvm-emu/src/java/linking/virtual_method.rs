//! Class-method resolution and override selection for ordinary DEX receivers.
//! Mirrors ART `Class::FindClassMethod` and the accessible-super-slot rule
//! in `ClassLinker`. Interface defaults and proxies need separate dispatch.
mod interface;
use crate::java::{archive, assignability, classes, instances::Construction, validate_lookup};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
pub(in crate::java) use interface::lookup as interface_method;

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaMethod(reason.into())
}

#[derive(Clone, Copy)]
pub(in crate::java) enum Dispatch {
    Virtual,
    Interface,
    JniVirtual,
    JniInterface,
    Super,
    Nonvirtual(u64),
}

struct Level {
    class: String,
    declaration: Option<(usize, u32)>,
}

fn unregistered(target: &MemberReference) -> Error {
    Error::JavaLinkingUnavailable(format!(
        "unregistered instance callback: {}->{}{}",
        target.owner, target.name, target.descriptor
    ))
}

fn hierarchy(
    engine: &mut Engine,
    mut class: String,
    native_entry: bool,
    target: &MemberReference,
) -> Result<Vec<Level>, Error> {
    let mut chain: Vec<Level> = Vec::new();
    loop {
        if chain.len() >= 128 || chain.iter().any(|level| level.class == class) {
            return Err(invalid("cyclic or excessive virtual method hierarchy"));
        }
        archive::ensure_loaded(engine, &class)?;
        let definition = &engine.java_methods.classes[&class].definition;
        let flags = definition.access_flags;
        if flags & 0x200 != 0 || (chain.is_empty() && !native_entry && flags & 0x400 != 0) {
            return Err(invalid("invalid virtual receiver class hierarchy"));
        }
        if let Some(child) = chain.last() {
            classes::check_superclass(&child.class, &class, flags)?;
        }
        let mut matching = definition.methods.iter().enumerate().filter(|(_, method)| {
            method.name == target.name && method.descriptor == target.descriptor
        });
        let declaration = matching.next().map(|(i, method)| (i, method.access_flags));
        if matching.next().is_some() {
            return Err(invalid("ambiguous virtual method declaration"));
        }
        if definition.parent.is_none() != (class == "java/lang/Object") {
            return Err(invalid("invalid virtual superclass chain"));
        }
        chain.push(Level { class, declaration });
        let Some(parent) = &definition.parent else {
            return Ok(chain);
        };
        class = classes::name(parent)?;
    }
}

fn receiver_class(
    engine: &Engine,
    receiver: u64,
    dispatch: Dispatch,
    caller: &str,
    target: &MemberReference,
) -> Result<(String, bool), Error> {
    let instance = engine.java_instances.values.get(&receiver).ok_or_else(|| {
        Error::InvalidJavaObject(format!(
            "null or unknown virtual receiver: {}->{}{} (caller={caller}, receiver={receiver})",
            target.owner, target.name, target.descriptor
        ))
    })?;
    // A JNI entry on an explicit host allocation grants no construction
    // privileges to nested DEX calls, even when they reuse the same receiver.
    let native_entry = matches!(dispatch, Dispatch::JniVirtual | Dispatch::JniInterface)
        && instance.host_native_handle
        && instance.construction == Construction::Allocated;
    if !native_entry
        && instance.construction != Construction::Complete
        && instance.construction != Construction::Running(engine.current_tid)
    {
        return Err(invalid("virtual receiver construction incomplete"));
    }
    Ok((instance.class.clone(), native_entry))
}

pub(in crate::java) fn resolve(
    engine: &mut Engine,
    caller: &str,
    target: &MemberReference,
    receiver: u64,
    dispatch: Dispatch,
) -> Result<(String, usize), Error> {
    validate_lookup(&target.name, &target.descriptor, false)?;
    if target.name == "<init>" {
        return Err(invalid("virtual constructor invocation"));
    }
    let owner = classes::name(&target.owner)?;
    let (class, native_entry) = receiver_class(engine, receiver, dispatch, caller, target)?;
    if native_entry
        && matches!(dispatch, Dispatch::JniInterface)
        && engine.java_methods.classes[&class].definition.access_flags & 0x200 != 0
    {
        return interface::resolve_handle(engine, &class, &owner, target);
    }
    let chain = hierarchy(engine, class, native_entry, target)?;
    match dispatch {
        Dispatch::Interface | Dispatch::JniInterface => {
            return interface::resolve(engine, caller, &owner, target, &chain, None, native_entry)
        }
        Dispatch::Nonvirtual(mirror) if !chain.iter().any(|level| level.class == owner) => {
            return interface::resolve(engine, caller, &owner, target, &chain, Some(mirror), false);
        }
        _ => {}
    }
    if matches!(dispatch, Dispatch::Super) && !chain.iter().any(|level| level.class == owner) {
        return interface::resolve_super(engine, caller, target, &chain[0].class);
    }
    let symbolic = chain
        .iter()
        .position(|level| level.class == owner)
        .ok_or_else(|| invalid("virtual receiver outside referenced class hierarchy"))?;
    let (index, mut selected, (mut slot, mut flags)) = chain
        .iter()
        .enumerate()
        .skip(symbolic)
        .find_map(|(i, level)| Some((i, level, level.declaration?)))
        .ok_or_else(|| {
            Error::JavaLinkingUnavailable("virtual class declaration unavailable".into())
        })?;
    if flags & (8 | 0x10000) != 0 {
        return Err(invalid("expected a non-constructor instance method"));
    }
    // JNI CallNonvirtual uses the ID directly (ART InvokeWithVarArgs).
    // DEX invoke-virtual and invoke-super cannot target private methods.
    if flags & 2 != 0 && !matches!(dispatch, Dispatch::Nonvirtual(_)) {
        return Err(invalid("private method requires direct dispatch"));
    }
    let accessible = |class: &str| {
        engine.java_methods.classes[class].definition.access_flags & 1 != 0
            || classes::same_package(caller, class)
    };
    if !accessible(&owner) && !accessible(&selected.class) {
        return Err(invalid("inaccessible virtual target class"));
    }
    if flags & 5 == 0
        && chain[symbolic..index]
            .iter()
            .any(|level| !classes::same_package(&level.class, &selected.class))
    {
        return Err(Error::JavaLinkingUnavailable(
            "package method not inherited by referenced class".into(),
        ));
    }
    if flags & 1 == 0
        && !classes::same_package(caller, &selected.class)
        && (flags & 4 == 0
            || !assignability::subtype(engine, caller, &selected.class)?
            || !chain.iter().any(|level| level.class == caller))
    {
        return Err(invalid("inaccessible virtual member or protected receiver"));
    }
    let start = dispatch_start(engine, dispatch, caller, &chain, symbolic, index, flags)?;
    // A same-signature method in another package may occupy a different slot.
    for level in chain[start..index].iter().rev() {
        let Some((candidate, access)) = level.declaration else {
            continue;
        };
        if access & 2 != 0
            || (flags & 5 == 0 && !classes::same_package(&selected.class, &level.class))
        {
            continue;
        }
        if flags & 0x10 != 0 || access & (8 | 0x10000) != 0 {
            return Err(invalid("invalid virtual override"));
        }
        selected = level;
        slot = candidate;
        flags = access;
    }
    if flags & 0x400 != 0 {
        if native_entry {
            return Err(unregistered(target));
        }
        return Err(Error::JavaLinkingUnavailable(
            "abstract virtual target".into(),
        ));
    }
    Ok((selected.class.clone(), slot))
}

fn dispatch_start(
    engine: &Engine,
    dispatch: Dispatch,
    caller: &str,
    chain: &[Level],
    symbolic: usize,
    index: usize,
    flags: u32,
) -> Result<usize, Error> {
    let selected = &chain[index];
    if let Dispatch::Nonvirtual(mirror) = dispatch {
        // A nonvirtual JNI ID must resolve through the supplied class on
        // this receiver. A subclass inheriting the same declaration is OK.
        let queried = chain
            .iter()
            .position(|level| engine.classes.get(&level.class) == Some(&mirror))
            .ok_or_else(|| invalid("nonvirtual mirror outside receiver hierarchy"))?;
        if symbolic != index
            || queried > index
            || (flags & 2 != 0 && queried != index)
            || flags & 0x400 != 0
            || chain[queried..index].iter().any(|level| {
                level.declaration.is_some()
                    || (flags & 5 == 0 && !classes::same_package(&selected.class, &level.class))
            })
        {
            return Err(invalid("nonvirtual mirror and method ID disagree"));
        }
        return Ok(index);
    }
    // invoke-super selects the slot in the caller's immediate superclass,
    // even when the symbolic reference names an older ancestor.
    Ok(match dispatch {
        Dispatch::Super => chain
            .iter()
            .position(|level| level.class == caller)
            .filter(|&at| at < symbolic)
            .map(|at| at + 1)
            .ok_or_else(|| invalid("invoke-super requires a strict ancestor of the caller"))?,
        _ => 0,
    })
}

#[test]
fn unknown_virtual_receiver_identifies_call_and_raw_value() {
    let mut e = Engine::new().unwrap();
    let target = MemberReference {
        owner: "Ltest/Target;".into(),
        name: "read".into(),
        descriptor: "(I)Z".into(),
    };
    for receiver in [0, u64::MAX] {
        let err = resolve(&mut e, "test/Caller", &target, receiver, Dispatch::Virtual).unwrap_err();
        assert!(
            matches!(err, Error::InvalidJavaObject(message) if message == format!(
                "null or unknown virtual receiver: Ltest/Target;->read(I)Z (caller=test/Caller, receiver={receiver})"
            ))
        );
    }
}
