//! ResourcesKey.java:70–97, ResourcesManager.java:1261–1289,1810–1828.
//! Primary APK, no explicit display override, splits, or resource loaders.
mod apk_keys;
use super::{reference, APP, ARRAY, INFO, PKG, STRING};
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct},
    values::Value,
};
use crate::{strings, Engine, Error};

const KEY: &str = "android/content/res/ResourcesKey";
const COMPAT: &str = "android/content/res/CompatibilityInfo";
const COMPAT_T: &str = "Landroid/content/res/CompatibilityInfo;";

fn combine(acc: u32, word: u32) -> u32 {
    acc.wrapping_mul(31).wrapping_add(word)
}
fn path_hash(e: &mut Engine, id: u64) -> Result<u32, Error> {
    if id == 0 {
        Ok(0)
    } else {
        strings::hash_code(e, id)
    }
}
fn array_hash(e: &mut Engine, id: u64) -> Result<u32, Error> {
    if id == 0 {
        return Ok(0);
    }
    let mut hash = 1;
    for i in 0..arrays::length(e, id)? {
        let v = arrays::get_reference(e, id, i as i32)?;
        hash = combine(hash, path_hash(e, v)?);
    }
    Ok(hash)
}
// The current overlay sequence is preserved, including duplicates. Only
// appends from the legacy list are de-duplicated, by Java string contents.
fn overlays(e: &mut Engine, legacy: u64, current: u64) -> Result<u64, Error> {
    if legacy == 0 && current == 0 {
        return Ok(0);
    }
    let mut paths = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for (array, dedup) in [(current, false), (legacy, current != 0)] {
        if array == 0 {
            continue;
        }
        for i in 0..arrays::length(e, array)? {
            let id = arrays::get_reference(e, array, i as i32)?;
            if legacy != 0 && current != 0 {
                let text = if id == 0 {
                    None
                } else {
                    Some(strings::contents(e, id)?.to_vec())
                };
                if !seen.insert(text) && dedup {
                    continue;
                }
            }
            paths.push(id);
        }
    }
    let result = arrays::allocate(e, PKG, ARRAY, paths.len() as i32)?;
    for (i, path) in paths.into_iter().enumerate() {
        arrays::put_reference(e, result, i as i32, path)?;
    }
    Ok(result)
}

// CompatibilityInfo.java:903–913. Float.floatToIntBits canonicalizes NaN.
fn compatibility_hash(e: &Engine, id: u64) -> Result<u32, Error> {
    let obj = e
        .java_instances
        .values
        .get(&id)
        .ok_or_else(|| Error::InvalidJavaObject(COMPAT.into()))?;
    let mut hash = 17;
    for (key, ty) in [
        ("mCompatibilityFlags", "I"),
        ("applicationDensity", "I"),
        ("applicationScale", "F"),
        ("applicationInvertedScale", "F"),
        ("applicationDensityScale", "F"),
        ("applicationDensityInvertedScale", "F"),
        ("applicationDisplayRotation", "I"),
    ] {
        let word = match obj.fields.get(&(COMPAT.into(), key.into(), ty.into())) {
            Some(Value::Int(v)) => *v as u32,
            Some(Value::FloatBits(bits)) if f32::from_bits(*bits).is_nan() => 0x7fc0_0000,
            Some(Value::FloatBits(bits)) => *bits,
            _ => return Err(Error::InvalidJavaField(key.into())),
        };
        hash = combine(hash, word);
    }
    Ok(hash)
}

