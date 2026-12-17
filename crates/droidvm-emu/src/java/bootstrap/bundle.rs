// Android 16 BaseBundle.java:95–166, Bundle.java:51–68,136–152,1524.
use super::{array_map, class_value::store, integer, parcelling};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};

const BASE: &str = "android/os/BaseBundle";
const OWNER: &str = "android/os/Bundle";
const TY: &str = "Landroid/os/Bundle;";
const MAP: &str = "Landroid/util/ArrayMap;";

fn backing(e: &Engine, id: u64) -> Result<u64, Error> {
    match e.java_instances.values[&id].fields[&(BASE.into(), "mMap".into(), MAP.into())] {
        Value::Reference(map) if map != 0 => Ok(map),
        _ => Err(Error::InvalidJavaField("Bundle.mMap".into())),
    }
}

fn create(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[BASE, OWNER], |e, id, owner| {
        if owner == BASE {
            assign(e, id, BASE, "mOwnsLazyValues", "Z", Value::Boolean(true))?;
            let map = array_map::create(e, 0)?;
            assign(e, id, BASE, "mMap", MAP, Value::Reference(map))?;
            let loader = e.boot_class_loader()?;
            assign(
                e,
                id,
                BASE,
                "mClassLoader",
                "Ljava/lang/ClassLoader;",
                Value::Reference(loader),
            )
        } else {
            assign(
                e,
                id,
                BASE,
                "mFlags",
                "I",
                Value::Int((1 << 9) | (1 << 10) | (1 << 11)),
            )
        }
    })
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let empty = create(e)?;
    store(e, OWNER, "EMPTY", TY, Operand::Reference(empty))?;
    let immutable = e.java_methods.classes["android/util/ArrayMap"].fields
        [&("EMPTY".into(), MAP.into())]
        .clone();
    assign(e, empty, BASE, "mMap", MAP, immutable)?;
    let stripped = create(e)?;
    store(e, OWNER, "STRIPPED", TY, Operand::Reference(stripped))?;
    let key = e.intern_utf16_string(&"STRIPPED".encode_utf16().collect::<Vec<_>>())?;
    let value = integer::cache::value_of(e, 1)?;
    array_map::first_string_entry(e, backing(e, stripped)?, key, value)?;
    parcelling::creator(e, OWNER)
}

impl Engine {
    /// A fresh in-memory Android Bundle with a mutable map and boot loader.
    pub fn new_empty_bundle(&mut self) -> Result<u64, Error> {
        create(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::arrays;
    #[test]
    fn fresh_and_shared_bundle_maps_keep_distinct_mutability_and_contents() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let fresh = e.new_empty_bundle().unwrap();
        let shared = |name: &str| {
            let Value::Reference(id) =
                e.java_methods.classes[OWNER].fields[&(name.into(), TY.into())]
            else {
                panic!()
            };
            id
        };
        let empty = shared("EMPTY");
        let stripped = shared("STRIPPED");
        let immutable = backing(&e, empty).unwrap();
        assert_eq!(
            e.java_methods.classes["android/util/ArrayMap"].fields[&("EMPTY".into(), MAP.into())],
            Value::Reference(immutable)
        );
        assert_ne!(backing(&e, fresh).unwrap(), immutable);
        let map = backing(&e, stripped).unwrap();
        let fields = &e.java_instances.values[&map].fields;
        assert_eq!(
            fields[&("android/util/ArrayMap".into(), "mSize".into(), "I".into())],
            Value::Int(1)
        );
        let Value::Reference(data) = fields[&(
            "android/util/ArrayMap".into(),
            "mArray".into(),
            "[Ljava/lang/Object;".into(),
        )] else {
            panic!()
        };
        let key = arrays::get_reference(&e, data, 0).unwrap();
        assert_eq!(
            key,
            e.intern_utf16_string(&"STRIPPED".encode_utf16().collect::<Vec<_>>())
                .unwrap()
        );
        assert_eq!(
            arrays::get_reference(&e, data, 1).unwrap(),
            integer::cache::value_of(&mut e, 1).unwrap()
        );
        assert!(array_map::first_string_entry(&mut e, immutable, key, 0).is_err());
        for id in [fresh, empty, stripped] {
            assert_eq!(
                e.java_instances.values[&id].fields[&(BASE.into(), "mFlags".into(), "I".into())],
                Value::Int(0xe00)
            );
        }
    }
}
