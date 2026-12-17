//! Android 16 Boolean.java, lines 63–114, 162–184.
use super::super::{
    boxed::BOOLEAN,
    constructors,
    fields::{self, Operand},
    types,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
const DESC: &str = "Ljava/lang/Boolean;";
fn member(name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: DESC.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}
pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    if owner != BOOLEAN {
        return Err(Error::InvalidJavaMethod(
            "invalid Boolean initializer owner".into(),
        ));
    }
    for (field, bit) in [("TRUE", true), ("FALSE", false)] {
        let id = super::super::instances::allocate(e, BOOLEAN, DESC)?;
        if !constructors::invoke_with_boolean(e, &member("<init>", "(Z)V"), id, Some(bit))? {
            return Err(Error::InvalidJavaMethod(
                "missing Boolean constructor".into(),
            ));
        }
        fields::write(
            e,
            BOOLEAN,
            "<clinit>",
            &member(field, DESC),
            2,
            Operand::Reference(id),
        )?;
    }
    let primitive = types::resolve(e, BOOLEAN, "Z")?;
    fields::write(
        e,
        BOOLEAN,
        "<clinit>",
        &member("TYPE", "Ljava/lang/Class;"),
        2,
        Operand::Reference(primitive),
    )
}
pub(in crate::java) fn value_of(e: &mut Engine, bit: bool) -> Result<u64, Error> {
    let field = member(if bit { "TRUE" } else { "FALSE" }, DESC);
    match fields::read(e, BOOLEAN, &field, 2)? {
        Operand::Reference(id) => Ok(id),
        _ => Err(Error::InvalidJavaField("invalid Boolean singleton".into())),
    }
}
pub(in crate::java) fn unbox(e: &mut Engine, id: u64) -> Result<u32, Error> {
    if !e.java_instances.values.get(&id).is_some_and(|o| {
        o.class == BOOLEAN && o.construction == super::super::instances::Construction::Complete
    }) {
        return Err(Error::InvalidJavaObject(
            "expected constructed Boolean".into(),
        ));
    }
    match fields::read_instance(e, BOOLEAN, &member("value", "Z"), 3, id)? {
        Operand::Word(word) => Ok(word),
        _ => Err(Error::InvalidJavaField("invalid Boolean.value".into())),
    }
}

#[cfg(test)]
#[test]
fn a_different_thread_cannot_construct_during_class_initialization() {
    use super::super::{
        classes::{self, State},
        instances::{self, Construction},
    };
    let mut e = Engine::new().unwrap();
    let tid = e.current_tid;
    classes::initialize_engine(&mut e, BOOLEAN, tid).unwrap();
    let id = instances::allocate(&mut e, BOOLEAN, DESC).unwrap();
    e.java_methods.classes.get_mut(BOOLEAN).unwrap().state = State::Initializing(tid + 1);
    assert!(matches!(
        constructors::invoke_with_boolean(&mut e, &member("<init>", "(Z)V"), id, Some(true)),
        Err(Error::InvalidJavaObject(_))
    ));
    assert_eq!(
        e.java_instances.values[&id].construction,
        Construction::Allocated
    );
}