impl Engine {
    /// Build the lookup key for this single package without opening assets.
    pub fn primary_resources_key(&mut self, package: u64) -> Result<u64, Error> {
        self.initialize_application_paths(package)?;
        let info = reference(self, package, PKG, "mApplicationInfo", APP)?;
        let path = reference(self, package, PKG, "mResDir", STRING)?;
        let old = reference(self, package, PKG, "mLegacyOverlayDirs", ARRAY)?;
        let current = reference(self, package, PKG, "mOverlayPaths", ARRAY)?;
        let libs = reference(self, info, INFO, "sharedLibraryFiles", ARRAY)?;
        let display = reference(
            self,
            package,
            PKG,
            "mDisplayAdjustments",
            "Landroid/view/DisplayAdjustments;",
        )?;
        let Some(Value::Reference(compat)) =
            self.java_instances.values.get(&display).and_then(|obj| {
                obj.fields.get(&(
                    "android/view/DisplayAdjustments".into(),
                    "mCompatInfo".into(),
                    COMPAT_T.into(),
                ))
            })
        else {
            return Err(Error::InvalidJavaField("mCompatInfo".into()));
        };
        let compat = *compat;
        let merged = overlays(self, old, current)?;
        construct(self, &[KEY], |e, id, owner| {
            let (config, config_hash) = e.new_empty_resource_configuration()?;
            for (name, ty, value) in [
                ("mResDir", STRING, path),
                ("mOverlayPaths", ARRAY, merged),
                ("mLibDirs", ARRAY, libs),
                (
                    "mOverrideConfiguration",
                    "Landroid/content/res/Configuration;",
                    config,
                ),
                ("mCompatInfo", COMPAT_T, compat),
            ] {
                assign(e, id, owner, name, ty, Value::Reference(value))?;
            }
            assign(e, id, owner, "mDisplayId", "I", Value::Int(-1))?;
            let hash = [
                path_hash(e, path)?,
                0,
                array_hash(e, merged)?,
                array_hash(e, libs)?,
                u32::MAX,
                config_hash as u32,
                compatibility_hash(e, compat)?,
                0,
            ]
            .into_iter()
            .fold(17, combine);
            assign(e, id, owner, "mHash", "I", Value::Int(hash as i32))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn package_keys_hash_the_default_display_and_copy_configuration() {
        let (mut e, _, info) = super::super::tests::fixture();
        let path = e.new_string("/data/app/pkg/base.apk").unwrap();
        assign(
            &mut e,
            info,
            INFO,
            "sourceDir",
            STRING,
            Value::Reference(path),
        )
        .unwrap();
        assign(&mut e, info, INFO, "uid", "I", Value::Int(10000)).unwrap();
        let package = e.new_detached_code_package(info).unwrap();
        let first = e.primary_resources_key(package).unwrap();
        let second = e.primary_resources_key(package).unwrap();
        let read = |id, key: &str, ty: &str| {
            &e.java_instances.values[&id].fields[&(KEY.into(), key.into(), ty.into())]
        };
        assert_eq!(read(first, "mResDir", STRING), &Value::Reference(path));
        assert_eq!(read(first, "mDisplayId", "I"), &Value::Int(-1));
        assert_eq!(read(first, "mHash", "I"), &Value::Int(1_940_957_580));
        assert_eq!(read(first, "mHash", "I"), read(second, "mHash", "I"));
        let config = "Landroid/content/res/Configuration;";
        assert_ne!(
            read(first, "mOverrideConfiguration", config),
            read(second, "mOverrideConfiguration", config)
        );
    }
    #[test]
    fn current_overlays_keep_duplicates_but_legacy_appends_compare_contents() {
        let (mut e, _, _) = super::super::tests::fixture();
        let current = arrays::allocate(&mut e, PKG, ARRAY, 2).unwrap();
        let old = arrays::allocate(&mut e, PKG, ARRAY, 3).unwrap();
        let first = e.new_string("overlay").unwrap();
        let same = e.new_string("overlay").unwrap();
        let extra = e.new_string("legacy").unwrap();
        assert_ne!(first, same);
        for i in 0..2 {
            arrays::put_reference(&mut e, current, i, first).unwrap();
        }
        for (i, id) in [(0, same), (1, extra), (2, extra)] {
            arrays::put_reference(&mut e, old, i, id).unwrap();
        }
        let merged = overlays(&mut e, old, current).unwrap();
        assert_eq!(arrays::length(&e, merged).unwrap(), 3);
        for (i, id) in [(0, first), (1, first), (2, extra)] {
            assert_eq!(arrays::get_reference(&e, merged, i).unwrap(), id);
        }
        let clone = overlays(&mut e, old, 0).unwrap();
        assert_ne!(clone, old);
        assert_eq!(arrays::length(&e, clone).unwrap(), 3);
        assert_eq!(overlays(&mut e, 0, 0).unwrap(), 0);
        let empty = arrays::allocate(&mut e, PKG, ARRAY, 0).unwrap();
        assert_eq!(array_hash(&mut e, empty).unwrap(), 1);
        assert_eq!(array_hash(&mut e, 0).unwrap(), 0);
    }
}
