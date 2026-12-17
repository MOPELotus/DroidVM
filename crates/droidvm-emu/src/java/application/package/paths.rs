//! Android 16 LoadedApk.java:1373–1388 and ResourcesManager.java:563–583.
//! Only the first registration of a single APK. No asset opening here.
use super::{member, reference, APP, ARRAY, INFO, PKG, STRING};
use crate::java::{
    bootstrap::resource_collections::array_set::Storage,
    fields::{self, Operand},
    monitor,
    values::Value,
};
use crate::{strings, Engine, Error};

#[cfg(test)]
use crate::java::{arrays, constructors::assign};
#[cfg(test)]
const OBJECTS: &str = "[Ljava/lang/Object;";
const OBJ: &str = "Ljava/lang/Object;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid application resource path set".into())
}

fn get(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    let v = e.java_instances.values.get(&id).ok_or_else(invalid)?;
    match v.fields.get(&(v.class.clone(), name.into(), ty.into())) {
        Some(Value::Reference(value)) if *value != 0 => Ok(*value),
        _ => Err(invalid()),
    }
}
fn register(e: &mut Engine, set: u64, path: u64) -> Result<bool, Error> {
    let (storage, size) = Storage::read(e, set)?;
    if size > 0 {
        return Ok(false);
    }
    let hash = strings::hash_code(e, path)? as i32;
    storage.insert(e, set, size, 0, hash, path)?;
    Ok(true)
}

impl Engine {
    /// Register a same-UID package's primary resource path under the manager lock.
    /// Returns true only when the process ownership set was initialized here.
    pub fn initialize_application_paths(&mut self, package: u64) -> Result<bool, Error> {
        if reference(
            self,
            package,
            PKG,
            "mResources",
            "Landroid/content/res/Resources;",
        )? != 0
        {
            return Ok(false);
        }
        if reference(
            self,
            package,
            PKG,
            "mSplitLoader",
            "Landroid/app/LoadedApk$SplitDependencyLoaderImpl;",
        )? != 0
            || reference(self, package, PKG, "mSplitResDirs", ARRAY)? != 0
        {
            return Err(Error::JavaLinkingUnavailable("split resource paths".into()));
        }
        let info = reference(self, package, PKG, "mApplicationInfo", APP)?;
        let Operand::Word(uid) =
            fields::read_instance(self, PKG, &member(INFO, "uid", "I"), 0, info)?
        else {
            return Err(invalid());
        };
        if uid
            != self
                .application_uid
                .ok_or_else(|| Error::DeviceProfile("missing process UID".into()))?
        {
            return Ok(false);
        }
        let path = reference(self, package, PKG, "mResDir", STRING)?;
        let manager = self.resources_manager()?;
        let lock = get(self, manager, "mLock", OBJ)?;
        monitor::synchronized(self, lock, |e| {
            let set = get(
                e,
                manager,
                "mApplicationOwnedApks",
                "Landroid/util/ArraySet;",
            )?;
            register(e, set, path)
        })
    }
}

#[test]
fn only_the_first_owned_path_is_recorded_with_its_java_hash() {
    let (mut e, other, info) = super::tests::fixture();
    assert!(!e.initialize_application_paths(other).unwrap());
    assign(&mut e, info, INFO, "uid", "I", Value::Int(10000)).unwrap();
    let first = e.new_string("Aa").unwrap();
    let second = e.new_string("other").unwrap();
    for (path, added) in [(first, true), (first, false), (second, false)] {
        assign(
            &mut e,
            info,
            INFO,
            "sourceDir",
            STRING,
            Value::Reference(path),
        )
        .unwrap();
        let package = e.new_detached_code_package(info).unwrap();
        assert_eq!(e.initialize_application_paths(package).unwrap(), added);
    }
    let manager = e.resources_manager().unwrap();
    let set = get(
        &e,
        manager,
        "mApplicationOwnedApks",
        "Landroid/util/ArraySet;",
    )
    .unwrap();
    let hashes = get(&e, set, "mHashes", "[I").unwrap();
    let values = get(&e, set, "mArray", OBJECTS).unwrap();
    assert_eq!(arrays::length(&e, values).unwrap(), 4);
    assert_eq!(arrays::get_reference(&e, values, 0).unwrap(), first);
    assert_eq!(arrays::get_reference(&e, values, 1).unwrap(), 0);
    assert_eq!(
        &arrays::primitive_bytes(&e, hashes).unwrap()[..4],
        &2112_i32.to_le_bytes()
    );
    assert!(monitor::unlocked(&e, get(&e, manager, "mLock", OBJ).unwrap()).unwrap());
}

#[test]
fn resource_paths_consume_a_cached_array_from_another_set() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let fresh = |e: &mut Engine| {
        crate::java::bootstrap::new_default(e, "android/util/ArraySet", "Landroid/util/ArraySet;")
            .unwrap()
    };
    let first = fresh(&mut e);
    let mut cached = 0;
    for i in 0..5 {
        let text = e.new_string(&i.to_string()).unwrap();
        let (storage, size) = Storage::read(&e, first).unwrap();
        storage
            .insert(&mut e, first, size, size, 48 + i, text)
            .unwrap();
        if i == 0 {
            cached = get(&e, first, "mArray", OBJECTS).unwrap();
        }
    }
    let paths = fresh(&mut e);
    let apk = e.new_string("base.apk").unwrap();
    assert!(register(&mut e, paths, apk).unwrap());
    assert_eq!(get(&e, paths, "mArray", OBJECTS).unwrap(), cached);
    assert_eq!(arrays::get_reference(&e, cached, 0).unwrap(), apk);
    for i in 1..4 {
        assert_eq!(arrays::get_reference(&e, cached, i).unwrap(), 0);
    }
}
