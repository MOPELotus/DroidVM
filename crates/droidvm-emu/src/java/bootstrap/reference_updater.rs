//! Android 16 BufferedInputStream.java:54–72 and AtomicReferenceFieldUpdater.java:341–385.
//! Only the same-class call from `BufferedInputStream.<clinit>` is modeled.
use super::{art_offsets, class_value::store, unsafe_singleton};
use crate::java::{classes, constructors, fields::Operand, instances, types, values::Value};
use crate::{Engine, Error};
const STREAM: &str = "java/io/BufferedInputStream";
const BASE: &str = "java/util/concurrent/atomic/AtomicReferenceFieldUpdater";
pub(in crate::java) const IMPL: &str =
    "java/util/concurrent/atomic/AtomicReferenceFieldUpdater$AtomicReferenceFieldUpdaterImpl";
const TYPE: &str = "Ljava/util/concurrent/atomic/AtomicReferenceFieldUpdater;";
const MIRROR: &str = "Ljava/lang/Class;";

pub(in crate::java) fn valid_binding(e: &Engine, fields: &[(&str, &str, Value)]) -> bool {
    let [("cclass", MIRROR, Value::Reference(caller)), ("tclass", MIRROR, Value::Reference(target)), ("vclass", MIRROR, Value::Reference(value)), ("offset", "J", Value::Long(offset))] =
        fields
    else {
        return false;
    };
    caller == target
        && e.classes.get(STREAM) == Some(target)
        && e.classes.get("[B") == Some(value)
        && art_offsets::offset(e, STREAM, "buf", "[B")
            .is_ok_and(|actual| u64::try_from(*offset) == Ok(actual))
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let singleton = unsafe_singleton::get(e, IMPL)?;
    store(
        e,
        IMPL,
        "U",
        "Ljdk/internal/misc/Unsafe;",
        Operand::Reference(singleton),
    )
}

pub(super) fn buffered(e: &mut Engine) -> Result<(), Error> {
    let target = types::resolve(e, STREAM, "Ljava/io/BufferedInputStream;")?;
    let value = types::resolve(e, STREAM, "[B")?;
    classes::initialize_engine(e, BASE, e.current_tid)?;
    let object = instances::allocate(e, BASE, &format!("L{IMPL};"))?;
    // The caller is the field's declaring class. No cross-package
    // protected access narrowing is needed. Require the pinned volatile byte array.
    if !e.java_methods.classes[STREAM]
        .definition
        .fields
        .iter()
        .any(|f| f.name == "buf" && f.descriptor == "[B" && !f.is_static && f.access_flags == 0x44)
    {
        return Err(Error::InvalidJavaField(
            "expected protected volatile BufferedInputStream.buf".into(),
        ));
    }
    let singleton = unsafe_singleton::get(e, IMPL)?;
    if e.java_methods.classes[IMPL]
        .fields
        .get(&("U".into(), "Ljdk/internal/misc/Unsafe;".into()))
        != Some(&Value::Reference(singleton))
    {
        return Err(Error::InvalidJavaField(
            "updater Unsafe binding mismatch".into(),
        ));
    }
    let offset = art_offsets::offset(e, STREAM, "buf", "[B")?;
    constructors::bootstrap(
        e,
        object,
        IMPL,
        &[
            ("cclass", MIRROR, Value::Reference(target)),
            ("tclass", MIRROR, Value::Reference(target)),
            ("vclass", MIRROR, Value::Reference(value)),
            ("offset", "J", Value::Long(offset as i64)),
        ],
    )?;
    store(e, STREAM, "bufUpdater", TYPE, Operand::Reference(object))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    #[test]
    fn stream_updater_binds_byte_array_and_inherited_layout() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, STREAM, 1).unwrap();
        let Value::Reference(id) =
            e.java_methods.classes[STREAM].fields[&("bufUpdater".into(), TYPE.into())]
        else {
            panic!()
        };
        let updater = &e.java_instances.values[&id];
        assert_eq!(updater.class, IMPL);
        assert_eq!(updater.construction, instances::Construction::Complete);
        for (field, class) in [("cclass", STREAM), ("tclass", STREAM), ("vclass", "[B")] {
            assert_eq!(
                updater.fields[&(IMPL.into(), field.into(), MIRROR.into())],
                Value::Reference(e.classes[class])
            );
        }
        assert_eq!(
            updater.fields[&(IMPL.into(), "offset".into(), "J".into())],
            Value::Long(12)
        );
        assert_eq!(
            e.java_methods.classes["java/io/FileInputStream"].state,
            classes::State::Uninitialized
        );
    }
    #[test]
    fn wrong_offset_cannot_construct_an_updater() {
        let mut e = Engine::new().unwrap();
        let stream = e.intern_class(STREAM).unwrap();
        let bytes = e.intern_class("[B").unwrap();
        let id = instances::allocate(&mut e, BASE, &format!("L{IMPL};")).unwrap();
        let fields = [
            ("cclass", MIRROR, Value::Reference(stream)),
            ("tclass", MIRROR, Value::Reference(stream)),
            ("vclass", MIRROR, Value::Reference(bytes)),
            ("offset", "J", Value::Long(8)),
        ];
        assert!(constructors::bootstrap(&mut e, id, IMPL, &fields).is_err());
        assert_eq!(
            e.java_instances.values[&id].construction,
            instances::Construction::Allocated
        );
    }
    #[test]
    fn nonvolatile_buffer_rejected_before_updater_publication() {
        let mut e = Engine::new().unwrap();
        let class = e.java_methods.classes.get_mut(STREAM).unwrap();
        let fields = &mut Arc::get_mut(&mut class.definition).unwrap().fields;
        fields
            .iter_mut()
            .find(|f| f.name == "buf")
            .unwrap()
            .access_flags = 4;
        assert!(classes::initialize_engine(&mut e, STREAM, 1).is_err());
        assert_eq!(
            e.java_methods.classes[STREAM].fields[&("bufUpdater".into(), TYPE.into())],
            Value::Reference(0)
        );
    }
}
