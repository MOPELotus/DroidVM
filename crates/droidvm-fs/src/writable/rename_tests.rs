use super::{Writable, MAX_WRITABLE_FILE, MAX_WRITABLE_TOTAL};
use crate::{Descriptors, OpenError};

const MAIN: &[u8] = b"/data/shared_prefs/example.xml";
const BACKUP: &[u8] = b"/data/shared_prefs/example.xml.bak";
const OTHER: &[u8] = b"/data/shared_prefs/other.xml";

fn fixture() -> Writable {
    let root = Writable::new(b"/data").unwrap();
    root.create_directory(b"/data/shared_prefs").unwrap();
    root.create(MAIN, b"one".to_vec()).unwrap();
    root.create(OTHER, b"other".to_vec()).unwrap();
    root
}

fn open(table: &mut Descriptors, root: &Writable, path: &[u8]) -> i32 {
    table
        .open_writable(2, root.read(path).unwrap(), root.clone(), path.to_vec())
        .unwrap()
}

#[test]
fn rename_replaces_only_the_target_and_both_old_handles_keep_their_files() {
    let root = fixture();
    root.create(BACKUP, b"old".to_vec()).unwrap();
    let mut fds = Descriptors::default();
    let src = open(&mut fds, &root, MAIN);
    let dest = open(&mut fds, &root, BACKUP);
    root.rename(MAIN, BACKUP).unwrap();
    assert_eq!(root.read(MAIN), None);
    assert_eq!(root.read(BACKUP).unwrap(), b"one");
    assert_eq!(fds.link_target(src), None);
    assert_eq!(fds.link_target(dest), None);
    assert_eq!(fds.link_target_owned(src).unwrap(), BACKUP);
    assert_eq!(
        fds.link_target_owned(dest).unwrap(),
        b"/data/shared_prefs/example.xml.bak (deleted)"
    );
    assert_eq!(fds.writable_at(dest, 0).unwrap(), b"old");
    root.create(MAIN, b"fresh".to_vec()).unwrap();
    let new = open(&mut fds, &root, BACKUP);
    assert_eq!(fds.link_target(new), Some(BACKUP));
    fds.writable_write_at(src, 0, b"O").unwrap();
    assert_eq!(fds.writable_at(new, 0).unwrap(), b"One");
    fds.writable_write_at(dest, 3, b"!").unwrap();
    assert_eq!(fds.writable_at(dest, 0).unwrap(), b"old!");
    assert_eq!(root.read(BACKUP).unwrap(), b"One");
    assert_eq!(root.read(MAIN).unwrap(), b"fresh");
    assert_eq!(root.read(OTHER).unwrap(), b"other");
    fds.writable_truncate(dest, 0).unwrap();
    assert_eq!(fds.writable_length(dest), Some(0));
    assert_eq!(root.read(BACKUP).unwrap(), b"One");
}

#[test]
fn unlinked_node_survives_name_reuse_and_is_reclaimed_at_last_close() {
    let root = fixture();
    let mut fds = Descriptors::default();
    let first = open(&mut fds, &root, MAIN);
    let other = open(&mut fds, &root, MAIN);
    let dup = fds.duplicate(first).unwrap().unwrap();
    assert!(fds.advance_writable(first, 2));
    assert_eq!(fds.writable_position(dup), Some(2));
    assert_eq!(fds.writable_position(other), Some(0));
    root.unlink(MAIN).unwrap();
    assert_eq!(root.unlink(MAIN), Err(2));
    assert_eq!(
        fds.open_writable(0, b"one".to_vec(), root.clone(), MAIN.to_vec()),
        Err(OpenError::Errno(2))
    );
    root.create(MAIN, b"two".to_vec()).unwrap();
    fds.writable_write_at(other, 3, b"!").unwrap();
    assert_eq!(fds.writable_at(dup, 0).unwrap(), b"one!");
    assert_eq!(root.read(MAIN).unwrap(), b"two");
    assert_eq!(root.store.lock().unwrap().total, 12);
    assert!(fds.close(first));
    assert!(fds.close(other));
    assert_eq!(root.store.lock().unwrap().total, 12);
    assert!(fds.close(dup));
    assert_eq!(root.store.lock().unwrap().total, 8);
    assert_eq!(root.store.lock().unwrap().nodes.len(), 2);
}

#[test]
fn failed_renames_leave_every_name_and_descriptor_intact() {
    let root = fixture();
    let mut fds = Descriptors::default();
    let id = open(&mut fds, &root, MAIN);
    let dir = b"/data/shared_prefs/nested";
    root.create_directory(dir).unwrap();
    root.create(b"/data/shared_prefs/sub/file", vec![1])
        .unwrap();
    let before = root.names();
    assert_eq!(root.rename(BACKUP, OTHER), Err(2));
    assert_eq!(root.rename(BACKUP, BACKUP), Err(2));
    assert_eq!(root.rename(MAIN, dir), Err(21));
    assert_eq!(root.rename(dir, MAIN), Err(21));
    assert_eq!(root.unlink(dir), Err(21));
    assert_eq!(root.rename(MAIN, b"/data/shared_prefs/sub"), Err(21));
    assert_eq!(root.rename(MAIN, b"/data/other"), Err(18));
    assert_eq!(root.rename(MAIN, b"/data/../outside"), Err(2));
    assert_eq!(root.rename(MAIN, b"/etc/passwd"), Err(2));
    assert_eq!(
        root.create(b"/data/shared_prefs/example.xml/child", vec![]),
        Err(20)
    );
    assert_eq!(
        root.create_directory(b"/data/shared_prefs/example.xml/child"),
        Err(20)
    );
    root.rename(MAIN, MAIN).unwrap();
    assert_eq!(fds.link_target(id), Some(MAIN));
    assert_eq!(root.names(), before);
    assert_eq!(root.read(MAIN).unwrap(), b"one");
    assert_eq!(root.read(OTHER).unwrap(), b"other");
    assert_eq!(root.read(b"/data/shared_prefs/sub/file").unwrap(), vec![1]);
}

