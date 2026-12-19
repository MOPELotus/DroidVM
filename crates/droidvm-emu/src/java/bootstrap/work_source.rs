//! Android 16 ThreadLocalWorkSource.java:40–107 and Message.java:97.
use super::class_value::store;
use crate::java::{
    arrays,
    bytecode::{Register, Returned},
    classes,
    constructors::class_value::construct,
    fields::{self, Operand},
    thread_local,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(in crate::java) const OWNER: &str = "android/os/ThreadLocalWorkSource";
pub(in crate::java) const SUPPLIER: &str = "android/os/ThreadLocalWorkSource$$VmUidSupplier";
const KEY: &str = "sWorkSourceUid";
const LOCAL: &str = "Ljava/lang/ThreadLocal;";
const NONE: i32 = -1;
const METHODS: [(&str, &str); 4] = [
    ("getUid", "()I"),
    ("setUid", "(I)J"),
    ("clear", "()J"),
    ("restore", "(J)V"),
];

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let supplier = construct(e, &[SUPPLIER], |_, _, _| Ok(()))?;
    let key = thread_local::with_initial(e, supplier)?;
    store(e, OWNER, KEY, LOCAL, Operand::Reference(key))
}

pub(in crate::java) fn initial(e: &mut Engine) -> Result<u64, Error> {
    let cell = arrays::allocate(e, OWNER, "[I", 1)?;
    arrays::put_element(e, cell, 0, "[I", &NONE.to_le_bytes())?;
    Ok(cell)
}

fn cell(e: &mut Engine) -> Result<u64, Error> {
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    let field = MemberReference {
        owner: format!("L{OWNER};"),
        name: KEY.into(),
        descriptor: LOCAL.into(),
    };
    let Operand::Reference(key) = fields::read(e, OWNER, &field, 2)? else {
        return Err(Error::InvalidJavaField(KEY.into()));
    };
    let id = e.thread_local_get(key)?;
    if arrays::descriptor(e, id) != Some("[I") {
        return Err(Error::InvalidJavaObject(KEY.into()));
    }
    Ok(id)
}

pub(in crate::java) fn uid(e: &mut Engine) -> Result<i32, Error> {
    let id = cell(e)?;
    let (_, data) = arrays::element(e, id, 0)?;
    Ok(i32::from_le_bytes(
        data.try_into()
            .map_err(|_| Error::InvalidJavaObject(KEY.into()))?,
    ))
}

pub(super) fn restore(e: &mut Engine, value: i32) -> Result<(), Error> {
    let id = cell(e)?;
    arrays::put_element(e, id, 0, "[I", &value.to_le_bytes())
}

fn set_uid(e: &mut Engine, value: i32) -> Result<Returned, Error> {
    let old = uid(e)?;
    restore(e, value)?;
    Ok(Returned::Wide(old as u64))
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|(name, desc)| Method {
            name: name.into(),
            descriptor: desc.into(),
            access_flags: 9,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("unexpected ThreadLocalWorkSource invocation".into())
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
    if !e.java_methods.classes.get(OWNER).is_some_and(|c| {
        c.source.is_none()
            && matches!(
                c.bootstrap_shape.as_ref().map(|s| s.initializer),
                Some(super::shapes::Initializer::WorkSource)
            )
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
            })
    }) {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    method: &Method,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::Word;
    let name = method.name.as_str();
    if method.code.is_some()
        || method.access_flags != 9
        || !declared(e, OWNER, name, &method.descriptor)?
    {
        return Err(invalid());
    }
    match (name, args) {
        ("getUid", []) => uid(e).map(|v| Returned::Word(v as u32)),
        ("setUid", [Word(v)]) => set_uid(e, *v as i32),
        ("clear", []) => set_uid(e, NONE),
        ("restore", [Word(v), Word(_)]) => {
            restore(e, *v as i32)?;
            Ok(Returned::Void)
        }
        _ => Err(invalid()),
    }
}
