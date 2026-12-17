//! Android 16 libcore Enum.java:100–102,126–128,199–205,221–224.
use crate::java::{
    assignability,
    bytecode::{Register, Returned},
    constructors::throwable,
    instances::{Construction, Instance},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const OWNER: &str = "java/lang/Enum";
const METHODS: [(&str, &str); 3] = [
    ("name", "()Ljava/lang/String;"),
    ("ordinal", "()I"),
    ("compareTo", "(Ljava/lang/Enum;)I"),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 0x11,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid Enum accessor or receiver".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !METHODS.contains(&(name, desc)) {
        return Ok(false);
    }
    let class = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    let mut methods = class
        .definition
        .methods
        .iter()
        .filter(|m| m.name == name && m.descriptor == desc);
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || !methods
            .next()
            .is_some_and(|m| m.access_flags == 0x11 && m.code.is_none())
        || methods.next().is_some()
    {
        return Err(invalid());
    }
    Ok(true)
}

fn instance(e: &mut Engine, id: u64) -> Result<&Instance, Error> {
    if !assignability::reference(e, id, "Ljava/lang/Enum;")? {
        return Err(invalid());
    }
    let obj = e.java_instances.values.get(&id).ok_or_else(invalid)?;
    if !obj.constructed_owners.contains(OWNER)
        || !(obj.construction == Construction::Complete
            || obj.construction == Construction::Running(e.current_tid))
    {
        return Err(invalid());
    }
    Ok(obj)
}

fn order_key(e: &mut Engine, id: u64) -> Result<(String, i32), Error> {
    let obj = instance(e, id)?;
    let Some(&Value::Int(index)) = obj
        .fields
        .get(&(OWNER.into(), "ordinal".into(), "I".into()))
    else {
        return Err(invalid());
    };
    let class = obj.class.clone();
    let parent = e
        .java_methods
        .classes
        .get(&class)
        .and_then(|c| c.definition.parent.as_deref())
        .ok_or_else(invalid)?;
    let owner = if parent == "Ljava/lang/Enum;" {
        class
    } else {
        crate::java::classes::name(parent)?
    };
    Ok((owner, index))
}

fn compare(e: &mut Engine, id: u64, args: &[Register]) -> Result<Returned, Error> {
    let (owner, ordinal) = order_key(e, id)?;
    let other = match args {
        [Register::Word(0) | Register::Reference(0)] => {
            let message = concat!(
                "Attempt to invoke virtual method 'java.lang.Class java.lang.Object.getClass()'",
                " on a null object reference"
            );
            return Err(Error::UncaughtJavaException {
                object: throwable::null_with_message(e, message)?,
            });
        }
        [Register::Reference(other)] => *other,
        _ => return Err(invalid()),
    };
    let (other_owner, other_ordinal) = order_key(e, other)?;
    if owner != other_owner {
        return Err(Error::UncaughtJavaException {
            object: throwable::construct_native(
                e,
                "java/lang/ClassCastException",
                throwable::Message::Reference(0),
            )?,
        });
    }
    Ok(Returned::Word(ordinal.wrapping_sub(other_ordinal) as u32))
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    if name == "compareTo" {
        return compare(e, id, args);
    }
    if !args.is_empty() {
        return Err(invalid());
    }
    let obj = instance(e, id)?;
    let descriptor = if name == "name" {
        "Ljava/lang/String;"
    } else {
        "I"
    };
    match (
        name,
        obj.fields
            .get(&(OWNER.into(), name.into(), descriptor.into()))
            .cloned(),
    ) {
        ("name", Some(Value::Reference(label)))
            if label == 0 || crate::strings::is_string(e, label) =>
        {
            Ok(Returned::Reference(label))
        }
        ("ordinal", Some(Value::Int(index))) => Ok(Returned::Word(index as u32)),
        _ => Err(invalid()),
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn constant(e: &mut Engine, class: &str, label: &str) -> u64 {
        crate::java::classes::initialize_engine(e, class, e.current_tid).unwrap();
        let Value::Reference(id) =
            e.java_methods.classes[class].fields[&(label.into(), format!("L{class};"))]
        else {
            panic!()
        };
        id
    }

    #[test]
    fn comparison_returns_ordinal_difference_and_throws_guest_exceptions() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let a = constant(&mut e, "java/util/concurrent/TimeUnit", "NANOSECONDS");
        let b = constant(&mut e, "java/util/concurrent/TimeUnit", "DAYS");
        assert!(declared(&e, OWNER, "compareTo", "(Ljava/lang/Enum;)I").unwrap());
        for (left, right, want) in [(a, b, -6i32), (b, a, 6), (a, a, 0)] {
            assert_eq!(
                invoke(&mut e, left, "compareTo", &[Register::Reference(right)]).unwrap(),
                Returned::Word(want as u32)
            );
        }
        let c = constant(&mut e, "java/io/File$PathStatus", "CHECKED");
        for (arg, ty) in [
            (Register::Word(0), "java/lang/NullPointerException"),
            (Register::Reference(0), "java/lang/NullPointerException"),
            (Register::Reference(c), "java/lang/ClassCastException"),
        ] {
            let Err(Error::UncaughtJavaException { object }) =
                invoke(&mut e, a, "compareTo", &[arg])
            else {
                panic!()
            };
            assert_eq!(e.java_instances.values[&object].class, ty);
        }
        assert!(invoke(&mut e, a, "compareTo", &[]).is_err());
    }
}
