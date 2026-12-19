//! Android 16 Uri.java:1011–1035. The covariant String return has an
//! Object bridge for erased List.get calls.
use super::{segment_at, segment_count, segments::LIST, Engine, Error};
use crate::java::{
    arrays,
    bytecode::{Register, Returned},
    constructors::throwable,
    linking::{virtual_method, Dispatch},
};
use droidvm_apk::dex::{MemberReference, Method};

const GET: &str = "(I)Ljava/lang/Object;";
pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    [
        ("size", "()I", 1),
        ("get", "(I)Ljava/lang/String;", 1),
        ("get", GET, 0x1041),
    ]
    .into_iter()
    .filter(move |_| class == LIST)
    .map(|(name, descriptor, access_flags)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags,
        code: None,
    })
}

pub(in crate::java) fn query(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    interface: bool,
) -> Result<Option<Returned>, Error> {
    if !interface
        || !matches!(
            target.owner.as_str(),
            "Ljava/util/List;" | "Ljava/util/Collection;"
        )
        || !matches!(
            (target.name.as_str(), target.descriptor.as_str()),
            ("size", "()I") | ("get", GET)
        )
        || e.java_instances
            .values
            .get(&id)
            .is_none_or(|obj| obj.class != LIST)
    {
        return Ok(None);
    }
    let (owner, index) = virtual_method(e, caller, target, id, Dispatch::Interface)?;
    let class = &e.java_methods.classes[&owner];
    let method = &class.definition.methods[index];
    if owner != LIST
        || class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.code.is_some()
        || method.access_flags != if target.name == "get" { 0x1041 } else { 1 }
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected Uri.PathSegments method".into(),
        ));
    }
    let count = segment_count(e, id)?;
    let value = match (target.name.as_str(), args) {
        ("size", []) => Returned::Word(count as u32),
        ("get", [Register::Word(index)]) => {
            let index = *index as i32;
            if index >= count {
                return Err(Error::UncaughtJavaException {
                    object: throwable::construct_native(
                        e,
                        "java/lang/IndexOutOfBoundsException",
                        throwable::Message::Reference(0),
                    )?,
                });
            }
            if index < 0 {
                let array = super::segments::data(e, id)?;
                if array == 0 {
                    return Err(Error::UncaughtJavaException {
                        object: throwable::null_with_message(e, "Attempt to read from null array")?,
                    });
                }
                let message = format!("length={}; index={index}", arrays::length(e, array)?);
                return Err(Error::UncaughtJavaException {
                    object: throwable::construct_native(
                        e,
                        "java/lang/ArrayIndexOutOfBoundsException",
                        throwable::Message::Text(&message),
                    )?,
                });
            }
            Returned::Reference(segment_at(e, id, index)?)
        }
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid Uri.PathSegments arguments".into(),
            ))
        }
    };
    Ok(Some(value))
}
