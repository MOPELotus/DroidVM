//! Internal constructors for `ClassValue` and `Enum` objects, before publication.
use super::{assign, declarations, invalid, run_owner, Construction, Value};
use crate::{
    java::{classes::State, instances},
    Engine, Error,
};

const REFERENCE: &str = "java/lang/ref/Reference";
const WEAK: &str = "java/lang/ref/WeakReference";
const ENTRY: &str = "java/lang/ClassValue$Entry";
const OBJECT: &str = "java/lang/Object";

// The chain is listed from the first subclass of Object to the allocated
// class. Run Object.<init> normally and apply each pinned body in order.
pub(in crate::java) fn construct(
    e: &mut Engine,
    chain: &[&str],
    body: impl FnMut(&mut Engine, u64, &str) -> Result<(), Error>,
) -> Result<u64, Error> {
    construct_on(e, chain, None, body)
}

pub(in crate::java) fn construct_on(
    e: &mut Engine,
    chain: &[&str],
    receiver: Option<u64>,
    mut body: impl FnMut(&mut Engine, u64, &str) -> Result<(), Error>,
) -> Result<u64, Error> {
    let owner = *chain
        .last()
        .ok_or_else(|| invalid("missing constructor owner"))?;
    let root = declarations()
        .iter()
        .find(|d| d.class == OBJECT && d.descriptor == "()V")
        .ok_or_else(|| invalid("missing Object constructor"))?;
    let id = match receiver {
        None => instances::allocate(e, owner, &format!("L{owner};"))?,
        Some(id)
            if e.java_instances
                .values
                .get(&id)
                .is_some_and(|v| v.class == owner && v.construction == Construction::Allocated) =>
        {
            id
        }
        Some(_) => return Err(invalid("unexpected constructor receiver")),
    };
    let result = (|| {
        let mut parent = OBJECT;
        for &name in chain {
            let class = e
                .java_methods
                .classes
                .get(name)
                .ok_or_else(|| invalid("missing constructor class"))?;
            if class.source.is_some()
                || class.bootstrap_shape.is_none()
                || class.definition.parent.as_deref() != Some(format!("L{parent};").as_str())
                || !(class.state == State::Initialized
                    || class.state == State::Initializing(e.current_tid))
            {
                return Err(invalid("invalid bootstrap constructor hierarchy"));
            }
            parent = name;
        }
        e.java_instances.values.get_mut(&id).unwrap().construction =
            Construction::Running(e.current_tid);
        run_owner(e, id, root, None)?;
        for &name in chain {
            body(e, id, name)?;
            e.java_instances
                .values
                .get_mut(&id)
                .unwrap()
                .constructed_owners
                .insert(name.into());
        }
        Ok(())
    })();
    if let Err(error) = result {
        if receiver.is_none() {
            // FinalizerReference.add published its referent at allocation.
            // Preserve that object and all partial field writes, but never
            // let the abandoned constructor remain active on this thread.
            if !e.java_instances.discard_unpublished(id) {
                e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Failed;
            }
        } else {
            e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Allocated;
        }
        return Err(error);
    }
    e.java_instances.values.get_mut(&id).unwrap().construction = Construction::Complete;
    Ok(id)
}

// The two-argument dead entry has a null value. The one-argument
// promise holds its own identity, with a weak reference to the version.
pub(in crate::java) fn entry(e: &mut Engine, version: Option<u64>) -> Result<u64, Error> {
    construct(e, &[REFERENCE, WEAK, ENTRY], |e, id, name| match name {
        REFERENCE => {
            assign(
                e,
                id,
                name,
                "referent",
                "Ljava/lang/Object;",
                Value::Reference(version.unwrap_or(0)),
            )?;
            assign(
                e,
                id,
                name,
                "queue",
                "Ljava/lang/ref/ReferenceQueue;",
                Value::Reference(0),
            )
        }
        WEAK => Ok(()),
        ENTRY => assign(
            e,
            id,
            name,
            "value",
            "Ljava/lang/Object;",
            Value::Reference(if version.is_some() { id } else { 0 }),
        ),
        _ => Err(invalid("unknown Entry constructor")),
    })
}

const CV: &str = "java/lang/ClassValue";
const VERSION: &str = "java/lang/ClassValue$Version";
const IDENTITY: &str = "java/lang/ClassValue$Identity";
const ATOMIC: &str = "java/util/concurrent/atomic/AtomicInteger";

