//! Android 16 array-backed iterators and Collections.enumeration.
pub(super) mod as_list;
pub(super) mod singleton;
use super::Returned;
use crate::java::{
    arrays,
    constructors::{class_value::construct, throwable},
    fields::{self, Operand},
    instances::Construction,
    linking::{self, Dispatch},
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
pub(in crate::java) const LIST: &str = "java/util/concurrent/CopyOnWriteArrayList";
pub(in crate::java) const ITER: &str = "java/util/Iterator";
pub(in crate::java) const LIST_ITER: &str = "java/util/ListIterator";
pub(in crate::java) const COW: &str = "java/util/concurrent/CopyOnWriteArrayList$COWIterator";
pub(in crate::java) const ENUM: &str = "java/util/Enumeration";
const WRAPPER: &str = "java/util/Collections$3";
pub(in crate::java) const COLLECTIONS: &str = "java/util/Collections";
pub(in crate::java) const AS_LIST: &str = "java/util/Arrays$ArrayList";
const ARRAY_IT: &str = "java/util/Arrays$ArrayItr";
const ARRAY: &str = "[Ljava/lang/Object;";

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let methods: &[(&str, &str)] = match owner {
        singleton::EMPTY => &[("size", "()I"), ("isEmpty", "()Z")],
        singleton::ABSTRACT => &[("isEmpty", "()Z")],
        singleton::LIST => &[("size", "()I"), ("iterator", "()Ljava/util/Iterator;")],
        COLLECTIONS => &[
            ("emptyList", "()Ljava/util/List;"),
            ("singletonList", singleton::DESC),
            (
                "enumeration",
                "(Ljava/util/Collection;)Ljava/util/Enumeration;",
            ),
        ],
        ENUM | WRAPPER => &[
            ("hasMoreElements", "()Z"),
            ("nextElement", "()Ljava/lang/Object;"),
        ],
        LIST => &[("iterator", "()Ljava/util/Iterator;")],
        AS_LIST => &[
            ("iterator", "()Ljava/util/Iterator;"),
            ("size", "()I"),
            ("toArray", "()[Ljava/lang/Object;"),
        ],
        as_list::ARRAYS => &[("asList", as_list::DESC)],
        ITER | LIST_ITER | COW | ARRAY_IT | singleton::ITER => {
            &[("hasNext", "()Z"), ("next", "()Ljava/lang/Object;")]
        }
        _ => &[],
    };
    let access_flags = if owner == as_list::ARRAYS {
        0x89
    } else if owner == COLLECTIONS {
        9
    } else if matches!(owner, ITER | LIST_ITER | ENUM) {
        0x401
    } else {
        1
    };
    methods.iter().map(move |(name, desc)| Method {
        name: (*name).into(),
        descriptor: (*desc).into(),
        access_flags,
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    matches_method(e, owner, name, desc, None)
}

pub(in crate::java) fn jni_declared(e: &Engine, key: &crate::java::Key) -> Result<bool, Error> {
    matches_method(
        e,
        &key.class,
        &key.name,
        &key.descriptor,
        Some(key.is_static),
    )
}

fn matches_method(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: Option<bool>,
) -> Result<bool, Error> {
    let Some(method) = definitions(owner).find(|m| {
        m.name == name
            && m.descriptor == desc
            && is_static.is_none_or(|expected| (m.access_flags & 8 != 0) == expected)
    }) else {
        return Ok(false);
    };
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == desc
                    && m.access_flags == method.access_flags
                    && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod("untrusted iterator method".into()));
    }
    Ok(true)
}

fn field(owner: &str, name: &str, ty: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: ty.into(),
    }
}

fn array(e: &mut Engine, id: u64, owner: &str, name: &str) -> Result<u64, Error> {
    let Operand::Reference(snapshot) =
        fields::read_instance(e, owner, &field(owner, name, ARRAY), 2, id)?
    else {
        return Err(Error::InvalidJavaField("expected iterator array".into()));
    };
    if owner == AS_LIST || owner == ARRAY_IT {
        arrays::length(e, snapshot)?;
    } else if arrays::descriptor(e, snapshot) != Some(ARRAY) {
        return Err(Error::InvalidJavaArray("expected Object[] snapshot".into()));
    }
    Ok(snapshot)
}

