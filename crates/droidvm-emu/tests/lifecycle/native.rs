use super::{engine, write_profile, Engine, Result, APK, CLASS, DATA, PACKAGE};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
};

const APP: &str = "libprobe.v1.so";
const RUNTIME: &str = "libc++_shared.so";

fn compile_probe(dir: &Path, name: &str, source: &Path) -> Result<Vec<u8>> {
    let so = dir.join(name);
    let clang = match std::env::var_os("DROIDVM_TEST_CLANG") {
        Some(path) => path.into(),
        None => std::path::PathBuf::from(std::env::var("ANDROID_HOME")?)
            .join("ndk/28.2.13676358/toolchains/llvm/prebuilt/linux-x86_64/bin/clang"),
    };
    assert!(Command::new(clang)
        .args([
            "--target=aarch64-linux-android28",
            "-fPIC",
            "-shared",
            "-nostdlib",
            &format!("-Wl,-soname,{name}")
        ])
        .arg(source)
        .arg("-o")
        .arg(&so)
        .status()?
        .success());
    Ok(fs::read(so)?)
}

fn installed_probe(dir: &Path, runtime: bool, source: &str) -> Result<PathBuf> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bytes = compile_probe(dir, APP, &root.join("tests/apks").join(source))?;
    let apk = dir.join("installed.apk");
    fs::copy(root.join("target/apks/native.apk"), &apk)?;
    let mut zip =
        zip::ZipWriter::new_append(fs::OpenOptions::new().read(true).write(true).open(&apk)?)?;
    zip.start_file(
        format!("lib/arm64-v8a/{APP}"),
        zip::write::SimpleFileOptions::default(),
    )?;
    zip.write_all(&bytes)?;
    if runtime {
        // A separate synthetic image exercises the mandatory preload. No C++
        // ABI is needed for this fixture's constructor or JNI entry.
        let source = dir.join("preload.c");
        fs::write(&source, "unsigned long preload_marker = 42;")?;
        let data = compile_probe(dir, RUNTIME, &source)?;
        zip.start_file(
            format!("lib/arm64-v8a/{RUNTIME}"),
            zip::write::SimpleFileOptions::default(),
        )?;
        zip.write_all(&data)?;
    }
    zip.finish()?;
    Ok(apk)
}

#[test]
#[ignore = "run tests/apks/build.sh and install Android NDK 28.2 or set DROIDVM_TEST_CLANG"]
fn system_load_library_uses_the_installed_apk_once() -> Result<()> {
    const LIB: &str = "/data/app/org.droidvm.lifecycle/lib/arm64";
    let dir = tempfile::tempdir()?;
    let apk = installed_probe(dir.path(), false, "probe.c")?;
    let bytes = fs::read(dir.path().join(APP))?;
    let mut archive = droidvm_apk::Apk::open(&apk)?;
    let entry = "lib/arm64-v8a/libprobe.v1.so";
    assert!(archive.entry_matches(entry, &bytes)?);
    assert!(!archive.entry_matches(entry, &bytes[..bytes.len() - 1])?);
    let mut changed = bytes.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert!(!archive.entry_matches(entry, &changed)?);
    assert!(matches!(
        archive.entry_matches("lib/x86_64/libprobe.v1.so", &bytes),
        Err(droidvm_apk::ApkError::Missing(_))
    ));
    drop(archive);
    let mut e = engine(&apk)?;
    fs::write(&apk, b"replacement")?;
    assert_eq!(e.mount_apk_libraries(LIB.as_bytes())?, 1);
    assert!(e
        .installed_library_bytes(b"/system/lib64/libprobe.v1.so")
        .is_err());
    assert_eq!(
        &*e.installed_library_bytes(format!("{LIB}/libprobe.v1.so").as_bytes())?,
        &bytes
    );
    let (loader, dex) = e.open_installed_path_class_loader_without_oat(APK, Some(LIB), DATA)?;
    e.bind_apk_class_loader(loader, dex)?;
    let Err(droidvm_emu::Error::JavaNativeLoadUnavailable {
        filename,
        loader: requested,
        caller,
    }) = e.call_static_java(CLASS, "loadProbeLibrary", "()V", &[])
    else {
        panic!("expected the disabled native load boundary");
    };
    assert_eq!(requested, loader);
    assert_eq!(caller, e.intern_class(CLASS)?);
    let expected =
        e.intern_utf16_string(&format!("{LIB}/{APP}").encode_utf16().collect::<Vec<_>>())?;
    assert_eq!(e.intern_string_object(filename)?, expected);
    assert_eq!(e.find_symbol("probe_trace"), None);
    e.enable_installed_jni_loading(loader)?;
    assert_eq!(e.find_symbol("probe_trace"), None);
    for _ in 0..2 {
        e.call_static_java(CLASS, "loadProbeLibrary", "()V", &[])?;
        let trace = e.find_symbol("probe_trace").ok_or("missing probe trace")?;
        assert_eq!(e.read_u64(trace)?, 12);
        let slot = e.find_symbol("probe_process").ok_or("missing argv probe")?;
        assert_eq!(e.read_cstr(e.read_u64(slot)?)?, PACKAGE);
    }
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh and install Android NDK 28.2 or set DROIDVM_TEST_CLANG"]
fn profile_initialization_loads_verified_images_and_retains_their_state() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let apk = installed_probe(dir, true, "probe.c")?;
    let device = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../device/device.json");
    let contract = write_profile(&apk, &device, dir)?;
    let start = || Engine::initialize_profile(dir, &contract, &apk, &device, &[APP]);
    let e = start()?;
    for (name, value) in [("preload_marker", 42), ("probe_trace", 12)] {
        let address = e.find_symbol(name).ok_or("missing probe export")?;
        assert_eq!(e.read_u64(address)?, value);
    }
    assert_eq!(e.bound_native_declarations().len(), 0);
    assert_eq!(Engine::capture(dir, &[APP])?.0.len(), 0);
    fs::write(dir.join(APP), b"wrong library")?;
    assert!(
        matches!(start(),Err(droidvm_emu::Error::DeviceProfile(msg)) if msg.contains(APP) && msg.contains("differs"))
    );
    Ok(())
}

