//! Android 16 LoadedApk.java:397–428. A single APK, without secondary ABI or splits.
use crate::java::{
    fields::{self, Operand},
    file, instances,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

mod context;
#[cfg(test)]
pub(in crate::java) use context_impl::context_fixture;
mod context_impl;
pub use context::ApplicationContextInputs;
mod loader;
mod paths;
mod providers;
mod resource_key;
mod static_resources;
const PKG: &str = "android/app/LoadedApk";
const INFO: &str = "android/content/pm/ApplicationInfo";
const APP: &str = "Landroid/content/pm/ApplicationInfo;";
const STRING: &str = "Ljava/lang/String;";
const ARRAY: &str = "[Ljava/lang/String;";
const FILE: &str = "Ljava/io/File;";

fn member(owner: &str, name: &str, ty: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: ty.into(),
    }
}

fn reference(e: &mut Engine, obj: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match fields::read_instance(e, PKG, &member(owner, name, ty), 2, obj)? {
        Operand::Reference(id) => Ok(id),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

fn timestamp(e: &mut Engine, info: u64) -> Result<i64, Error> {
    match fields::read_instance(e, PKG, &member(INFO, "createTimestamp", "J"), 1, info)? {
        Operand::Wide(t) => Ok(t as i64),
        _ => Err(Error::InvalidJavaField("createTimestamp".into())),
    }
}

fn file_or_null(e: &mut Engine, path: u64) -> Result<u64, Error> {
    if path == 0 {
        return Ok(0);
    }
    let id = instances::allocate(e, PKG, FILE)?;
    file::initialize(e, id, path)?;
    Ok(id)
}

impl Engine {
    /// Isolated `LoadedApk.java` lines 187–200 constructor for a single code package.
    /// The caller passes null for `ActivityThread`, `CompatibilityInfo` and the base
    /// loader, and false for `securityViolation` and `registerPackage`. This object
    /// is never attached to a process or inserted in the package cache.
    pub fn new_detached_code_package(&mut self, info: u64) -> Result<u64, Error> {
        self.code_package(info, 0)
    }

    pub(in crate::java) fn code_package(&mut self, info: u64, thread: u64) -> Result<u64, Error> {
        use crate::java::{
            bootstrap::{array_map, display_adjustments, new_default},
            constructors::{assign, class_value::construct},
            values::Value,
        };
        const DISPLAY: &str = "Landroid/view/DisplayAdjustments;";
        const MAP: &str = "Landroid/util/ArrayMap;";
        const OBJ: &str = "Ljava/lang/Object;";
        const FACTORY: &str = "Landroid/app/AppComponentFactory;";
        construct(self, &[PKG], |e, id, _| {
            let set = |vm: &mut Engine, name, ty, value| {
                assign(vm, id, PKG, name, ty, Value::Reference(value))
            };
            let display = new_default(e, PKG, DISPLAY)?;
            set(e, "mDisplayAdjustments", DISPLAY, display)?;
            for name in [
                "mReceivers",
                "mUnregisteredReceivers",
                "mServices",
                "mUnboundServices",
            ] {
                let map = array_map::create(e, 0)?;
                set(e, name, MAP, map)?;
            }
            let lock = new_default(e, PKG, OBJ)?;
            set(e, "mLock", OBJ, lock)?;
            set(e, "mActivityThread", "Landroid/app/ActivityThread;", thread)?;
            if !e.set_primary_package_info(id, info)? {
                return Err(Error::InvalidJavaObject(
                    "stale initial package info".into(),
                ));
            }
            let name = reference(
                e,
                info,
                "android/content/pm/PackageItemInfo",
                "packageName",
                STRING,
            )?;
            set(e, "mPackageName", STRING, name)?;
            set(e, "mBaseClassLoader", "Ljava/lang/ClassLoader;", 0)?;
            for (name, value) in [
                ("mSecurityViolation", false),
                ("mIncludeCode", true),
                ("mRegisterPackage", false),
            ] {
                assign(e, id, PKG, name, "Z", Value::Boolean(value))?;
            }
            display_adjustments::reset_compatibility(e, display)?;
            // A null base loader selects DEFAULT before loader creation,
            // even when the APK declares an AppComponentFactory (lines 273–282).
            let factory = fields::read(e, PKG, &member(super::FACTORY, "DEFAULT", FACTORY), 2)?;
            let Operand::Reference(factory) = factory else {
                return Err(Error::InvalidJavaField("DEFAULT".into()));
            };
            if factory == 0 {
                return Err(Error::InvalidJavaObject(
                    "missing default component factory".into(),
                ));
            }
            set(e, "mAppComponentFactory", FACTORY, factory)
        })
    }

    /// Apply the single-APK part of `LoadedApk.setApplicationInfo` to an existing
    /// receiver. Returns false on stale input. Does not construct or publish
    /// the package, refresh resources or update the loader.
    pub fn set_primary_package_info(&mut self, package: u64, info: u64) -> Result<bool, Error> {
        let old = reference(self, package, PKG, "mApplicationInfo", APP)?;
        if old != 0 && timestamp(self, old)? > timestamp(self, info)? {
            return Ok(false);
        }
        let uid = self
            .application_uid
            .ok_or_else(|| Error::DeviceProfile("missing process UID".into()))?;
        let Operand::Word(app_uid) =
            fields::read_instance(self, PKG, &member(INFO, "uid", "I"), 0, info)?
        else {
            return Err(Error::InvalidJavaField("uid".into()));
        };
        if reference(self, info, INFO, "secondaryCpuAbi", STRING)? != 0 {
            return Err(Error::DeviceProfile("secondary ABI unsupported".into()));
        }
        let splits = [
            ("splitNames", "mSplitNames"),
            ("splitSourceDirs", "mSplitAppDirs"),
            ("splitPublicSourceDirs", "mSplitResDirs"),
            ("splitClassLoaderNames", "mSplitClassLoaderNames"),
        ];
        for (src, _) in splits {
            if reference(self, info, INFO, src, ARRAY)? != 0 {
                return Err(Error::DeviceProfile("split packages unsupported".into()));
            }
        }
        let write = |e: &mut Engine, name: &str, ty: &str, id| {
            fields::write_instance(
                e,
                PKG,
                "setApplicationInfo",
                &member(PKG, name, ty),
                2,
                package,
                Operand::Reference(id),
            )
        };
        write(self, "mApplicationInfo", APP, info)?;
        let res = if uid == app_uid {
            "sourceDir"
        } else {
            "publicSourceDir"
        };
        for (src, dst, ty) in [
            ("sourceDir", "mAppDir", STRING),
            (res, "mResDir", STRING),
            ("resourceDirs", "mLegacyOverlayDirs", ARRAY),
            ("overlayPaths", "mOverlayPaths", ARRAY),
            ("dataDir", "mDataDir", STRING),
            ("nativeLibraryDir", "mLibDir", STRING),
        ] {
            let value = reference(self, info, INFO, src, ty)?;
            write(self, dst, ty, value)?;
        }
        for (src, dst) in [
            ("dataDir", "mDataDirFile"),
            ("deviceProtectedDataDir", "mDeviceProtectedDataDirFile"),
            (
                "credentialProtectedDataDir",
                "mCredentialProtectedDataDirFile",
            ),
        ] {
            let path = reference(self, info, INFO, src, STRING)?;
            let file = file_or_null(self, path)?;
            write(self, dst, FILE, file)?;
        }
        for (_, dst) in splits {
            write(self, dst, ARRAY, 0)?;
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap, constructors, instances::Construction, values::Value};

    pub(super) fn fixture() -> (Engine, u64, u64) {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        e.configure_debug_store_enabled(false).unwrap();
        e.configure_application_uid(10_000).unwrap();
        e.configure_java_properties(crate::java_properties::fixture_plan(&[]))
            .unwrap();
        e.configure_display_properties(Some(420), None).unwrap();
        let info = bootstrap::new_default(&mut e, INFO, APP).unwrap();
        let pkg = e.new_detached_code_package(info).unwrap();
        (e, pkg, info)
    }

    #[test]
    fn detached_code_package_has_private_maps_and_the_default_factory() {
        let (mut e, pkg, info) = fixture();
        let second = e.new_detached_code_package(info).unwrap();
        let mut objects = std::collections::HashSet::new();
        for id in [pkg, second] {
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.construction, Construction::Complete);
            let field =
                |name: &str, ty: &str| obj.fields[&(PKG.into(), name.into(), ty.into())].clone();
            assert_eq!(field("mApplicationInfo", APP), Value::Reference(info));
            assert_eq!(field("mIncludeCode", "Z"), Value::Boolean(true));
            for name in [
                "mReceivers",
                "mUnregisteredReceivers",
                "mServices",
                "mUnboundServices",
            ] {
                let Value::Reference(map) = field(name, "Landroid/util/ArrayMap;") else {
                    panic!()
                };
                assert!(objects.insert(map));
                assert_eq!(
                    e.java_instances.values[&map].fields
                        [&("android/util/ArrayMap".into(), "mSize".into(), "I".into())],
                    Value::Int(0)
                );
            }
            for (name, ty) in [
                ("mLock", "Ljava/lang/Object;"),
                ("mDisplayAdjustments", "Landroid/view/DisplayAdjustments;"),
            ] {
                let Value::Reference(value) = field(name, ty) else {
                    panic!()
                };
                assert_ne!(value, 0);
                assert!(objects.insert(value));
            }
            assert_eq!(
                field("mAppComponentFactory", "Landroid/app/AppComponentFactory;"),
                e.java_methods.classes["android/app/AppComponentFactory"].fields
                    [&("DEFAULT".into(), "Landroid/app/AppComponentFactory;".into())]
            );
        }
    }

    #[test]
    fn selects_resources_by_uid_and_rebuilds_independent_files() {
        let (mut e, pkg, info) = fixture();
        let source = e.new_string("/guest/base.apk").unwrap();
        let public = e.new_string("/guest/public.apk").unwrap();
        let data = e.new_string("/data/user/0/test").unwrap();
        for (name, value) in [
            ("sourceDir", source),
            ("publicSourceDir", public),
            ("dataDir", data),
            ("credentialProtectedDataDir", data),
        ] {
            constructors::assign(&mut e, info, INFO, name, STRING, Value::Reference(value))
                .unwrap();
        }
        for (uid, expected) in [(10000, source), (10001, public)] {
            constructors::assign(&mut e, info, INFO, "uid", "I", Value::Int(uid)).unwrap();
            assert!(e.set_primary_package_info(pkg, info).unwrap());
            let mut get = |name, ty| reference(&mut e, pkg, PKG, name, ty).unwrap();
            assert_eq!(get("mAppDir", STRING), source);
            assert_eq!(get("mResDir", STRING), expected);
            assert_eq!(get("mDeviceProtectedDataDirFile", FILE), 0);
            let default = get("mDataDirFile", FILE);
            let ce = get("mCredentialProtectedDataDirFile", FILE);
            assert_ne!(default, ce);
            for id in [default, ce] {
                let path = file::path(&e, id).unwrap();
                assert_eq!(
                    crate::strings::contents(&e, path).unwrap(),
                    crate::strings::contents(&e, data).unwrap()
                );
            }
        }
    }

    #[test]
    fn stale_or_unsupported_input_leaves_existing_package_unchanged() {
        let (mut e, pkg, info) = fixture();
        let data = e.new_string("/data/app").unwrap();
        constructors::assign(
            &mut e,
            info,
            INFO,
            "dataDir",
            STRING,
            Value::Reference(data),
        )
        .unwrap();
        assert!(e.set_primary_package_info(pkg, info).unwrap());
        let previous = e.java_instances.values[&pkg].fields.clone();
        let other = bootstrap::new_default(&mut e, INFO, APP).unwrap();
        constructors::assign(&mut e, other, INFO, "createTimestamp", "J", Value::Long(-1)).unwrap();
        assert!(!e.set_primary_package_info(pkg, other).unwrap());
        assert_eq!(previous, e.java_instances.values[&pkg].fields);
        constructors::assign(
            &mut e,
            other,
            INFO,
            "createTimestamp",
            "J",
            Value::Long(i64::MAX),
        )
        .unwrap();
        let abi = e.new_string("other").unwrap();
        constructors::assign(
            &mut e,
            other,
            INFO,
            "secondaryCpuAbi",
            STRING,
            Value::Reference(abi),
        )
        .unwrap();
        assert!(e.set_primary_package_info(pkg, other).is_err());
        assert_eq!(previous, e.java_instances.values[&pkg].fields);
    }
}
