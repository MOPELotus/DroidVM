//! Android 16 Reference.java:110–115 and ART `java_lang_ref_Reference.cc:31–37`.
//! Without concurrent collection, `reference_processor.cc:92–99` returns
//! the current volatile field. A null referent remains observable.
use crate::java::{
    fields::{self, Operand},
    instances::Construction,
    linking::{virtual_method, Dispatch},
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(in crate::java) const OWNER: &str = "java/lang/ref/Reference";
const WEAK: &str = "java/lang/ref/WeakReference";
const GET: &str = "()Ljava/lang/Object;";

pub(in crate::java) fn definition(owner: &str) -> Option<Method> {
    (owner == OWNER).then(|| Method {
        name: "get".into(),
        descriptor: GET.into(),
        access_flags: 1,
        code: None,
    })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("unexpected Reference.get declaration or receiver".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if !matches!(owner, OWNER | WEAK) || name != "get" || desc != GET {
        return Ok(false);
    }
    for class in std::iter::once(OWNER).chain((owner == WEAK).then_some(WEAK)) {
        let runtime = e.java_methods.classes.get(class).ok_or_else(invalid)?;
        if runtime.source.is_some() || runtime.bootstrap_shape.is_none() {
            return Err(invalid());
        }
        let mut methods = runtime
            .definition
            .methods
            .iter()
            .filter(|m| m.name == name && m.descriptor == desc);
        if class == OWNER
            && !methods
                .next()
                .is_some_and(|m| m.access_flags == 1 && m.code.is_none())
        {
            return Err(invalid());
        }
        if methods.next().is_some() {
            return Err(invalid());
        }
    }
    Ok(true)
}

fn field(name: &str, ty: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{OWNER};"),
        name: name.into(),
        descriptor: ty.into(),
    }
}

pub(in crate::java) fn matches_get(target: &MemberReference) -> bool {
    matches!(
        target.owner.as_str(),
        "Ljava/lang/ref/Reference;" | "Ljava/lang/ref/WeakReference;"
    ) && target.name == "get"
        && target.descriptor == GET
}

pub(in crate::java) fn get(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
) -> Result<u64, Error> {
    // Other subclasses can override get(), including PhantomReference.
    if !e
        .java_instances
        .values
        .get(&receiver)
        .is_some_and(|v| v.class == WEAK && v.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    let (owner, _) = virtual_method(e, OWNER, target, receiver, Dispatch::Virtual)?;
    if owner != OWNER || !declared(e, WEAK, &target.name, &target.descriptor)? {
        return Err(invalid());
    }
    if fields::read(e, OWNER, &field("slowPathEnabled", "Z"), 3)? != Operand::Word(0) {
        return Err(Error::JavaLinkingUnavailable(
            "Reference processing slow path".into(),
        ));
    }
    let Operand::Reference(id) = fields::read_instance(
        e,
        OWNER,
        &field("referent", "Ljava/lang/Object;"),
        2,
        receiver,
    )?
    else {
        return Err(invalid());
    };
    if !crate::java::is_reference_or_null(e, id) {
        return Err(invalid());
    }
    Ok(id)
}
