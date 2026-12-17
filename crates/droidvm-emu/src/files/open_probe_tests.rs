//! Android 16 IoUtils.canOpenReadOnly must open and close an actual guest fd.
use super::{
    access_path, can_open_read_only, test_support::errno, test_support::wrapper, PATH_MAX,
};
use crate::{clocks, Engine, Error};
use droidvm_fs::{Descriptors, FileSource};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

const SAMPLE: &[u8] = b"/guest/sample";

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    e.descriptors = Descriptors::new(4);
    e.mount_read_only(b"/guest", [(b"sample".to_vec(), Arc::from(&b"abc"[..]))])
        .unwrap();
    e
}

#[test]
fn a_probe_needs_a_free_descriptor_and_releases_only_the_one_it_opened() {
    let mut e = fixture();
    let held = e
        .descriptors
        .open_regular(0, Arc::from(&b"held"[..]))
        .unwrap();
    assert_eq!(held, 3);
    assert!(e.descriptors.set_snapshot_position(held, 2));
    assert_eq!(access_path(&e, SAMPLE, 4).unwrap(), Ok(()));
    assert!(!can_open_read_only(&mut e, SAMPLE).unwrap());

    // Opening descriptor zero is successful when standard input is closed.
    assert!(e.descriptors.close(0));
    for _ in 0..2 {
        assert!(can_open_read_only(&mut e, SAMPLE).unwrap());
        assert!(e.descriptors.get(0).is_none());
        assert_eq!(e.descriptors.snapshot_position(held), Some(2));
        assert_eq!(e.descriptors.snapshot_remaining(held).unwrap(), b"ld");
    }
    assert_eq!(e.descriptors.open_null(0).unwrap(), 0);
    assert!(!can_open_read_only(&mut e, SAMPLE).unwrap());
    assert!(e.descriptors.close(held));
    assert!(can_open_read_only(&mut e, SAMPLE).unwrap());
    assert_eq!(e.descriptors.open_null(0).unwrap(), held);
}

#[test]
fn only_modeled_errno_becomes_false_and_probes_preserve_the_guest_abi() {
    let mut e = fixture();
    // Access alone does not read status. Opening it requires a process name.
    assert!(matches!(
        can_open_read_only(&mut e, b"/proc/self/status"),
        Err(Error::Scheduler(_))
    ));
    let thread = crate::tls::current_thread(&e).unwrap();
    let buf = e.alloc_data(8, 8).unwrap();
    e.write(buf, b"guest\0").unwrap();
    e.set_ret(thread).unwrap();
    e.uc.reg_write(crate::RegisterARM64::X1, buf).unwrap();
    e.dispatch_host_import("pthread_setname_np").unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    let registers = [0x1234_5678_90ab_cdef_u64, 71, 72, 73, 74, 75, 76, 77, 78];
    for (i, value) in registers.into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(i as u32), value).unwrap();
    }
    clocks::set_errno(&mut e, 79).unwrap();
    let check_abi = |e: &Engine| {
        assert_eq!(errno(e), 79);
        for (i, value) in registers.into_iter().enumerate() {
            assert_eq!(e.reg(i as u32).unwrap(), value);
        }
        assert!(e.descriptors.get(3).is_none());
    };

    for name in [SAMPLE, b"/dev/null", b"/dev/urandom", b"/proc/self/status"] {
        assert!(can_open_read_only(&mut e, name).unwrap());
        check_abi(&e);
    }
    for name in [
        b"".as_slice(),
        b"/guest/missing",
        b"/guest/sample/sub",
        &[b'x'; PATH_MAX],
    ] {
        assert!(!can_open_read_only(&mut e, name).unwrap());
        check_abi(&e);
    }
    for name in [
        b"/unmodeled/file".as_slice(),
        b"/guest",
        b"/proc/self/maps",
        b"/guest/sample\0suffix",
    ] {
        assert!(matches!(
            can_open_read_only(&mut e, name),
            Err(Error::UnsupportedImport(_))
        ));
        check_abi(&e);
    }
}

struct Lazy {
    reads: AtomicUsize,
    bytes: Arc<[u8]>,
}

impl FileSource for Lazy {
    fn read(&self) -> std::io::Result<Arc<[u8]>> {
        if self.reads.fetch_add(1, Ordering::Relaxed) == 0 {
            // Even ENOENT from an injected backing source is not a guest errno.
            return Err(std::io::Error::from_raw_os_error(2));
        }
        Ok(self.bytes.clone())
    }
}

#[test]
fn lazy_sources_are_read_on_each_open_and_backing_failures_are_not_absent_paths() {
    let mut e = fixture();
    let source = Arc::new(Lazy {
        reads: AtomicUsize::new(0),
        bytes: Arc::from(&b"lazy"[..]),
    });
    let file: Arc<dyn FileSource> = source.clone();
    e.mounts
        .install_lazy(b"/lazy", [(b"entry".to_vec(), file)])
        .unwrap();
    let path = b"/lazy/entry";
    assert_eq!(access_path(&e, path, 4).unwrap(), Ok(()));
    assert_eq!(source.reads.load(Ordering::Relaxed), 0);
    assert!(
        matches!(can_open_read_only(&mut e, path), Err(Error::Io(err)) if err.raw_os_error() == Some(2))
    );
    assert!(e.descriptors.get(3).is_none());
    assert!(can_open_read_only(&mut e, path).unwrap());
    assert_eq!(source.reads.load(Ordering::Relaxed), 2);
    assert_eq!(Arc::strong_count(&source.bytes), 1);

    // The libc path uses the same source and keeps its descriptor until close.
    let addr = e.alloc_data(path.len() as u64 + 1, 8).unwrap();
    e.write(addr, b"/lazy/entry\0").unwrap();
    let fd = wrapper(&mut e, "open", &[addr, 0]);
    assert_eq!(fd, 3);
    assert_eq!(source.reads.load(Ordering::Relaxed), 3);
    assert_eq!(
        e.descriptors.snapshot_remaining(fd as i32).unwrap(),
        b"lazy"
    );
    assert_eq!(Arc::strong_count(&source.bytes), 2);
    assert_eq!(wrapper(&mut e, "close", &[fd]), 0);
    assert_eq!(Arc::strong_count(&source.bytes), 1);
}
