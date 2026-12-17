//! Real `AArch64` SQLite running inside Unicorn, independent of the Java API.
use droidvm_emu::Engine;
use std::{path::Path, time::Duration};

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn sqlite_commits_rolls_back_and_reopens_guest_files() -> anyhow::Result<()> {
    let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sqlite/sqlprobe.so");
    let bytes = std::fs::read(image)?;
    for seconds in [1_700_000_000, 1_750_000_000] {
        let mut e = Engine::new()?;
        e.configure_clock(Duration::from_secs(seconds), Duration::from_secs(1))?;
        e.mount_writable(b"/data/databases")?;
        let module = e.load_library("sqlprobe.so", &bytes)?;
        e.run_onload(&module)?;
        let symbol = |name: &str| {
            e.find_symbol(name)
                .ok_or_else(|| anyhow::anyhow!("missing {name}"))
        };
        assert_eq!(e.read(symbol("probe_status")?, 4)?, 0_i32.to_le_bytes());
        assert_eq!(e.read_u64(symbol("probe_sum")?)?, 42);
        assert_eq!(e.read_u64(symbol("probe_time")?)?, seconds);
        assert_eq!(e.read_u64(symbol("memory_sum")?)?, 42);
        assert_eq!(e.read_u64(symbol("memory_time")?)?, seconds);
        assert_eq!(e.read_u64(symbol("reopened_sum")?)?, 42);
        let data = e.writable_file_bytes("/data/databases/probe.db").unwrap();
        assert!(data.starts_with(b"SQLite format 3\0"));
    }
    Ok(())
}