fn iterator(e: &mut Engine, id: u64) -> Result<Returned, Error> {
    if e.java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == singleton::LIST && v.construction == Construction::Complete)
    {
        return singleton::iterator(e, id);
    }
    let (list, backing, owner, data) = match e
        .java_instances
        .values
        .get(&id)
        .filter(|o| o.construction == Construction::Complete)
        .map(|o| o.class.as_str())
    {
        Some(LIST) => (LIST, "array", COW, "snapshot"),
        Some(AS_LIST) => (AS_LIST, "a", ARRAY_IT, "a"),
        _ => {
            return Err(Error::InvalidJavaMethod(
                "unsupported collection iterator".into(),
            ))
        }
    };
    let snapshot = array(e, id, list, backing)?;
    let it = construct(e, &[owner], |e, id, _| {
        fields::write_instance(
            e,
            owner,
            "<init>",
            &field(owner, "cursor", "I"),
            0,
            id,
            Operand::Word(0),
        )?;
        fields::write_instance(
            e,
            owner,
            "<init>",
            &field(owner, data, ARRAY),
            2,
            id,
            Operand::Reference(snapshot),
        )
    })?;
    Ok(Returned::Reference(it))
}

pub(super) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    interface: bool,
) -> Result<Option<Returned>, Error> {
    if let Some(value) = singleton::invoke(e, caller, target, id, interface)? {
        return Ok(Some(value));
    }
    let owner = crate::java::classes::name(&target.owner)?;
    if !declared(e, &owner, &target.name, &target.descriptor)?
        || owner == COLLECTIONS
        || interface != matches!(owner.as_str(), ITER | LIST_ITER | ENUM)
    {
        return Ok(None);
    }
    let expected = match owner.as_str() {
        LIST => LIST,
        AS_LIST => AS_LIST,
        ARRAY_IT => ARRAY_IT,
        ITER if e
            .java_instances
            .values
            .get(&id)
            .is_some_and(|o| o.class == ARRAY_IT) =>
        {
            ARRAY_IT
        }
        ENUM | WRAPPER => WRAPPER,
        _ => COW,
    };
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|o| o.class == expected && o.construction == Construction::Complete)
    {
        return Ok(None);
    }
    let dispatch = if interface {
        Dispatch::Interface
    } else {
        Dispatch::Virtual
    };
    let (resolved, _) = linking::virtual_method(e, caller, target, id, dispatch)?;
    if resolved != expected || !declared(e, expected, &target.name, &target.descriptor)? {
        return Err(Error::InvalidJavaMethod(
            "iterator receiver dispatch mismatch".into(),
        ));
    }
    if matches!(expected, LIST | AS_LIST) {
        return iterator(e, id).map(Some);
    }
    if expected == WRAPPER {
        let Operand::Reference(it) = fields::read_instance(e, WRAPPER, &iterator_field(), 2, id)?
        else {
            return Err(Error::InvalidJavaField(
                "invalid enumeration iterator".into(),
            ));
        };
        let name = if target.name == "hasMoreElements" {
            "hasNext"
        } else {
            "next"
        };
        return invoke(e, WRAPPER, &field(ITER, name, &target.descriptor), it, true);
    }
    let snapshot = array(
        e,
        id,
        expected,
        if expected == ARRAY_IT {
            "a"
        } else {
            "snapshot"
        },
    )?;
    let cursor = field(expected, "cursor", "I");
    let Operand::Word(position) = fields::read_instance(e, expected, &cursor, 0, id)? else {
        return Err(Error::InvalidJavaField("invalid cursor".into()));
    };
    let len = arrays::length(e, snapshot)?;
    if position as usize > len {
        return Err(Error::InvalidJavaObject("invalid iterator position".into()));
    }
    let more = (position as usize) < len;
    if target.name == "hasNext" {
        return Ok(Some(Returned::Word(u32::from(more))));
    }
    if !more {
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/util/NoSuchElementException", 0)?,
        });
    }
    let value = arrays::get_reference(e, snapshot, position as i32)?;
    fields::write_instance(
        e,
        expected,
        "next",
        &cursor,
        0,
        id,
        Operand::Word(position + 1),
    )?;
    Ok(Some(Returned::Reference(value)))
}

fn iterator_field() -> MemberReference {
    field(WRAPPER, "i", "Ljava/util/Iterator;")
}

// Android 16 Collections.enumeration captures c.iterator() exactly once.
pub(super) fn enumeration(e: &mut Engine, args: &[super::Register]) -> Result<Returned, Error> {
    let list = match args {
        [super::Register::Reference(id)] => *id,
        [super::Register::Word(0)] => 0,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "enumeration expects a collection".into(),
            ))
        }
    };
    if list == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/lang/NullPointerException", 0)?,
        });
    }
    let Returned::Reference(it) = iterator(e, list)? else {
        unreachable!()
    };
    let id = construct(e, &[WRAPPER], |e, id, _| {
        fields::write_instance(
            e,
            WRAPPER,
            "<init>",
            &iterator_field(),
            2,
            id,
            Operand::Reference(it),
        )
    })?;
    Ok(Returned::Reference(id))
}
