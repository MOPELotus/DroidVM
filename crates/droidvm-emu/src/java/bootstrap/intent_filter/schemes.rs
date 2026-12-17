//! Android 16 IntentFilter.java:1130–1162. The list is allocated on the first
//! add, even when interning a null scheme subsequently throws.
use super::{assign, Engine, Error, Value, OWNER};
use crate::java::{
    array_list,
    bytecode::{Register, Returned},
    constructors::throwable,
    instances::Construction,
};
use droidvm_apk::dex::MemberReference;

const LIST: &str = "Ljava/util/ArrayList;";
const FIELD: &str = "mDataSchemes";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid IntentFilter data scheme list".into())
}

fn call(
    e: &mut Engine,
    list: u64,
    name: &str,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    if list == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let target = MemberReference {
        owner: LIST.into(),
        name: name.into(),
        descriptor: desc.into(),
    };
    array_list::invoke(e, OWNER, &target, list, args, false)?.ok_or_else(invalid)
}

pub(super) fn invoke(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    let obj = e
        .java_instances
        .values
        .get(&id)
        .filter(|o| {
            o.construction == Construction::Complete && o.constructed_owners.contains(OWNER)
        })
        .ok_or_else(invalid)?;
    let Some(&Value::Reference(mut list)) =
        obj.fields.get(&(OWNER.into(), FIELD.into(), LIST.into()))
    else {
        return Err(invalid());
    };
    let input = match (name, args) {
        ("countDataSchemes", []) if list == 0 => return Ok(Returned::Word(0)),
        ("countDataSchemes", []) => return call(e, list, "size", "()I", args),
        ("getDataScheme", [Register::Word(_)]) => {
            return call(e, list, "get", "(I)Ljava/lang/Object;", args)
        }
        ("hasDataScheme" | "addDataScheme", [Register::Reference(s)]) => *s,
        ("hasDataScheme" | "addDataScheme", [Register::Word(0)]) => 0,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid IntentFilter data scheme arguments".into(),
            ))
        }
    };
    if list == 0 {
        if name == "hasDataScheme" {
            return Ok(Returned::Word(0));
        }
        list = array_list::new(e)?;
        assign(e, id, OWNER, FIELD, LIST, Value::Reference(list))?;
    }
    let present = call(e, list, "contains", "(Ljava/lang/Object;)Z", args)?;
    if name == "hasDataScheme" {
        return Ok(present);
    }
    if matches!(present, Returned::Word(0)) {
        if input == 0 {
            return Err(Error::UncaughtJavaException {
                object: throwable::throw_null(e)?,
            });
        }
        let scheme = crate::strings::intern_object(e, input)?;
        array_list::append(e, list, scheme)?;
    }
    Ok(Returned::Void)
}
