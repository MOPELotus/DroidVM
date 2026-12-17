use super::test_support::{errno, raw, wrapper};
use crate::{Engine, Error};
use std::sync::Arc;

fn path(e: &mut Engine, name: &[u8]) -> u64 {
    let address = e.alloc_data(name.len() as u64 + 1, 8).unwrap();
    e.write(address, name).unwrap();
    e.write(address + name.len() as u64, &[0]).unwrap();
    address
}

fn fixture() -> Engine {
    let mut e = Engine::new().unwrap();
    e.mount_read_only(
        b"/data/test",
        [(b"sample".to_vec(), Arc::from(&b"abcde"[..]))],
    )
    .unwrap();
    e
}

#[test]
fn openat_reads_only_installed_data_with_independent_positions() {
    let mut e = fixture();
    let name = path(&mut e, b"/data//test/./sample");
    let out = e.alloc_data(8, 8).unwrap();
    let fd = raw(&mut e, 56, [999, name, 0x80000, 0]);
    assert_eq!(fd, 3);
    let second = wrapper(&mut e, "open64", &[name, 0]);
    assert_eq!(second, 4);
    assert_eq!(raw(&mut e, 62, [fd, (-2_i64) as u64, 2]), 3);
    assert_eq!(raw(&mut e, 63, [fd, out, 4]), 2);
    assert_eq!(wrapper(&mut e, "read", &[second, out + 2, 3]), 3);
    assert_eq!(e.read(out, 5).unwrap(), b"deabc");
    for flag in [1, 2, 0x200] {
        assert_eq!(wrapper(&mut e, "open", &[name, flag]), u64::MAX);
        assert_eq!(errno(&e), 13);
    }
    assert_eq!(wrapper(&mut e, "open", &[name, 0]), 5);
}

#[test]
fn distinguish_missing_files_from_unknown_or_unmodeled_namespaces() {
    let mut e = fixture();
    for (name, error) in [
        (b"/data/test/missing".as_slice(), 2),
        (b"/data/test/sample/", 20),
        (b"/data/test/sample/child", 20),
    ] {
        let address = path(&mut e, name);
        assert_eq!(raw(&mut e, 56, [999, address, 0]) as i64, -error);
    }
    for name in [
        b"/etc/passwd".as_slice(),
        b"/data/test/../other",
        b"/data/testing/sample",
    ] {
        let address = path(&mut e, name);
        e.uc.reg_write(crate::reg_x(0), address).unwrap();
        let expected = format!(
            "open unmodeled guest path: {}",
            String::from_utf8_lossy(name)
        );
        assert!(
            matches!(super::call(&mut e,"open"),Err(Error::UnsupportedImport(reason)) if reason==expected)
        );
    }
}

#[test]
fn directory_installation_is_atomic_and_cannot_shadow_device_paths() {
    let mut e = fixture();
    for root in [
        b"/".as_slice(),
        b"/data",
        b"/data/test",
        b"/data/test/child",
        b"/dev",
        b"/proc/self",
        b"/sys",
        b"relative",
        b"/other/../x",
        b"/bad\0",
    ] {
        assert!(e.mount_read_only(root, []).is_err());
    }
    for bad in [b"a".as_slice(), b".", b"..", b"x/y", b"x\0", b""] {
        assert!(e
            .mount_read_only(
                b"/other",
                [
                    (b"a".to_vec(), Arc::from([])),
                    (bad.to_vec(), Arc::from([]))
                ]
            )
            .is_err());
    }
    e.mount_read_only(b"/other", [(vec![0xff], Arc::from([]))])
        .unwrap();
    let name = path(&mut e, b"/other/\xff");
    assert_eq!(wrapper(&mut e, "open", &[name, 0]), 3);
}
