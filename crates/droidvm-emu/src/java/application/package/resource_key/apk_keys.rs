//! Android 16 ResourcesManager.java:234–259,585–587,631–658.
//! Extraction preserves input order. No host path is opened here.
use super::{
    arrays, assign, combine, construct, strings, Engine, Error, Value, ARRAY, KEY, STRING,
};
use crate::java::instances::Construction;
const APK: &str = "android/app/ResourcesManager$ApkKey";

fn get(e: &Engine, id: u64, class: &str, key: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|o| o.class == class && o.construction == Construction::Complete)
        .and_then(|o| o.fields.get(&(class.into(), key.into(), ty.into())))
        .cloned()
        .ok_or_else(|| Error::InvalidJavaField(key.into()))
}

fn path_entry(e: &mut Engine, path: u64, shared: bool, overlay: bool) -> Result<u64, Error> {
    strings::contents(e, path)?;
    construct(e, &[APK], |e, id, owner| {
        assign(e, id, owner, "path", STRING, Value::Reference(path))?;
        assign(e, id, owner, "sharedLib", "Z", Value::Boolean(shared))?;
        assign(e, id, owner, "overlay", "Z", Value::Boolean(overlay))
    })
}

fn parts(e: &Engine, id: u64) -> Result<(u64, bool, bool), Error> {
    match (
        get(e, id, APK, "path", STRING)?,
        get(e, id, APK, "sharedLib", "Z")?,
        get(e, id, APK, "overlay", "Z")?,
    ) {
        (Value::Reference(path), Value::Boolean(shared), Value::Boolean(overlay)) => {
            Ok((path, shared, overlay))
        }
        _ => Err(Error::InvalidJavaObject(APK.into())),
    }
}

impl Engine {
    /// Extract ordered managed asset keys before adding system assets.
    pub fn resource_apk_keys(&mut self, key: u64) -> Result<Vec<u64>, Error> {
        let mut entries = Vec::new();
        let Value::Reference(base) = get(self, key, KEY, "mResDir", STRING)? else {
            return Err(Error::InvalidJavaField("mResDir".into()));
        };
        if base != 0 {
            entries.push(path_entry(self, base, false, false)?);
        }
        for (field, shared, overlay) in [
            ("mSplitResDirs", false, false),
            ("mLibDirs", true, false),
            ("mOverlayPaths", false, true),
        ] {
            let Value::Reference(array) = get(self, key, KEY, field, ARRAY)? else {
                return Err(Error::InvalidJavaField(field.into()));
            };
            if array == 0 {
                continue;
            }
            for index in 0..arrays::length(self, array)? {
                let path = arrays::get_reference(self, array, index as i32)?;
                if shared && !strings::contents(self, path)?.ends_with(&b".apk".map(u16::from)) {
                    continue;
                }
                entries.push(path_entry(self, path, shared, overlay)?);
            }
        }
        Ok(entries)
    }
    /// Compare managed asset keys by the original path contents and both roles.
    pub fn resource_apk_key_equals(&self, id: u64, other: u64) -> Result<bool, Error> {
        let (path, shared, overlay) = parts(self, id)?;
        if other == 0
            || self
                .java_instances
                .values
                .get(&other)
                .is_none_or(|o| o.class != APK)
        {
            return Ok(false);
        }
        let (rhs, rhs_shared, rhs_overlay) = parts(self, other)?;
        Ok(
            strings::contents(self, path)? == strings::contents(self, rhs)?
                && shared == rhs_shared
                && overlay == rhs_overlay,
        )
    }

    /// Compute the Java key hash over the original path and both asset roles.
    pub fn resource_apk_key_hash(&mut self, id: u64) -> Result<i32, Error> {
        let (path, shared, overlay) = parts(self, id)?;
        let boolean = |bit| if bit { 1231 } else { 1237 };
        Ok([
            strings::hash_code(self, path)?,
            boolean(shared),
            boolean(overlay),
        ]
        .into_iter()
        .fold(1, combine) as i32)
    }
    /// Resolve the framework overlay cache filename, preserving UTF-16 units.
    pub fn resource_apk_load_path(&mut self, id: u64) -> Result<u64, Error> {
        let (path, _, overlay) = parts(self, id)?;
        if !overlay {
            return Ok(path);
        }
        let original = strings::contents(self, path)?;
        let tail = original
            .get(1..)
            .ok_or_else(|| Error::InvalidJavaObject("empty overlay path".into()))?;
        let units: Vec<_> = "/data/resource-cache/"
            .encode_utf16()
            .chain(tail.iter().map(|&unit| {
                if unit == u16::from(b'/') {
                    u16::from(b'@')
                } else {
                    unit
                }
            }))
            .chain("@idmap".encode_utf16())
            .collect();
        self.new_utf16_string(&units)
    }
}