#[test]
fn failed_preference_write_preserves_backup_and_recovery_replaces_partial_data() {
    // SharedPreferencesImpl.java:158–160,779–794,841,879.
    let root = fixture();
    root.rename(MAIN, BACKUP).unwrap();
    root.create(MAIN, b"partial".to_vec()).unwrap();
    assert_eq!(root.write_at(MAIN, MAX_WRITABLE_FILE, b"!"), Err(27));
    assert_eq!(root.read(MAIN).unwrap(), b"partial");
    assert_eq!(root.read(BACKUP).unwrap(), b"one");
    root.unlink(MAIN).unwrap();
    root.rename(BACKUP, MAIN).unwrap();
    assert_eq!(root.read(MAIN).unwrap(), b"one");
    root.rename(MAIN, BACKUP).unwrap();
    root.create(MAIN, b"complete".to_vec()).unwrap();
    root.unlink(BACKUP).unwrap();
    assert_eq!(root.read(MAIN).unwrap(), b"complete");
    assert!(!root.has_file(BACKUP));
    assert_eq!(root.read(OTHER).unwrap(), b"other");
}

#[test]
fn unlinked_bytes_count_toward_quota_and_errors_are_atomic() {
    let root = Writable::new(b"/data").unwrap();
    let mut fds = Descriptors::default();
    root.create(MAIN, vec![1]).unwrap();
    let id = open(&mut fds, &root, MAIN);
    root.unlink(MAIN).unwrap();
    for i in 0..MAX_WRITABLE_TOTAL / MAX_WRITABLE_FILE {
        let size = if i == 0 {
            MAX_WRITABLE_FILE - 1
        } else {
            MAX_WRITABLE_FILE
        };
        root.create(format!("/data/{i}").as_bytes(), vec![0; size])
            .unwrap();
    }
    assert_eq!(root.truncate(b"/data/0", MAX_WRITABLE_FILE), Err(28));
    assert_eq!(root.length(b"/data/0"), Some(MAX_WRITABLE_FILE - 1));
    assert_eq!(fds.writable_write_at(id, 0, b"ab"), Err(28));
    assert_eq!(fds.writable_truncate(id, 2), Err(28));
    assert_eq!(fds.writable_at(id, 0).unwrap(), vec![1]);
    assert_eq!(root.create(MAIN, vec![1]), Err(28));
    assert_eq!(root.store.lock().unwrap().total, MAX_WRITABLE_TOTAL);
    assert!(fds.close(id));
    root.create(MAIN, vec![2]).unwrap();
    assert_eq!(root.read(MAIN).unwrap(), vec![2]);
}

#[test]
fn a_stale_snapshot_cannot_undo_truncation_and_failed_open_drops_its_handle() {
    let root = fixture();
    let mut fds = Descriptors::new(4);
    let bytes = root.read(MAIN).unwrap();
    root.truncate(MAIN, 0).unwrap();
    let id = fds
        .open_writable(2, bytes, root.clone(), MAIN.to_vec())
        .unwrap();
    assert_eq!(fds.writable_length(id), Some(0));
    assert_eq!(
        fds.open_writable(2, vec![], root.clone(), OTHER.to_vec()),
        Err(OpenError::Limit)
    );
    root.unlink(OTHER).unwrap();
    assert_eq!(root.store.lock().unwrap().total, 0);
    root.write_at(MAIN, 0, b"abc").unwrap();
    assert_eq!(fds.writable_at(id, 0).unwrap(), b"abc");
    root.truncate(MAIN, 1).unwrap();
    assert_eq!(fds.writable_at(id, 0).unwrap(), b"a");
}

#[test]
fn mode_belongs_to_the_inode_not_the_path_or_description() {
    let root = fixture();
    let mut fds = Descriptors::default();
    let first = open(&mut fds, &root, MAIN);
    let replaced = open(&mut fds, &root, OTHER);
    assert_eq!(root.file_metadata(MAIN), Some((3, 0o600)));
    root.set_file_permissions(MAIN, 0o660).unwrap();
    root.rename(MAIN, OTHER).unwrap();
    assert_eq!(fds.writable_metadata(first), Some((3, 0o660)));
    assert_eq!(fds.writable_metadata(replaced), Some((5, 0o600)));
    root.truncate(OTHER, 1).unwrap();
    assert_eq!(root.file_metadata(OTHER), Some((1, 0o660)));
    root.unlink(OTHER).unwrap();
    assert_eq!(root.set_file_permissions(OTHER, 0o660), Err(2));
    assert_eq!(root.file_metadata(OTHER), None);
    root.create(OTHER, b"new".to_vec()).unwrap();
    assert_eq!(root.set_file_permissions(OTHER, 0o10000), Err(22));
    assert_eq!(root.file_metadata(OTHER), Some((3, 0o600)));
    assert_eq!(fds.writable_metadata(first), Some((1, 0o660)));
    assert_eq!(
        root.set_file_permissions(b"/data/shared_prefs", 0o660),
        Err(21)
    );
    assert_eq!(
        root.directory_permissions(b"/data/shared_prefs"),
        Some(0o700)
    );
}
