//! Android 16 SQLite file functions executed by the guest `AArch64` image.
use droidvm_emu::Engine;
use std::path::Path;

fn bind_environment(e: &mut Engine, entries: &[&str]) -> anyhow::Result<()> {
    let table = e.alloc_data((entries.len() as u64 + 1) * 8, 8)?;
    for (i, entry) in entries.iter().enumerate() {
        let text = e.alloc_data(entry.len() as u64 + 1, 1)?;
        e.write(text, entry.as_bytes())?;
        e.write(text + entry.len() as u64, &[0])?;
        e.write_u64(table + i as u64 * 8, text)?;
    }
    e.write_u64(table + entries.len() as u64 * 8, 0)?;
    let cell = e.data_import("environ")?;
    e.write_u64(cell, table)?;
    Ok(())
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn android_delete_file_checks_storage_prefixes_and_never_inherits_another_guest(
) -> anyhow::Result<()> {
    let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sqlite/fileprobe.so");
    let bytes = std::fs::read(image)?;
    let paths = [
        "/store/primary/a",
        "/store/private/a",
        "/store/secondary/a",
        "/store/primary-extra/a",
    ];
    let mut independent = Engine::new()?;
    independent.mount_writable(b"/store/primary")?;
    independent.seed_writable_file(paths[0], b"other")?;
    for (env, expected) in [
        (
            &[
                "EXTERNAL_STORAGE=/store/primary",
                "SECONDARY_STORAGE=/unused::/store/secondary:",
            ][..],
            [-1, -1, -1, 1, 0, 1, 1, 0, 0, 0],
        ),
        (&[][..], [-1; 10]),
        (
            &["SECONDARY_STORAGE=:/unused"][..],
            [-1, -1, 1, 1, 0, 1, 1, 0, 0, 0],
        ),
    ] {
        let mut e = Engine::new()?;
        e.mount_writable(b"/store")?;
        for dir in ["primary", "private", "secondary", "primary-extra"] {
            e.seed_writable_directory(&format!("/store/{dir}"))?;
        }
        for file in paths {
            e.seed_writable_file(file, b"keep")?;
        }
        bind_environment(&mut e, env)?;
        let module = e.load_library("fileprobe.so", &bytes)?;
        e.run_onload(&module)?;
        let status = e
            .find_symbol("files_status")
            .ok_or_else(|| anyhow::anyhow!("missing status"))?;
        assert_eq!(e.read(status, 4)?, 0_i32.to_le_bytes());
        let results = e
            .find_symbol("files_result")
            .ok_or_else(|| anyhow::anyhow!("missing results"))?;
        for (i, n) in expected.iter().copied().enumerate() {
            assert_eq!(
                e.read(results + i as u64 * 4, 4)?,
                i32::to_le_bytes(n),
                "case {i}, {env:?}"
            );
        }
        for (path, index) in paths.into_iter().zip([3, 2, 5, 6]) {
            let contents = e.writable_file_bytes(path);
            if expected[index] == 1 {
                assert_eq!(contents, None);
            } else {
                assert_eq!(contents.unwrap(), b"keep");
            }
        }
        assert_eq!(independent.writable_file_bytes(paths[0]).unwrap(), b"other");
    }
    Ok(())
}