#[test]
fn shared_apks_filter_by_case_and_overlays_keep_the_original_cache_key() {
    let (mut e, _, info) = super::super::tests::fixture();
    let path = e.new_string("/pkg/app.apk").unwrap();
    let jar = e.new_string("/pkg/code.jar").unwrap();
    let upper = e.new_string("/pkg/UPPER.APK").unwrap();
    let overlay = e.new_string("/vendor/overlay/字体.apk").unwrap();
    let libs = arrays::allocate(&mut e, KEY, ARRAY, 3).unwrap();
    for (i, id) in [(0, jar), (1, path), (2, upper)] {
        arrays::put_reference(&mut e, libs, i, id).unwrap();
    }
    let paths = arrays::allocate(&mut e, KEY, ARRAY, 1).unwrap();
    arrays::put_reference(&mut e, paths, 0, overlay).unwrap();
    for (name, ty, value) in [
        ("sourceDir", STRING, path),
        ("sharedLibraryFiles", ARRAY, libs),
        ("overlayPaths", ARRAY, paths),
    ] {
        assign(&mut e, info, super::INFO, name, ty, Value::Reference(value)).unwrap();
    }
    assign(&mut e, info, super::INFO, "uid", "I", Value::Int(10000)).unwrap();
    let package = e.new_detached_code_package(info).unwrap();
    let key = e.primary_resources_key(package).unwrap();
    let entries = e.resource_apk_keys(key).unwrap();
    assert_eq!(entries.len(), 3);
    assert_eq!(parts(&e, entries[0]).unwrap(), (path, false, false));
    assert_eq!(parts(&e, entries[1]).unwrap(), (path, true, false));
    assert_eq!(e.resource_apk_load_path(entries[0]).unwrap(), path);
    let app_hash = e.resource_apk_key_hash(entries[0]).unwrap();
    assert_eq!(
        app_hash.wrapping_sub(e.resource_apk_key_hash(entries[1]).unwrap()),
        186
    );
    let idmap = e.resource_apk_load_path(entries[2]).unwrap();
    assert!(strings::contents(&e, idmap)
        .unwrap()
        .iter()
        .copied()
        .eq("/data/resource-cache/vendor@overlay@字体.apk@idmap".encode_utf16()));
    assert_eq!(parts(&e, entries[2]).unwrap(), (overlay, false, true));
    assert!(e.resource_apk_keys(entries[2]).is_err());
}

#[test]
fn apk_key_equality_checks_contents_even_when_hashes_collide() {
    let (mut e, _, info) = super::super::tests::fixture();
    let first = e.new_string("/Aa.apk").unwrap();
    let second = e.new_string("/Aa.apk").unwrap();
    assert_ne!(first, second);
    let collision = e.new_string("/BB.apk").unwrap();
    let a = path_entry(&mut e, first, false, false).unwrap();
    let b = path_entry(&mut e, second, false, false).unwrap();
    let c = path_entry(&mut e, collision, false, false).unwrap();
    let overlay = path_entry(&mut e, first, false, true).unwrap();
    let shared = path_entry(&mut e, first, true, false).unwrap();
    assert_eq!(
        e.resource_apk_key_hash(a).unwrap(),
        e.resource_apk_key_hash(c).unwrap()
    );
    assert!(e.resource_apk_key_equals(a, b).unwrap());
    assert!(e.resource_apk_key_equals(b, a).unwrap());
    for other in [0, info, c, overlay, shared] {
        assert!(!e.resource_apk_key_equals(a, other).unwrap());
    }
    assert!(e.resource_apk_key_equals(info, a).is_err());
}