#[test]
#[ignore = "run tests/apks/build.sh and install Android NDK 28.2 or set DROIDVM_TEST_CLANG"]
fn native_library_calls_host_handles_without_concrete_subclasses() -> Result<()> {
    use droidvm_emu::{Error, HostCallbackResult, NativeArgument, NativeReturn};
    const OWNER: &str = "org/droidvm/lifecycle/ProbeCallback";
    const LIB: &str = "/data/app/org.droidvm.lifecycle/lib/arm64";
    let dir = tempfile::tempdir()?;
    let apk = installed_probe(dir.path(), false, "callback.c")?;
    for (ty, entry, expected) in [
        (OWNER, "callAbstract", 42),
        (
            "org/droidvm/lifecycle/ProbeCallback$Listener",
            "callInterface",
            91,
        ),
    ] {
        let mut e = engine(&apk)?;
        e.mount_apk_libraries(LIB.as_bytes())?;
        let (loader, dex) = e.open_installed_path_class_loader_without_oat(APK, Some(LIB), DATA)?;
        e.bind_apk_class_loader(loader, dex)?;
        e.enable_installed_jni_loading(loader)?;
        e.call_static_java(CLASS, "loadProbeLibrary", "()V", &[])?;

        assert!(e.allocate_native_argument(ty, false).is_err());
        let handle = NativeArgument::Reference(e.allocate_native_argument(ty, true)?);
        e.register_instance_callback(ty, "answer", "()I", HostCallbackResult::Int(expected))?;
        let descriptor = format!("(L{ty};Z)I");
        let invoke = |e: &mut Engine, missing| {
            e.call_bound_native(
                OWNER,
                entry,
                &descriptor,
                None,
                &[handle, NativeArgument::Boolean(missing)],
            )
        };
        assert_eq!(invoke(&mut e, false)?, NativeReturn::Int(expected));
        if ty == OWNER {
            assert_eq!(
                e.call_bound_native(OWNER, "overrides", &format!("(L{ty};)I"), None, &[handle])?,
                NativeReturn::Int(8)
            );
        }
        let err = invoke(&mut e, true).unwrap_err();
        assert!(
            matches!(&err, Error::JavaLinkingUnavailable(msg)
                if msg == &format!("unregistered instance callback: L{ty};->missing()I")),
            "{err:?}"
        );
    }
    Ok(())
}