// ClassValue masks the previous counter value, ThreadLocal uses all bits.
fn next_hash(e: &mut Engine) -> Result<i32, Error> {
    let fields = &e.java_methods.classes[CV].fields;
    let (Some(Value::Reference(counter)), Some(Value::Int(increment)), Some(Value::Int(mask))) = (
        fields.get(&("nextHashCode".into(), format!("L{ATOMIC};"))),
        fields.get(&("HASH_INCREMENT".into(), "I".into())),
        fields.get(&("HASH_MASK".into(), "I".into())),
    ) else {
        return Err(invalid("missing ClassValue hash fields"));
    };
    let mask = *mask;
    let old = crate::java::atomic::get_and_add(e, *counter, *increment)?;
    Ok(old & mask)
}

pub(in crate::java) fn enum_cache(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[CV, "java/lang/Enum$1"], |e, id, name| {
        if name == CV {
            let hash = next_hash(e)?;
            assign(e, id, CV, "hashCodeForCache", "I", Value::Int(hash))?;
            let identity = construct(e, &[IDENTITY], |_, _, _| Ok(()))?;
            assign(
                e,
                id,
                CV,
                "identity",
                "Ljava/lang/ClassValue$Identity;",
                Value::Reference(identity),
            )?;
            let version = construct(e, &[VERSION], |e, version, _| {
                let promise = entry(e, Some(version))?;
                assign(
                    e,
                    version,
                    VERSION,
                    "promise",
                    "Ljava/lang/ClassValue$Entry;",
                    Value::Reference(promise),
                )?;
                assign(
                    e,
                    version,
                    VERSION,
                    "classValue",
                    "Ljava/lang/ClassValue;",
                    Value::Reference(id),
                )
            })?;
            assign(
                e,
                id,
                CV,
                "version",
                "Ljava/lang/ClassValue$Version;",
                Value::Reference(version),
            )?;
        }
        Ok(())
    })
}
pub(in crate::java) fn enum_constant(
    e: &mut Engine,
    owner: &str,
    label: &str,
    ordinal: i32,
) -> Result<u64, Error> {
    let literal = crate::strings::intern_units(e, &label.encode_utf16().collect::<Vec<_>>())?;
    construct(e, &["java/lang/Enum", owner], |e, id, name| {
        if name == "java/lang/Enum" {
            enum_fields(e, id, literal, ordinal)?;
        }
        Ok(())
    })
}

const ENUM: &str = "java/lang/Enum";

pub(in crate::java) fn enum_fields(
    e: &mut Engine,
    id: u64,
    label: u64,
    ordinal: i32,
) -> Result<(), Error> {
    assign(
        e,
        id,
        ENUM,
        "name",
        "Ljava/lang/String;",
        Value::Reference(label),
    )?;
    assign(e, id, ENUM, "ordinal", "I", Value::Int(ordinal))
}

// Enum.java: protected Enum(String name, int ordinal). The enclosing
// DEX constructor remains responsible for completing the receiver.
pub(in crate::java) fn enum_super(
    e: &mut Engine,
    id: u64,
    label: u64,
    ordinal: i32,
) -> Result<(), Error> {
    let class = &e.java_methods.classes[ENUM];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || class.state != State::Initialized
        || class.definition.parent.as_deref() != Some("Ljava/lang/Object;")
        || (label != 0 && !crate::strings::is_string(e, label))
        || !crate::java::assignability::reference(e, id, "Ljava/lang/Enum;")?
    {
        return Err(invalid("invalid Enum superclass or name"));
    }
    super::invoke_super(e, id, OBJECT, "()V", None)?;
    enum_fields(e, id, label, ordinal)?;
    e.java_instances
        .values
        .get_mut(&id)
        .unwrap()
        .constructed_owners
        .insert(ENUM.into());
    Ok(())
}

#[test]
fn enum_super_preserves_name_identity_and_signed_ordinal() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let owner = "java/io/File$PathStatus";
    let obj = instances::allocate(&mut e, owner, "Ljava/io/File$PathStatus;").unwrap();
    let name = e.new_string("TEST").unwrap();
    assert!(enum_super(&mut e, obj, name, -2).is_err());
    e.java_instances.values.get_mut(&obj).unwrap().construction =
        Construction::Running(e.current_tid);
    assert!(enum_super(&mut e, obj, obj, -2).is_err());
    enum_super(&mut e, obj, name, -2).unwrap();
    assert!(enum_super(&mut e, obj, 0, 0).is_err());
    let v = &e.java_instances.values[&obj];
    assert_eq!(v.construction, Construction::Running(e.current_tid));
    assert_eq!(
        v.fields[&(ENUM.into(), "name".into(), "Ljava/lang/String;".into())],
        Value::Reference(name)
    );
    assert_eq!(
        v.fields[&(ENUM.into(), "ordinal".into(), "I".into())],
        Value::Int(-2)
    );
    for name in [OBJECT, ENUM] {
        assert!(v.constructed_owners.contains(name));
    }
}
