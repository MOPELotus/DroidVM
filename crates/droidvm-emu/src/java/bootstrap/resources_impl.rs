//! ResourcesImpl.java:105–118,169–173. This profile uses the Android 16
//! small-object TLAB allocator model. No preloaded contents are assumed.
mod instance;
use super::{class_value::store, new_default};
use crate::java::{arrays, fields::Operand};
use crate::{Engine, Error};
const OWNER: &str = "android/content/res/ResourcesImpl";
const OBJ: &str = "Ljava/lang/Object;";
const LONG_MAP: &str = "Landroid/util/LongSparseArray;";
const MAPS: &str = "[Landroid/util/LongSparseArray;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let lock = new_default(e, OWNER, OBJ)?;
    store(e, OWNER, "sSync", OBJ, Operand::Reference(lock))?;
    for name in ["sPreloadedColorDrawables", "sPreloadedComplexColors"] {
        let map = e.new_tlab_long_sparse_array()?;
        store(e, OWNER, name, LONG_MAP, Operand::Reference(map))?;
    }
    let array = arrays::allocate(e, OWNER, MAPS, 2)?;
    store(
        e,
        OWNER,
        "sPreloadedDrawables",
        MAPS,
        Operand::Reference(array),
    )?;
    for i in 0..2 {
        let map = e.new_tlab_long_sparse_array()?;
        arrays::put_reference(e, array, i, map)?;
    }
    Ok(())
}

#[test]
fn color_and_layout_direction_caches_have_distinct_long_maps() {
    use crate::java::{classes::initialize_engine, values::Value};
    let mut e = Engine::new().unwrap();
    let tid = e.current_tid;
    initialize_engine(&mut e, OWNER, tid).unwrap();
    let fields = &e.java_methods.classes[OWNER].fields;
    let get = |name: &str, ty: &str| {
        let Value::Reference(id) = fields[&(name.into(), ty.into())] else {
            panic!()
        };
        id
    };
    assert_eq!(
        fields[&("sPreloaded".into(), "Z".into())],
        Value::Boolean(false)
    );
    let array = get("sPreloadedDrawables", MAPS);
    assert_eq!(arrays::length(&e, array).unwrap(), 2);
    let mut ids = std::collections::HashSet::new();
    for id in [
        get("sPreloadedColorDrawables", LONG_MAP),
        get("sPreloadedComplexColors", LONG_MAP),
        arrays::get_reference(&e, array, 0).unwrap(),
        arrays::get_reference(&e, array, 1).unwrap(),
    ] {
        assert!(ids.insert(id));
        let obj = &e.java_instances.values[&id];
        assert_eq!(obj.class, "android/util/LongSparseArray");
        assert_eq!(
            obj.fields[&(obj.class.clone(), "mSize".into(), "I".into())],
            Value::Int(0)
        );
    }
    initialize_engine(&mut e, OWNER, tid).unwrap();
    assert_eq!(
        e.java_methods.classes[OWNER].fields[&("sPreloadedDrawables".into(), MAPS.into())],
        Value::Reference(array)
    );
}
