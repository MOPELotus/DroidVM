//! Android 16 Collections.java:4872–4873,5107–5132,5231–5253 and AbstractCollection.isEmpty.
use super::{
    construct, declared, field, fields, throwable, Construction, Dispatch, Engine, Error,
    MemberReference, Operand, Returned,
};
use crate::java::{
    bytecode::Register, classes, constructors::assign, linking::virtual_method, values::Value,
};

pub(super) const ABSTRACT: &str = "java/util/AbstractCollection";
pub(super) const EMPTY: &str = "java/util/Collections$EmptyList";
pub(in crate::java::bytecode) const LIST: &str = "java/util/Collections$SingletonList";
pub(super) const ITER: &str = "java/util/Collections$1";
pub(super) const DESC: &str = "(Ljava/lang/Object;)Ljava/util/List;";
const OBJECT: &str = "Ljava/lang/Object;";

// Android 16 Collections.java:4829,4852–4853. The field read triggers
// class initialization and preserves the VM's shared empty list identity.
pub(in crate::java::bytecode) fn empty_list(
    e: &mut Engine,
    args: &[Register],
) -> Result<Returned, Error> {
    if !args.is_empty() {
        return Err(Error::InvalidJavaMethod(
            "emptyList takes no arguments".into(),
        ));
    }
    let target = field(super::COLLECTIONS, "EMPTY_LIST", "Ljava/util/List;");
    match fields::read(e, super::COLLECTIONS, &target, 2)? {
        Operand::Reference(id)
            if e.java_instances
                .values
                .get(&id)
                .is_some_and(|v| v.class == EMPTY && v.construction == Construction::Complete) =>
        {
            Ok(Returned::Reference(id))
        }
        _ => Err(Error::InvalidJavaField(
            "invalid Collections.EMPTY_LIST".into(),
        )),
    }
}

pub(in crate::java::bytecode) fn factory(
    e: &mut Engine,
    args: &[Register],
) -> Result<Returned, Error> {
    let element = match args {
        [Register::Reference(id)] if crate::java::is_reference_or_null(e, *id) => *id,
        [Register::Word(0)] => 0,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "singletonList expects one reference".into(),
            ))
        }
    };
    classes::initialize_engine(e, LIST, e.current_tid)?;
    let list = construct(
        e,
        &[ABSTRACT, "java/util/AbstractList", LIST],
        |e, id, owner| {
            if owner == LIST {
                assign(e, id, LIST, "element", OBJECT, Value::Reference(element))?;
            }
            Ok(())
        },
    )?;
    Ok(Returned::Reference(list))
}

fn read(e: &mut Engine, id: u64, owner: &str, name: &str) -> Result<u64, Error> {
    let Operand::Reference(value) =
        fields::read_instance(e, owner, &field(owner, name, OBJECT), 2, id)?
    else {
        return Err(Error::InvalidJavaField("invalid singleton element".into()));
    };
    Ok(value)
}

pub(in crate::java::bytecode) fn element(e: &mut Engine, id: u64) -> Result<u64, Error> {
    read(e, id, LIST, "element")
}

pub(super) fn iterator(e: &mut Engine, id: u64) -> Result<Returned, Error> {
    let element = element(e, id)?;
    classes::initialize_engine(e, ITER, e.current_tid)?;
    let it = construct(e, &[ITER], |e, id, _| {
        assign(e, id, ITER, "val$e", OBJECT, Value::Reference(element))?;
        assign(e, id, ITER, "hasNext", "Z", Value::Boolean(true))
    })?;
    Ok(Returned::Reference(it))
}

fn step(e: &mut Engine, id: u64, advance: bool) -> Result<Returned, Error> {
    let flag = field(ITER, "hasNext", "Z");
    let Operand::Word(more) = fields::read_instance(e, ITER, &flag, 3, id)? else {
        return Err(Error::InvalidJavaField(
            "invalid singleton iterator state".into(),
        ));
    };
    if !advance {
        return Ok(Returned::Word(more));
    }
    if more == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/util/NoSuchElementException", 0)?,
        });
    }
    fields::write_instance(e, ITER, "next", &flag, 3, id, Operand::Word(0))?;
    read(e, id, ITER, "val$e").map(Returned::Reference)
}

