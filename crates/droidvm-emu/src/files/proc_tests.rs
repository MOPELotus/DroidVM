// The virtual status file is read through the guest descriptor table.
use crate::{clocks, tls, Engine};

fn call(e: &mut Engine, name: &str, args: &[u64]) -> u64 {
    for (i, &arg) in args.iter().enumerate() {
        e.uc.reg_write(crate::reg_x(i as u32), arg).unwrap();
    }
    e.dispatch_host_import(name).unwrap();
    e.reg(0).unwrap()
}

fn configure(e: &mut Engine, buf: u64, name: &[u8], mask: u64) {
    let thread = tls::current_thread(e).unwrap();
    e.write(buf, name).unwrap();
    assert_eq!(call(e, "pthread_setname_np", &[thread, buf]), 0);
    e.write_u64(buf, mask).unwrap();
    assert_eq!(call(e, "pthread_sigmask", &[2, buf, 0]), 0);
}

fn fixture() -> (Engine, u64, u64) {
    let mut e = Engine::new().unwrap();
    let path = e.alloc_data(24, 8).unwrap();
    e.write(path, b"/proc/self/status\0").unwrap();
    let buf = e.alloc_data(128, 8).unwrap();
    configure(&mut e, buf, b"alpha\nb\\c\0", 0x4000_0000_0000_0002);
    (e, path, buf)
}

fn rest(e: &mut Engine, fd: u64, buf: u64, chunk: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    loop {
        let n = call(e, "read", &[fd, buf, chunk]);
        assert!(n <= chunk);
        if n == 0 {
            return bytes;
        }
        bytes.extend(e.read(buf, n as usize).unwrap());
        assert!(bytes.len() <= 64 * 1024, "status reader did not reach EOF");
    }
}

fn field<'a>(text: &'a str, label: &str) -> &'a str {
    let mut matches = text.lines().filter_map(|line| line.strip_prefix(label));
    let value = matches.next().unwrap();
    assert!(matches.next().is_none());
    value
}

#[test]
fn status_uses_the_guest_leader_name_ids_and_effective_blocked_mask() {
    let (mut e, path, buf) = fixture();
    let fd = call(&mut e, "open", &[path, 0]);
    assert_eq!(fd, 3);
    let text = String::from_utf8(rest(&mut e, fd, buf, 11)).unwrap();
    assert!(text.ends_with('\n'));
    assert_eq!(field(&text, "Name:\t"), r"alpha\nb\\c");
    assert_eq!(field(&text, "Pid:\t"), e.process_id.to_string());
    assert_eq!(field(&text, "Tgid:\t"), e.process_id.to_string());
    assert_eq!(field(&text, "Threads:\t"), "1");
    // pthread_sigmask also blocks bionic's timer signal.
    assert_eq!(field(&text, "SigBlk:\t"), "4000000080000002");
    assert_eq!(call(&mut e, "read", &[fd, buf, 128]), 0);
    assert_eq!(call(&mut e, "close", &[fd]), 0);
}

#[test]
fn separate_opens_have_independent_offsets_and_failed_reads_do_not_consume_data() {
    let (mut e, path, buf) = fixture();
    let a = call(&mut e, "open", &[path, 0]);
    let b = call(&mut e, "open", &[path, 0]);
    assert_eq!((a, b), (3, 4));
    assert_eq!(call(&mut e, "read", &[a, 0, 0]), 0);
    assert_eq!(call(&mut e, "read", &[a, buf, 7]), 7);
    let mut data = e.read(buf, 7).unwrap();
    assert_eq!(call(&mut e, "read", &[a, 0, 13]), u64::MAX);
    assert_eq!(
        e.read(clocks::errno_cell(&e).unwrap(), 4).unwrap(),
        14_u32.to_le_bytes()
    );
    data.extend(rest(&mut e, a, buf, 5));
    let other = rest(&mut e, b, buf, 127);
    assert!(!data.is_empty() && data == other);
    assert_eq!(call(&mut e, "close", &[a]), 0);
    configure(&mut e, buf, b"changed\0", 4);
    let next = call(&mut e, "open", &[path, 0]);
    assert_eq!(next, a);
    let text = String::from_utf8(rest(&mut e, next, buf, 29)).unwrap();
    assert_eq!(field(&text, "Name:\t"), "changed");
    assert_eq!(field(&text, "SigBlk:\t"), "0000000080000004");
    assert_eq!(call(&mut e, "read", &[b, buf, 1]), 0);
    for fd in [next, b] {
        assert_eq!(call(&mut e, "close", &[fd]), 0);
    }
}

