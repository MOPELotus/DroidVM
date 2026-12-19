use super::{Register, Returned};
use crate::java::{
    assignability, classes,
    constructors::{assign, class_value::construct, throwable},
    instances::Construction,
    linking::{self, Dispatch},
    monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
const COLLECTIONS: &str = "java/util/Collections";
const SC: &str = "java/util/Collections$SynchronizedCollection";
const SL: &str = "java/util/Collections$SynchronizedList";
const RA: &str = "java/util/Collections$SynchronizedRandomAccessList";
const LIST: &str = "Ljava/util/List;";
const OBJ: &str = "Ljava/lang/Object;";
const DESC: &str = "(Ljava/util/List;)Ljava/util/List;";
pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    let methods: &[(&str, &str)] = match owner {
        COLLECTIONS => &[("synchronizedList", DESC)],
        SC | "java/util/ArrayList" | "java/util/List" | "java/util/Collection" => &[
            // Android 16 Collection.java:327 and ArrayList.java:375–377.
            ("toArray", "()[Ljava/lang/Object;"),
            ("contains", "(Ljava/lang/Object;)Z"),
            ("clear", "()V"),
            ("size", "()I"),
            ("isEmpty", "()Z"),
            ("iterator", "()Ljava/util/Iterator;"),
        ],
        "java/util/ArrayList$Itr" => &[("hasNext", "()Z"), ("next", "()Ljava/lang/Object;")],
        _ => &[],
    };
    methods
        .iter()
        // hash_set already declares both on Collection.
        .filter(move |(name, _)| {
            owner != "java/util/Collection" || !matches!(*name, "size" | "isEmpty")
        })
        .map(move |(name, desc)| Method {
            name: (*name).into(),
            descriptor: (*desc).into(),
            access_flags: if owner == COLLECTIONS {
                9
            } else if matches!(owner, "java/util/List" | "java/util/Collection") {
                0x401
            } else {
                1
            },
            code: None,
        })
        .chain(
            matches!(
                owner,
                "java/util/ArrayList" | "java/util/List" | "java/util/Collection"
            )
            .then(|| Method {
                name: "addAll".into(),
                descriptor: "(Ljava/util/Collection;)Z".into(),
                access_flags: if owner == "java/util/ArrayList" {
                    1
                } else {
                    0x401
                },
                code: None,
            }),
        )
        .chain(
            ["get", "remove"]
                .into_iter()
                .filter(move |_| matches!(owner, "java/util/List" | "java/util/ArrayList"))
                .map(move |name| Method {
                    name: name.into(),
                    descriptor: "(I)Ljava/lang/Object;".into(),
                    access_flags: if owner == "java/util/List" { 0x401 } else { 1 },
                    code: None,
                }),
        )
        .chain((owner == SC).then(|| Method {
            name: "add".into(),
            descriptor: "(Ljava/lang/Object;)Z".into(),
            access_flags: 1,
            code: None,
        }))
}
// Only the factory is static. The same table supplies the concrete and
// interface declarations used to dispatch operations on the returned list.
pub(in crate::java) fn declared_static(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    Ok(owner == COLLECTIONS && declared(e, owner, name, desc)?)
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    let Some(m) = definitions(owner)
        .chain(crate::java::array_list::definition(owner))
        .find(|m| m.name == name && m.descriptor == desc)
    else {
        return Ok(false);
    };
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|v| {
                v.name == m.name
                    && v.descriptor == m.descriptor
                    && v.access_flags == m.access_flags
                    && v.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "untrusted synchronized list declaration".into(),
        ));
    }
    Ok(true)
}
fn invalid() -> Error {
    Error::InvalidJavaObject("invalid synchronized list state".into())
}
fn trusted(e: &Engine, owner: &str) -> Result<(), Error> {
    use crate::java::bootstrap::shapes::Initializer;
    let c = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    let (parent, interfaces, fields) = match owner {
        SC => (
            "java/lang/Object",
            vec!["Ljava/util/Collection;", "Ljava/io/Serializable;"],
            vec![
                ("c", "Ljava/util/Collection;", 16),
                ("mutex", OBJ, 16),
                ("serialVersionUID", "J", 26),
            ],
        ),
        SL => (
            SC,
            vec![LIST],
            vec![("list", LIST, 16), ("serialVersionUID", "J", 26)],
        ),
        RA => (
            SL,
            vec!["Ljava/util/RandomAccess;"],
            vec![("serialVersionUID", "J", 26)],
        ),
        _ => return Err(invalid()),
    };
    if c.source.is_some()
        || !c
            .bootstrap_shape
            .as_ref()
            .is_some_and(|s| matches!(s.initializer, Initializer::Empty))
        || c.definition.parent.as_deref() != Some(format!("L{parent};").as_str())
        || c.definition.access_flags != 0
        || c.definition.interfaces != interfaces
        || c.definition.fields.len() != fields.len()
        || !fields.iter().all(|(name, desc, flags)| {
            c.definition
                .fields
                .iter()
                .any(|f| f.name == *name && f.descriptor == *desc && f.access_flags == *flags)
        })
    {
        return Err(invalid());
    }
    Ok(())
}
pub(super) fn factory(e: &mut Engine, args: &[Register]) -> Result<Returned, Error> {
    let backing = match args {
        [Register::Reference(id)] => *id,
        [Register::Word(0)] => 0,
        _ => return Err(invalid()),
    };
    if backing == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/lang/NullPointerException", 0)?,
        });
    }
    if !assignability::reference(e, backing, LIST)? {
        return Err(invalid());
    }
    for c in [SC, SL, RA] {
        trusted(e, c)?;
    }
    let ra = assignability::reference(e, backing, "Ljava/util/RandomAccess;")?;
    let chain = if ra { vec![SC, SL, RA] } else { vec![SC, SL] };
    for c in &chain {
        classes::initialize_engine(e, c, e.current_tid)?;
    }
    let id = construct(e, &chain, |e, id, c| {
        if c == SC {
            assign(
                e,
                id,
                c,
                "c",
                "Ljava/util/Collection;",
                Value::Reference(backing),
            )?;
            assign(e, id, c, "mutex", OBJ, Value::Reference(id))?;
        }
        if c == SL {
            assign(e, id, c, "list", LIST, Value::Reference(backing))?;
        }
        Ok(())
    })?;
    Ok(Returned::Reference(id))
}
pub(super) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    interface: bool,
) -> Result<Option<Returned>, Error> {
    invoke_depth(e, caller, target, id, args, interface, 0)
}
fn invoke_depth(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    interface: bool,
    depth: usize,
) -> Result<Option<Returned>, Error> {
    if depth >= 256 {
        return Err(invalid());
    }
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|o| matches!(o.class.as_str(), SL | RA))
    {
        return Ok(None);
    }
    let owner = classes::name(&target.owner)?;
    if !definitions(SC).any(|m| m.name == target.name && m.descriptor == target.descriptor) {
        return Ok(None);
    }
    declared(e, SC, &target.name, &target.descriptor)?;
    let (resolved, _) = linking::virtual_method(
        e,
        caller,
        target,
        id,
        if interface {
            Dispatch::Interface
        } else {
            Dispatch::Virtual
        },
    )?;
    if resolved != SC {
        return Err(invalid());
    }
    for c in [SC, SL, RA] {
        trusted(e, c)?;
    }
    let o = &e.java_instances.values[&id];
    if o.construction != Construction::Complete {
        return Err(invalid());
    }
    let get = |owner: &str, name: &str, ty: &str| match o.fields.get(&(
        owner.into(),
        name.into(),
        ty.into(),
    )) {
        Some(Value::Reference(v)) => Ok(*v),
        _ => Err(invalid()),
    };
    let backing = get(SC, "c", "Ljava/util/Collection;")?;
    if backing == 0 || get(SL, "list", LIST)? != backing || get(SC, "mutex", OBJ)? != id {
        return Err(invalid());
    }
    if target.name != "iterator" {
        monitor::check_synchronized(e, id)?;
    }
    let forwarded = MemberReference {
        owner: LIST.into(),
        name: target.name.clone(),
        descriptor: target.descriptor.clone(),
    };
    if let Some(v) = invoke_depth(e, SL, &forwarded, backing, args, true, depth + 1)? {
        return Ok(Some(v));
    }
    if let Some(v) = crate::java::array_list::invoke(e, SL, &forwarded, backing, args, true)? {
        return Ok(Some(v));
    }
    if args.is_empty() {
        if let Some(v) = super::cow::invoke(e, SL, &forwarded, backing, true)? {
            return Ok(Some(v));
        }
    }
    let _ = owner;
    Err(Error::JavaLinkingUnavailable(
        "unsupported synchronized list backing operation".into(),
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    fn target(owner: &str, name: &str, desc: &str) -> MemberReference {
        MemberReference {
            owner: owner.into(),
            name: name.into(),
            descriptor: desc.into(),
        }
    }
    fn wrap(e: &mut Engine, id: u64) -> u64 {
        let Returned::Reference(v) = factory(e, &[Register::Reference(id)]).unwrap() else {
            panic!()
        };
        v
    }
    fn call(e: &mut Engine, id: u64, name: &str, desc: &str, args: &[Register]) -> Returned {
        let t = target(LIST, name, desc);
        invoke(e, "java/lang/Object", &t, id, args, true)
            .unwrap()
            .unwrap()
    }
    #[test]
    fn factory_linking_and_live_interface_forwarding() {
        let mut e = Engine::new().unwrap();
        let t = target("Ljava/util/Collections;", "synchronizedList", DESC);
        assert_eq!(
            linking::static_method(&mut e, "java/lang/Object", &t).unwrap(),
            COLLECTIONS
        );
        assert!(declared(&e, COLLECTIONS, "synchronizedList", DESC).unwrap());
        assert!(factory(&mut e, &[Register::Word(0)]).is_err());
        let list = crate::java::array_list::new(&mut e).unwrap();
        let wrapper = wrap(&mut e, list);
        assert_eq!(e.java_instances.values[&wrapper].class, RA);
        assert_ne!(wrapper, list);
        assert_ne!(wrap(&mut e, list), wrapper);
        let outer = wrap(&mut e, wrapper);
        assert_ne!(outer, wrapper);
        let listener = e.new_string("listener").unwrap();
        let arg = [Register::Reference(listener)];
        assert!(matches!(
            call(&mut e, outer, "contains", "(Ljava/lang/Object;)Z", &arg),
            Returned::Word(0)
        ));
        assert!(matches!(
            call(&mut e, outer, "add", "(Ljava/lang/Object;)Z", &arg),
            Returned::Word(1)
        ));
        assert_eq!(
            crate::java::array_list::contents(&e, list).unwrap(),
            vec![listener]
        );
        assert!(matches!(
            call(&mut e, outer, "contains", "(Ljava/lang/Object;)Z", &arg),
            Returned::Word(1)
        ));
        let Returned::Reference(it) =
            call(&mut e, wrapper, "iterator", "()Ljava/util/Iterator;", &[])
        else {
            panic!()
        };
        let more = target("Ljava/util/Iterator;", "hasNext", "()Z");
        let next = target("Ljava/util/Iterator;", "next", "()Ljava/lang/Object;");
        assert!(matches!(
            crate::java::array_list::invoke(&mut e, "java/lang/Object", &more, it, &[], true)
                .unwrap(),
            Some(Returned::Word(1))
        ));
        assert!(
            matches!(crate::java::array_list::invoke(&mut e,"java/lang/Object",&next,it,&[],true).unwrap(),Some(Returned::Reference(v)) if v==listener)
        );
        assert!(
            crate::java::array_list::invoke(&mut e, "java/lang/Object", &next, it, &[], true)
                .is_err()
        );
        call(&mut e, wrapper, "clear", "()V", &[]);
        assert_eq!(
            crate::java::array_list::contents(&e, list).unwrap(),
            Vec::<u64>::new()
        );
        assert!(
            crate::java::array_list::invoke(&mut e, "java/lang/Object", &next, it, &[], true)
                .is_err()
        );
        call(
            &mut e,
            wrapper,
            "add",
            "(Ljava/lang/Object;)Z",
            &[Register::Word(0)],
        );
        assert!(matches!(
            call(
                &mut e,
                wrapper,
                "contains",
                "(Ljava/lang/Object;)Z",
                &[Register::Word(0)]
            ),
            Returned::Word(1)
        ));
    }
}

#[test]
fn factory_non_random_access_jni_id_and_invalid_state() {
    use crate::java::{method_ids, Key};
    use std::sync::Arc;
    let mut e = Engine::new().unwrap();
    let key = Key {
        class: COLLECTIONS.into(),
        name: "synchronizedList".into(),
        descriptor: DESC.into(),
        is_static: true,
    };
    assert!(method_ids::discover(&mut e, &key).unwrap());
    assert_ne!(method_ids::intern(&mut e, &key).unwrap(), 0);
    let name = "test/PlainList";
    let mut class = e.java_methods.classes[SC].clone();
    let def = Arc::make_mut(&mut class.definition);
    def.name = format!("L{name};");
    def.access_flags = 1;
    def.interfaces = vec![LIST.into()];
    def.fields.clear();
    def.methods.clear();
    class.fields.clear();
    class.state = crate::java::classes::State::Initialized;
    e.java_methods.classes.insert(name.into(), class);
    let backing = construct(&mut e, &[name], |_, _, _| Ok(())).unwrap();
    let Returned::Reference(wrapper) = factory(&mut e, &[Register::Reference(backing)]).unwrap()
    else {
        panic!()
    };
    assert_eq!(e.java_instances.values[&wrapper].class, SL);
    let fields = &e.java_instances.values[&wrapper].fields;
    for (owner, name, ty, value) in [
        (SC, "c", "Ljava/util/Collection;", backing),
        (SL, "list", LIST, backing),
        (SC, "mutex", OBJ, wrapper),
    ] {
        assert_eq!(
            fields[&(owner.into(), name.into(), ty.into())],
            Value::Reference(value)
        );
    }
    let target = MemberReference {
        owner: LIST.into(),
        name: "clear".into(),
        descriptor: "()V".into(),
    };
    assert!(invoke(&mut e, "java/lang/Object", &target, wrapper, &[], true).is_err());
    e.java_instances
        .values
        .get_mut(&wrapper)
        .unwrap()
        .fields
        .remove(&(SC.into(), "mutex".into(), OBJ.into()));
    assert!(invoke(&mut e, "java/lang/Object", &target, wrapper, &[], true).is_err());
    let wrong = e.new_string("not a List").unwrap();
    assert!(factory(&mut e, &[Register::Reference(wrong)]).is_err());
    let Err(Error::UncaughtJavaException { object }) = factory(&mut e, &[Register::Word(0)]) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    let def = Arc::make_mut(
        &mut e
            .java_methods
            .classes
            .get_mut(COLLECTIONS)
            .unwrap()
            .definition,
    );
    def.methods
        .iter_mut()
        .find(|m| m.name == "synchronizedList")
        .unwrap()
        .access_flags = 1;
    assert!(declared(&e, COLLECTIONS, "synchronizedList", DESC).is_err());
}
