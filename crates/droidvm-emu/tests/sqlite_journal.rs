//! Guest SQLite rollback journal, including recovery after an interrupted transaction.
use droidvm_emu::Engine;
use std::path::Path;

const DB: &str = "/data/db/main";
const LOG: &str = "/data/db/main-journal";

fn run(
    scenario: i32,
    database: Option<&[u8]>,
    journal: Option<&[u8]>,
    expected: i32,
) -> anyhow::Result<Engine> {
    let image = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/sqlite/journalprobe.so");
    let mut e = Engine::new()?;
    e.mount_writable(b"/data/db")?;
    if let Some(bytes) = database {
        e.seed_writable_file(DB, bytes)?;
    }
    if let Some(bytes) = journal {
        e.seed_writable_file(LOG, bytes)?;
    }
    let module = e.load_library("journalprobe.so", &std::fs::read(image)?)?;
    let mode = e
        .find_symbol("journal_scenario")
        .ok_or_else(|| anyhow::anyhow!("missing scenario"))?;
    e.write(mode, &scenario.to_le_bytes())?;
    e.run_onload(&module)?;
    let read = |name: &str| -> anyhow::Result<i32> {
        let addr = e
            .find_symbol(name)
            .ok_or_else(|| anyhow::anyhow!("missing {name}"))?;
        Ok(i32::from_le_bytes(e.read(addr, 4)?.try_into().unwrap()))
    };
    assert_eq!(
        read("journal_status")?,
        0,
        "scenario {scenario}, stage {}",
        read("journal_stage")?
    );
    assert_eq!(read("journal_value")?, expected);
    Ok(e)
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn delete_journal_commit_and_rollback_with_full_and_normal_sync() -> anyhow::Result<()> {
    for scenario in [0, 3] {
        let e = run(scenario, None, None, 42)?;
        assert_eq!(e.writable_file_bytes(LOG), None);
        let db = e.writable_file_bytes(DB).unwrap();
        run(2, Some(&db), None, 42)?;
    }
    Ok(())
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn sqlite_recovers_flushed_pages_only_when_the_hot_journal_is_present() -> anyhow::Result<()> {
    let interrupted = run(1, None, None, 99)?;
    let db = interrupted.writable_file_bytes(DB).unwrap();
    let log = interrupted.writable_file_bytes(LOG).unwrap();
    drop(interrupted);
    // sqlite3.c:57262 aJournalMagic. A separate guest without the journal sees
    // the uncommitted page, proving that rollback needs journal playback.
    assert!(log.starts_with(&[0xd9, 0xd5, 0x05, 0xf9, 0x20, 0xa1, 0x63, 0xd7]));
    run(2, Some(&db), None, 99)?;
    let restored = run(2, Some(&db), Some(&log), 42)?;
    assert_eq!(restored.writable_file_bytes(LOG), None);
    assert_ne!(restored.writable_file_bytes(DB).unwrap(), db);
    Ok(())
}

#[test]
#[ignore = "run tests/sqlite/build.sh first"]
fn truncate_keeps_an_empty_reusable_journal_until_delete_mode_is_selected() -> anyhow::Result<()> {
    let e = run(4, None, None, 42)?;
    let db = e.writable_file_bytes(DB).unwrap();
    let log = e.writable_file_bytes(LOG).unwrap();
    assert_eq!(log, b"");
    let reopened = run(2, Some(&db), Some(&log), 42)?;
    assert_eq!(reopened.writable_file_bytes(LOG).unwrap(), b"");
    let switched = run(5, None, None, 42)?;
    assert_eq!(switched.writable_file_bytes(LOG), None);
    Ok(())
}