#[test]
fn version_is_an_explicit_immutable_line_with_independent_open_cursors() {
    use super::{access_path, open_path};
    let (mut e, path, buf) = fixture();
    let name = b"/proc/version";
    assert!(open_path(&mut e, name, 0).is_err());
    assert!(access_path(&e, name, 4).is_err());
    for bad in ["", "first\nsecond", "line\r", "embedded\0nul"] {
        assert!(e.configure_proc_version(bad).is_err());
    }
    e.configure_proc_version("Linux version guest").unwrap();
    assert!(e.configure_proc_version("changed").is_err());
    assert!(e.declare_absent_paths([name.to_vec()]).is_err());
    assert_eq!(access_path(&e, name, 4).unwrap(), Ok(()));
    assert_eq!(access_path(&e, name, 2).unwrap(), Err(13));
    assert_eq!(open_path(&mut e, name, 1).unwrap(), Err(13));
    e.write(path, b"/proc/version\0").unwrap();
    let fd = call(&mut e, "open", &[path, 0]);
    assert_eq!(call(&mut e, "read", &[fd, buf, 6]), 6);
    let other = open_path(&mut e, name, 0).unwrap().unwrap();
    assert_eq!(e.descriptors.link_target(other), Some(name.as_slice()));
    assert_eq!(rest(&mut e, other as u64, buf, 3), b"Linux version guest\n");
    assert_eq!(rest(&mut e, fd, buf, 2), b"version guest\n");
    assert!(open_path(&mut e, b"/proc/version_extra", 0).is_err());
}

#[test]
fn version_can_be_explicitly_absent() {
    let mut e = Engine::new().unwrap();
    let name = b"/proc/version";
    e.declare_absent_paths([name.to_vec()]).unwrap();
    assert!(e.configure_proc_version("changed").is_err());
    assert_eq!(super::open_path(&mut e, name, 0).unwrap(), Err(2));
    assert_eq!(super::access_path(&e, name, 4).unwrap(), Err(2));
}

#[test]
fn cmdline_can_open_before_native_constructors_and_tracks_the_original_argument_bytes() {
    let mut e = Engine::new().unwrap();
    let path = e.alloc_data(32, 8).unwrap();
    let buf = e.alloc_data(128, 8).unwrap();
    e.write(path, b"/proc/self/cmdline\0").unwrap();
    assert!(matches!(
        super::open_path(&mut e, b"/proc/self/cmdline", 0),
        Err(crate::Error::Scheduler(_))
    ));
    let name = "org.example.long.process:worker";
    e.configure_process_name(name).unwrap();
    let fd = call(&mut e, "open", &[path, 0]);
    assert_eq!(fd, 3);
    assert_eq!(rest(&mut e, fd, buf, 7), format!("{name}\0").as_bytes());
    let link = e.alloc_data(32, 8).unwrap();
    e.write(link, b"/proc/self/fd/3\0").unwrap();
    let n = call(&mut e, "readlink", &[link, buf, 128]);
    assert_eq!(e.read(buf, n as usize).unwrap(), b"/proc/self/cmdline");
    assert_eq!(call(&mut e, "close", &[fd]), 0);

    let [count, argv, _] = e.process_arguments().unwrap();
    assert_eq!(count, 1);
    let start = e.read_u64(argv).unwrap();
    e.write_u64(argv, buf).unwrap();
    e.write(start, b"\xff\0").unwrap();
    let fd = call(&mut e, "open", &[path, 0]);
    let mut expected = format!("{name}\0").into_bytes();
    expected[..2].copy_from_slice(b"\xff\0");
    assert_eq!(rest(&mut e, fd, buf, 11), expected);
    assert_eq!(call(&mut e, "close", &[fd]), 0);
    e.write(start + name.len() as u64, b"x").unwrap();
    assert!(matches!(
        super::open_path(&mut e, b"/proc/self/cmdline", 0),
        Err(crate::Error::UnsupportedImport(_))
    ));
}
