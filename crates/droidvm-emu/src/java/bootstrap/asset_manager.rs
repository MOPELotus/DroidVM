//! AssetManager.java:82–95,150–171,221–223. Device runtime branch.
use super::{class_value::store, new_default};
use crate::java::{
    array_list, arrays,
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};
const OWNER: &str = "android/content/res/AssetManager";
const BUILDER: &str = "android/content/res/AssetManager$Builder";
const OBJ: &str = "Ljava/lang/Object;";
const STR: &str = "Ljava/lang/String;";
const ARRAY: &str = "[Landroid/content/res/ApkAssets;";
const LIST: &str = "Ljava/util/ArrayList;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let Value::Reference(path) =
        e.java_methods.classes[OWNER].fields[&("FRAMEWORK_APK_PATH_DEVICE".into(), STR.into())]
    else {
        return Err(Error::InvalidJavaField("FRAMEWORK_APK_PATH_DEVICE".into()));
    };
    store(
        e,
        OWNER,
        "FRAMEWORK_APK_PATH",
        STR,
        Operand::Reference(path),
    )?;
    let lock = new_default(e, OWNER, OBJ)?;
    store(e, OWNER, "sSync", OBJ, Operand::Reference(lock))?;
    for field in ["sEmptyApkAssets", "sSystemApkAssets"] {
        let array = arrays::allocate(e, OWNER, ARRAY, 0)?;
        store(e, OWNER, field, ARRAY, Operand::Reference(array))?;
    }
    Ok(())
}

impl Engine {
    /// Create the Android asset builder, optionally applying `setNoInit`.
    pub fn new_asset_builder(&mut self, no_init: bool) -> Result<u64, Error> {
        construct(self, &[BUILDER], |e, id, c| {
            for field in ["mUserApkAssets", "mLoaders"] {
                let list = array_list::new(e)?;
                assign(e, id, c, field, LIST, Value::Reference(list))?;
            }
            assign(e, id, c, "mNoInit", "Z", Value::Boolean(no_init))
        })
    }
}

#[test]
fn device_path_and_empty_arrays_precede_system_publication() {
    let mut e = Engine::new().unwrap();
    let tid = e.current_tid;
    crate::java::classes::initialize_engine(&mut e, OWNER, tid).unwrap();
    let fields = &e.java_methods.classes[OWNER].fields;
    let reference = |name: &str, ty: &str| {
        let Value::Reference(id) = fields[&(name.into(), ty.into())] else {
            panic!()
        };
        id
    };
    let path = reference("FRAMEWORK_APK_PATH", STR);
    assert_eq!(path, reference("FRAMEWORK_APK_PATH_DEVICE", STR));
    assert!(crate::strings::contents(&e, path)
        .unwrap()
        .iter()
        .copied()
        .eq("/system/framework/framework-res.apk".encode_utf16()));
    let a = reference("sEmptyApkAssets", ARRAY);
    let b = reference("sSystemApkAssets", ARRAY);
    assert_ne!(a, b);
    for id in [a, b] {
        assert_eq!(arrays::length(&e, id).unwrap(), 0);
    }
    assert_eq!(
        reference("sSystem", "Landroid/content/res/AssetManager;"),
        0
    );
    assert_eq!(
        reference("sSystemApkAssetsSet", "Landroid/util/ArraySet;"),
        0
    );
    for no_init in [false, true] {
        let builder = e.new_asset_builder(no_init).unwrap();
        let fields = &e.java_instances.values[&builder].fields;
        assert_eq!(
            fields[&(BUILDER.into(), "mNoInit".into(), "Z".into())],
            Value::Boolean(no_init)
        );
        let lists = ["mUserApkAssets", "mLoaders"].map(|key| {
            let Value::Reference(list) = fields[&(BUILDER.into(), key.into(), LIST.into())] else {
                panic!()
            };
            assert_eq!(array_list::contents(&e, list).unwrap(), Vec::<u64>::new());
            list
        });
        assert_ne!(lists[0], lists[1]);
    }
}
