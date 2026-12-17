//! Android 16 Context.java:1000–1002. `Context.getString(int)` calls
//! `getResources()` and `Resources.getString(int)` via virtual dispatch.
use super::{resolve_query, Engine, Error, MemberReference, Register, Returned, BASE};
use crate::java::{bytecode::execute_entry, linking::Dispatch};

const CONTEXT: &str = "android/content/Context";

pub(super) fn get(e: &mut Engine, id: u64, args: &[Register]) -> Result<Returned, Error> {
    if !matches!(args, [Register::Word(_)])
        || !crate::java::native_methods::check_context_declaration(
            e,
            CONTEXT,
            "getString",
            "(I)Ljava/lang/String;",
        )?
    {
        return Err(Error::InvalidJavaMethod("invalid Context.getString".into()));
    }
    let resources = call(
        e,
        id,
        BASE,
        "getResources",
        "()Landroid/content/res/Resources;",
        &[],
    )?;
    call(
        e,
        resources,
        "Landroid/content/res/Resources;",
        "getString",
        "(I)Ljava/lang/String;",
        args,
    )
    .map(Returned::Reference)
}

pub(super) fn call(
    e: &mut Engine,
    id: u64,
    owner: &str,
    name: &str,
    descriptor: &str,
    args: &[Register],
) -> Result<u64, Error> {
    let target = MemberReference {
        owner: owner.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    let mut result = None;
    if let Some(frame) = resolve_query(
        CONTEXT,
        &mut result,
        e,
        &target,
        id,
        args,
        Dispatch::Virtual,
    )? {
        result = Some(execute_entry(frame, Some(e))?);
    }
    match result {
        Some(Returned::Reference(value)) => Ok(value),
        _ => Err(Error::InvalidJavaMethod(
            "invalid resource query result".into(),
        )),
    }
}
