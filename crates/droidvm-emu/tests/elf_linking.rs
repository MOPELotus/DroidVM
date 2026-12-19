use droidvm_emu::{elf, Engine, Error};
use std::{path::Path, process::Command};

fn run(tool: &str, args: &[&str], directory: &Path) {
    let output = Command::new(tool)
        .args(args)
        .current_dir(directory)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
#[ignore = "requires DROIDVM_TEST_CLANG and DROIDVM_TEST_LD (AArch64 ELF linker)"]
fn toolchain_generated_shared_objects_resolve_real_relocations() {
    let clang = std::env::var("DROIDVM_TEST_CLANG").unwrap();
    let linker = std::env::var("DROIDVM_TEST_LD").unwrap();
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let directory =
        std::env::temp_dir().join(format!("droidvm-elf-{}-{stamp}", std::process::id()));
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(
        directory.join("provider.s"),
        r"
.text
.global function
.type function,%function
function: ret
.data
.global data
.type data,%object
.size data,8
data: .quad 0x1234
",
    )
    .unwrap();
    std::fs::write(
        directory.join("consumer.s"),
        r"
.type function,%function
.type data,%object
.weak missing
.data
.global slots
.type slots,%object
.size slots,24
slots:
.quad function
.quad data
.quad missing
",
    )
    .unwrap();
    for name in ["provider", "consumer"] {
        run(
            &clang,
            &[
                "--target=aarch64-linux-android34",
                "-c",
                &format!("{name}.s"),
                "-o",
                &format!("{name}.o"),
            ],
            &directory,
        );
        run(
            &linker,
            &[
                "-flavor",
                "gnu",
                "-shared",
                &format!("{name}.o"),
                "-o",
                &format!("{name}.so"),
            ],
            &directory,
        );
    }
    let mut engine = Engine::new().unwrap();
    for name in ["provider", "consumer"] {
        let bytes = std::fs::read(directory.join(format!("{name}.so"))).unwrap();
        elf::load(&mut engine, name, &bytes).unwrap();
    }
    let slots = engine.find_symbol("slots").unwrap();
    assert_eq!(
        engine.read_u64(slots).unwrap(),
        engine.find_symbol("function").unwrap()
    );
    assert_eq!(
        engine.read_u64(slots + 8).unwrap(),
        engine.find_symbol("data").unwrap()
    );
    assert_eq!(engine.read_u64(slots + 16).unwrap(), 0);
    assert_eq!(
        engine
            .read_u64(engine.read_u64(slots + 8).unwrap())
            .unwrap(),
        0x1234
    );
    std::fs::remove_dir_all(directory).unwrap();
}

// Each callback appends its own nibble to a module-local trace. Both libraries
// export the same JNI name, but only their own trace should ever change.
fn startup_fixture(directory: &Path, name: &str) -> Vec<u8> {
    startup_fixture_with_entry(directory, name, Some(0x0001_0006))
}

fn startup_fixture_with_entry(directory: &Path, name: &str, version: Option<u32>) -> Vec<u8> {
    let entry = if version.is_some() {
        ".global JNI_OnLoad\n.type JNI_OnLoad,%function\nJNI_OnLoad:\n    mov x2, #4"
    } else {
        ""
    };
    let result = version.unwrap_or_default();
    let low = result & 0xffff;
    let high = result >> 16;
    let source = format!(
        r#"
.data
.balign 8
.global {name}_trace
.protected {name}_trace
.type {name}_trace,%object
.size {name}_trace,8
{name}_trace: .quad 0
.text
.global startup
.hidden startup
.type startup,%function
startup:
    mov x2, #1
    b record
first:
    mov x2, #2
    b record
second:
    mov x2, #3
    b record
{entry}
record:
    adrp x3, {name}_trace
    add x3, x3, :lo12:{name}_trace
    ldr x4, [x3]
    orr x5, x2, x4, lsl #4
    str x5, [x3]
    cmp x2, #4
    b.ne done
    cmp x4, #0x123
    b.eq valid
    mov x6, #0x1234
    cmp x4, x6
    b.ne invalid
valid:
    mov w0, #{low}
    movk w0, #{high}, lsl #16
done:
    ret
invalid:
    mov w0, #-1
    ret
.section .init_array,"aw",%init_array
.balign 8
.quad first, second
"#
    );
    std::fs::write(directory.join("startup.s"), source).unwrap();
    run(
        &std::env::var("DROIDVM_TEST_CLANG").unwrap(),
        &[
            "--target=aarch64-linux-android34",
            "-c",
            "startup.s",
            "-o",
            "startup.o",
        ],
        directory,
    );
    run(
        &std::env::var("DROIDVM_TEST_LD").unwrap(),
        &[
            "-flavor",
            "gnu",
            "-shared",
            "-init",
            "startup",
            "startup.o",
            "-o",
            "startup.so",
        ],
        directory,
    );
    std::fs::read(directory.join("startup.so")).unwrap()
}

#[test]
#[ignore = "requires DROIDVM_TEST_CLANG and DROIDVM_TEST_LD (AArch64 ELF linker)"]
fn constructors_run_once_before_each_modules_own_jni_entry() {
    let directory = tempfile::tempdir().unwrap();
    let mut engine = Engine::new().unwrap();
    let [a, b] = ["alpha", "beta"].map(|name| {
        let bytes = startup_fixture(directory.path(), name);
        engine.load_library(&format!("{name}.so"), &bytes).unwrap()
    });
    let slots = ["alpha_trace", "beta_trace"].map(|name| engine.find_symbol(name).unwrap());
    let traces = |engine: &Engine| slots.map(|slot| engine.read_u64(slot).unwrap());
    assert_eq!(traces(&engine), [0x123, 0x123]);
    engine.run_onload(&a).unwrap();
    assert_eq!(traces(&engine), [0x1234, 0x123]);
    engine.run_onload(&b).unwrap();
    assert_eq!(traces(&engine), [0x1234, 0x1234]);
    engine.run_onload(&a).unwrap();
    assert_eq!(traces(&engine), [0x1_2344, 0x1234]);
}

// Android 16 ART java_vm_ext.cc: a repeated request by the same loader checks
// the earlier result. Direct run_onload calls above stay explicitly repeatable.
#[test]
#[ignore = "requires DROIDVM_TEST_CLANG and DROIDVM_TEST_LD (AArch64 ELF linker)"]
fn jni_library_requests_reuse_the_mapping_and_reject_replaced_bytes() {
    let directory = tempfile::tempdir().unwrap();
    let mut e = Engine::new().unwrap();
    let bytes = startup_fixture(directory.path(), "once");
    let first = e.load_jni_library("once.so", &bytes).unwrap();
    let trace = e.find_symbol("once_trace").unwrap();
    assert_eq!(e.read_u64(trace).unwrap(), 0x1234);

    // A different slice with the same content represents the same library.
    let copy = bytes.clone();
    let again = e.load_jni_library("once.so", &copy).unwrap();
    assert_eq!(again.base, first.base);
    assert_eq!(e.find_symbol("once_trace"), Some(trace));
    assert_eq!(e.read_u64(trace).unwrap(), 0x1234);

    // Both variants are valid libraries. Only the return constant differs.
    let changed = startup_fixture_with_entry(directory.path(), "once", Some(0x0001_0004));
    assert_eq!(bytes.len(), changed.len());
    assert_ne!(bytes, changed);
    assert!(e.load_jni_library("once.so", &changed).is_err());
    assert_eq!(
        e.load_jni_library("once.so", &bytes).unwrap().base,
        first.base
    );
    assert_eq!(e.find_symbol("once_trace"), Some(trace));
    assert_eq!(e.read_u64(trace).unwrap(), 0x1234);
}

#[test]
#[ignore = "requires DROIDVM_TEST_CLANG and DROIDVM_TEST_LD (AArch64 ELF linker)"]
fn jni_error_and_bad_version_are_sticky_without_reentering_guest_code() {
    let directory = tempfile::tempdir().unwrap();
    for version in [u32::MAX, 1] {
        let mut e = Engine::new().unwrap();
        let bytes = startup_fixture_with_entry(directory.path(), "failed", Some(version));
        let result = e.load_jni_library("failed.so", &bytes);
        if version == u32::MAX {
            assert!(matches!(result, Err(Error::OnLoadFailed)));
        } else {
            assert!(matches!(result, Err(Error::InvalidJniVersion(1))));
        }
        let trace = e.find_symbol("failed_trace").unwrap();
        assert_eq!(e.read_u64(trace).unwrap(), 0x1234);
        assert!(e.load_jni_library("failed.so", &bytes).is_err());
        assert_eq!(e.find_symbol("failed_trace"), Some(trace));
        assert_eq!(e.read_u64(trace).unwrap(), 0x1234);
    }
}

#[test]
#[ignore = "requires DROIDVM_TEST_CLANG and DROIDVM_TEST_LD (AArch64 ELF linker)"]
fn jni_library_without_onload_runs_only_its_own_constructors_once() {
    let directory = tempfile::tempdir().unwrap();
    let mut e = Engine::new().unwrap();
    let other = startup_fixture(directory.path(), "other");
    e.load_jni_library("other.so", &other).unwrap();
    let other_trace = e.find_symbol("other_trace").unwrap();
    assert_eq!(e.read_u64(other_trace).unwrap(), 0x1234);

    let plain = startup_fixture_with_entry(directory.path(), "plain", None);
    let first = e.load_jni_library("plain.so", &plain).unwrap();
    let plain_trace = e.find_symbol("plain_trace").unwrap();
    assert_eq!(e.read_u64(plain_trace).unwrap(), 0x123);
    let again = e.load_jni_library("plain.so", &plain).unwrap();
    assert_eq!(again.base, first.base);
    assert_eq!(e.find_symbol("plain_trace"), Some(plain_trace));
    assert_eq!(e.read_u64(plain_trace).unwrap(), 0x123);
    assert_eq!(e.read_u64(other_trace).unwrap(), 0x1234);
}

fn apk_contract(
    dir: &Path,
    libraries: &[(&str, &[u8])],
) -> (std::path::PathBuf, std::path::PathBuf) {
    use sha2::{Digest, Sha256};
    use std::{fs, io::Write};
    let apk = dir.join("client.apk");
    let contract = dir.join("contract.json");
    // Empty DEX class table for a contract without pinned Java declarations.
    let mut dex = [0u8; 112];
    dex[..8].copy_from_slice(b"dex\n039\0");
    dex[32..36].copy_from_slice(&112_u32.to_le_bytes());
    dex[36..40].copy_from_slice(&112_u32.to_le_bytes());
    dex[40..44].copy_from_slice(&0x1234_5678_u32.to_le_bytes());
    let mut zip = zip::ZipWriter::new(fs::File::create(&apk).unwrap());
    zip.start_file("classes.dex", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(&dex).unwrap();
    for (name, data) in libraries {
        let path = format!("lib/arm64-v8a/{name}");
        zip.start_file(path, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap();
    let json = serde_json::json!({
        "schema":1,"coverage":"elf","classes":[],"dex":"classes.dex",
        "apk_sha256":format!("{:x}",Sha256::digest(fs::read(&apk).unwrap())),
        "dex_sha256":format!("{:x}",Sha256::digest(dex))
    });
    fs::write(&contract, json.to_string()).unwrap();
    (apk, contract)
}

#[test]
#[ignore = "requires DROIDVM_TEST_CLANG and DROIDVM_TEST_LD (AArch64 ELF linker)"]
fn verified_apk_library_reaches_constructors_and_jni_onload() {
    let dir = tempfile::tempdir().unwrap();
    let bytes = startup_fixture(dir.path(), "verified");
    let (apk, contract) = apk_contract(dir.path(), &[("libverified.so", &bytes)]);
    let mut engine = Engine::new().unwrap();
    engine.load_java_contract(&contract, &apk).unwrap();
    let mut changed = bytes.clone();
    changed[0] ^= 1;
    assert!(matches!(engine.load_jni_library("libverified.so",&changed),
        Err(Error::DeviceProfile(s)) if s.contains("differs")));
    assert_eq!(engine.find_symbol("verified_trace"), None);
    engine.load_jni_library("libverified.so", &bytes).unwrap();
    let trace = engine.find_symbol("verified_trace").unwrap();
    assert_eq!(engine.read_u64(trace).unwrap(), 0x1234);
}

#[test]
fn verified_batch_rejects_non_bare_names_before_reading_files() {
    let dir = tempfile::tempdir().unwrap();
    let (apk, contract) = apk_contract(dir.path(), &[]);
    for invalid in [
        "../outside.so",
        "/absolute.so",
        "subdir\\lib.so",
        "missing.a",
        "no\0name.so",
    ] {
        let result = Engine::capture_with_java(dir.path(), &contract, &apk, &[invalid]);
        assert!(
            matches!(result,Err(Error::DeviceProfile(ref s)) if s.contains("bare .so")),
            "{invalid:?}"
        );
    }
}

#[test]
#[ignore = "requires DROIDVM_TEST_CLANG and DROIDVM_TEST_LD (AArch64 ELF linker)"]
fn verified_batch_preloads_the_runtime_and_its_apk_dependency() {
    use std::fs;
    const NDK: &str = "libndk_compat.so";
    const RUNTIME: &str = "libc++_shared.so";
    const APP: &str = "libplugin.v2.so";
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let ld = std::env::var("DROIDVM_TEST_LD").unwrap();
    // Reuse the fixture's object file and set the SONAME and DT_NEEDED
    // entries explicitly. The NDK dependency exists only inside the APK.
    startup_fixture_with_entry(dir, "compat", None);
    run(
        &ld,
        &[
            "-flavor",
            "gnu",
            "-shared",
            "-soname",
            NDK,
            "startup.o",
            "-o",
            "compat.elf",
        ],
        dir,
    );
    let dependency = fs::read(dir.join("compat.elf")).unwrap();
    startup_fixture_with_entry(dir, "runtime", None);
    run(
        &ld,
        &[
            "-flavor",
            "gnu",
            "-shared",
            "-soname",
            RUNTIME,
            "startup.o",
            "--no-as-needed",
            "compat.elf",
            "-o",
            RUNTIME,
        ],
        dir,
    );
    let runtime = fs::read(dir.join(RUNTIME)).unwrap();
    let app = startup_fixture(dir, "plugin");
    let (apk, contract) =
        apk_contract(dir, &[(NDK, &dependency), (RUNTIME, &runtime), (APP, &app)]);
    let capture = || Engine::capture_with_java(dir, &contract, &apk, &[RUNTIME, APP]);
    fs::write(dir.join(APP), &runtime).unwrap();
    assert!(
        matches!(capture(),Err(Error::DeviceProfile(s)) if s.contains(APP) && s.contains("differs"))
    );
    fs::write(dir.join(APP), &app).unwrap();
    capture().unwrap();
    fs::write(dir.join(RUNTIME), &app).unwrap();
    assert!(
        matches!(capture(),Err(Error::DeviceProfile(s)) if s.contains(RUNTIME) && s.contains("differs"))
    );
}