pub(super) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    interface: bool,
) -> Result<Option<Returned>, Error> {
    let class = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.construction == Construction::Complete)
        .map(|v| v.class.as_str());
    let expected = match (class, target.name.as_str(), target.descriptor.as_str()) {
        (Some(EMPTY), "size", "()I") | (Some(EMPTY), "isEmpty", "()Z") => EMPTY,
        (Some(LIST), "size", "()I") | (Some(LIST), "iterator", "()Ljava/util/Iterator;") => LIST,
        (Some(LIST), "isEmpty", "()Z") => ABSTRACT,
        (Some(ITER), "hasNext", "()Z") | (Some(ITER), "next", "()Ljava/lang/Object;") => ITER,
        _ => return Ok(None),
    };
    let mode = if interface {
        Dispatch::Interface
    } else {
        Dispatch::Virtual
    };
    let (owner, _) = virtual_method(e, caller, target, id, mode)?;
    if owner != expected || !declared(e, expected, &target.name, &target.descriptor)? {
        return Err(Error::InvalidJavaMethod(
            "unexpected singleton dispatch".into(),
        ));
    }
    let result = match target.name.as_str() {
        "size" => Returned::Word(u32::from(expected != EMPTY)),
        // AbstractCollection.isEmpty() tests size() for the singleton. EmptyList overrides it.
        "isEmpty" => Returned::Word(u32::from(expected == EMPTY)),
        "iterator" => iterator(e, id)?,
        _ => step(e, id, target.name == "next")?,
    };
    Ok(Some(result))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        bytecode::{
            cow::{self, COLLECTIONS},
            jni_static, native_virtual,
        },
        linking,
    };

    fn list(e: &mut Engine, arg: Register) -> u64 {
        let target = field(COLLECTIONS, "singletonList", DESC);
        assert_eq!(
            linking::static_method(e, "java/lang/Object", &target).unwrap(),
            COLLECTIONS
        );
        classes::initialize_engine(e, COLLECTIONS, e.current_tid).unwrap();
        let method = cow::definitions(COLLECTIONS)
            .find(|v| v.name == "singletonList")
            .unwrap();
        let Some(Returned::Reference(id)) =
            jni_static::bootstrap(e, COLLECTIONS, &method, &[arg]).unwrap()
        else {
            panic!()
        };
        id
    }

    fn call(e: &mut Engine, id: u64, name: &str) -> Result<Returned, Error> {
        let (owner, desc) = match name {
            "size" => ("java/util/List", "()I"),
            "isEmpty" => ("java/util/List", "()Z"),
            "iterator" => ("java/util/List", "()Ljava/util/Iterator;"),
            "hasNext" => (cow::ITER, "()Z"),
            "next" => (cow::ITER, "()Ljava/lang/Object;"),
            _ => panic!(),
        };
        Ok(native_virtual::modeled_collection_call(
            e,
            "java/lang/Object",
            &field(owner, name, desc),
            id,
            &[Register::Reference(id)],
            true,
        )?
        .unwrap())
    }

    #[test]
    fn empty_list_preserves_the_static_field_identity_across_dex_and_jni() {
        use crate::java::bytecode::{
            execute_static,
            tests::{bootstrap_method_source, ordinary},
        };
        let mut e = Engine::new().unwrap();
        let source = bootstrap_method_source(
            "Ljava/util/Collections;",
            "emptyList",
            "Ljava/util/List;",
            "L",
        );
        let method = cow::definitions(COLLECTIONS)
            .find(|m| m.name == "emptyList")
            .unwrap();
        assert!(matches!(
            jni_static::bootstrap(&mut e, COLLECTIONS, &method, &[Register::Word(0)]),
            Err(Error::InvalidJavaMethod(_))
        ));
        for op in [0x71, 0x77] {
            let caller = ordinary("()Ljava/util/List;", 1, 0, &[op, 0, 0, 0xc, 0x11]);
            let value = execute_static(
                "java/lang/Object",
                &caller,
                Some(&source),
                &[],
                Some(&mut e),
            )
            .unwrap();
            let Value::Reference(id) = e.java_methods.classes[COLLECTIONS].fields
                [&("EMPTY_LIST".into(), "Ljava/util/List;".into())]
            else {
                panic!()
            };
            assert_ne!(id, 0);
            assert_eq!(value, Returned::Reference(id));
            assert_eq!(
                jni_static::bootstrap(&mut e, COLLECTIONS, &method, &[]).unwrap(),
                Some(value)
            );
            assert_eq!(call(&mut e, id, "isEmpty").unwrap(), Returned::Word(1));
        }
    }

    #[test]
    fn empty_list_does_not_substitute_a_new_list_if_initialization_fails() {
        let mut e = Engine::new().unwrap();
        e.java_methods.classes.remove(EMPTY).unwrap();
        assert!(
            matches!(empty_list(&mut e,&[]), Err(Error::JavaClassInitializationUnavailable(name)) if name==EMPTY)
        );
        assert_eq!(
            e.java_methods.classes[COLLECTIONS].fields
                [&("EMPTY_LIST".into(), "Ljava/util/List;".into())],
            Value::Reference(0)
        );
    }

    #[test]
    fn shared_empty_list_overrides_size_and_is_empty_through_both_interfaces() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, COLLECTIONS, 1).unwrap();
        let Value::Reference(id) = e.java_methods.classes[COLLECTIONS].fields
            [&("EMPTY_LIST".into(), "Ljava/util/List;".into())]
        else {
            panic!()
        };
        for owner in ["java/util/List", "java/util/Collection"] {
            for (name, desc, value) in [("size", "()I", 0), ("isEmpty", "()Z", 1)] {
                let target = field(owner, name, desc);
                assert_eq!(
                    native_virtual::modeled_collection_call(
                        &mut e,
                        "java/lang/Object",
                        &target,
                        id,
                        &[Register::Reference(id)],
                        true
                    )
                    .unwrap(),
                    Some(Returned::Word(value))
                );
            }
        }
        e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Failed;
        assert_eq!(
            invoke(
                &mut e,
                "java/lang/Object",
                &field("java/util/List", "isEmpty", "()Z"),
                id,
                true
            )
            .unwrap(),
            None
        );
    }

    #[test]
    fn singleton_iterators_are_independent_and_keep_identity() {
        let mut e = Engine::new().unwrap();
        let element = e.new_string("item").unwrap();
        let id = list(&mut e, Register::Reference(element));
        assert_ne!(id, list(&mut e, Register::Reference(element)));
        assert!(matches!(call(&mut e, id, "size"), Ok(Returned::Word(1))));
        assert!(matches!(call(&mut e, id, "isEmpty"), Ok(Returned::Word(0))));
        let Returned::Reference(a) = call(&mut e, id, "iterator").unwrap() else {
            panic!()
        };
        let Returned::Reference(b) = call(&mut e, id, "iterator").unwrap() else {
            panic!()
        };
        assert_ne!(a, b);
        for it in [a, b] {
            assert!(matches!(call(&mut e, it, "hasNext"), Ok(Returned::Word(1))));
            assert!(matches!(call(&mut e,it,"next"),Ok(Returned::Reference(v)) if v==element));
            assert!(matches!(call(&mut e, it, "hasNext"), Ok(Returned::Word(0))));
            let Err(Error::UncaughtJavaException { object }) = call(&mut e, it, "next") else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/util/NoSuchElementException"
            );
        }
    }

    #[test]
    fn null_is_one_element_and_non_references_are_rejected() {
        let mut e = Engine::new().unwrap();
        let id = list(&mut e, Register::Word(0));
        let Returned::Reference(it) = call(&mut e, id, "iterator").unwrap() else {
            panic!()
        };
        assert!(matches!(
            call(&mut e, it, "next"),
            Ok(Returned::Reference(0))
        ));
        assert!(matches!(call(&mut e, it, "hasNext"), Ok(Returned::Word(0))));
        assert!(factory(&mut e, &[Register::Word(1)]).is_err());
        assert!(factory(&mut e, &[Register::Reference(u64::MAX)]).is_err());
    }
}
