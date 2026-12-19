use super::{tests::apk, Archive};
use crate::Error;

#[test]
fn verified_library_checks_the_exact_abi_name_size_and_contents() {
    let data = vec![42; 8193];
    let names = [
        "libc++_shared.so",
        "libndk_compat.so",
        "libv2.1.so",
        "plugin.SO",
    ];
    let paths = names.map(|name| format!("lib/arm64-v8a/{name}"));
    let mut entries: Vec<_> = paths.iter().map(|p| (p.as_str(), data.clone())).collect();
    entries.push(("lib/x86_64/libother.so", data.clone()));
    let (_dir, path, hash) = apk(&entries);
    let archive = Archive::open(&path, &hash).unwrap();
    for name in names {
        archive.verified_library(name, &data).unwrap();
    }
    for name in ["libother.so", "Plugin.SO", "absent.so"] {
        assert!(matches!(archive.verified_library(name, &data),
            Err(Error::DeviceProfile(s)) if s.contains("APK entry")));
    }
    let mut changed = data.clone();
    changed[8192] ^= 1;
    for bytes in [&data[..8192], &changed] {
        assert!(matches!(archive.verified_library(names[0], bytes),
            Err(Error::DeviceProfile(s)) if s.contains("differs")));
    }
}

#[test]
fn verified_library_rejects_non_bare_names_before_zip_lookup() {
    let (_dir, path, hash) = apk(&[("lib/arm64-v8a/libx.so", vec![1])]);
    let archive = Archive::open(&path, &hash).unwrap();
    for name in [
        "",
        ".so",
        "x",
        "libx.so.1",
        "a/b.so",
        "a\\b.so",
        "a\0b.so",
        "../libx.so",
    ] {
        assert!(
            matches!(archive.verified_library(name,&[1]),
            Err(Error::DeviceProfile(s)) if s.contains("bare .so")),
            "{name:?}"
        );
    }
}
