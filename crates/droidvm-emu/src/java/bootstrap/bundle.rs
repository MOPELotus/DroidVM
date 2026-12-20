// Android 16 BaseBundle.java:95–166, Bundle.java:51–68,136–152,1524.
mod keys;
mod methods;
use super::{array_map, class_value::store, integer, parcelling};
use crate::java::{
    constructors::{
        assign,
        class_value::{construct, construct_on},
    },
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};
pub(in crate::java) use methods::{copy_bundle, definitions, get_int, invoke};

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
    construct_bundle(e, None)
}

pub(in crate::java) fn construct_bundle(
    e: &mut Engine,
    receiver: Option<u64>,
) -> Result<u64, Error> {
    construct_on(e, &[BASE, OWNER], receiver, |e, id, owner| {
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
        self.new_metadata_bundle(None)
    }
}

impl Engine {
    // Android 16 PackageInfoUtils.java:709–713 returns null for empty
    // provider metadata. A regular Bundle() always constructs an empty map.
    pub(in crate::java) fn new_metadata_bundle(
        &mut self,
        provider: Option<&droidvm_apk::ProviderEntry>,
    ) -> Result<u64, Error> {
        let Some(provider) = provider else {
            return create(self);
        };
        self.component_metadata(&provider.meta_data_order, &provider.meta_data)
    }

    pub(in crate::java) fn component_metadata(
        &mut self,
        order: &[String],
        entries_by_name: &std::collections::BTreeMap<String, droidvm_apk::ComponentValue>,
    ) -> Result<u64, Error> {
        use droidvm_apk::ComponentValue;
        let invalid = || Error::InvalidJavaObject("inconsistent component metadata order".into());
        if order.len() != entries_by_name.len() {
            return Err(invalid());
        }
        if entries_by_name.is_empty() {
            return Ok(0);
        }
        let mut seen = std::collections::BTreeSet::new();
        let mut entries = Vec::with_capacity(entries_by_name.len());
        let id = create(self)?;
        for name in order {
            if !seen.insert(name) {
                return Err(invalid());
            }
            let key = self.intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())?;
            let hash = crate::strings::hash_code(self, key)?;
            let value = match entries_by_name.get(name).ok_or_else(invalid)? {
                ComponentValue::Text(v) => self.new_string(v)?,
                ComponentValue::Boolean(v) => super::boolean::value_of(self, *v)?,
                ComponentValue::Integer(v) => integer::cache::value_of(self, *v)?,
                ComponentValue::Resource(v) => integer::cache::value_of(self, *v as i32)?,
                ComponentValue::FloatBits(_) => {
                    return Err(Error::JavaLinkingUnavailable(
                        "Float.valueOf for component metadata".into(),
                    ))
                }
            };
            entries.push((hash as i32, key, value));
        }
        array_map::string_entries(self, backing(self, id)?, entries)?;
        Ok(id)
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

#[cfg(test)]
mod metadata_tests;
