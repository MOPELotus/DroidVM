//! Bionic `pthread_setname_np.cpp` (both APIs), Android 16.
//! Each guest task has a Linux comm, copied by value at clone. For other
//! threads we model the bytes of /proc/self/task/<tid>/comm in memory.
//! This does not yet allocate procfs FDs or emulate their resource errors.
use crate::{libc_memory, thread_list, tls, Engine, Error};
use std::collections::HashMap;
use unicorn_engine::uc_error;

const COMM_LEN: usize = 16;
const ENOENT: u64 = 2;
const EFAULT: u64 = 14;
const ERANGE: u64 = 34;
type Comm = [u8; COMM_LEN];

#[derive(Default)]
pub(crate) struct Store {
    // An absent entry means initial comm is not yet known. A known empty
    // name is a real, all-zero entry. Do not substitute the emulator's host name.
    names: HashMap<u32, Comm>,
}

impl Store {
    // AndroidRuntime::setArgv0(…, true) passes the last 15 bytes, leaving
    // room for the trailing NUL. A later pthread_setname_np takes precedence.
    pub(crate) fn initialize_process(&mut self, leader: u32, name: &[u8]) {
        let suffix = &name[name.len().saturating_sub(COMM_LEN - 1)..];
        let mut comm = [0; COMM_LEN];
        comm[..suffix.len()].copy_from_slice(suffix);
        self.names.entry(leader).or_insert(comm);
    }

    // ART libartbase/base/utils.cc SetThreadName inspects the full name
    // before choosing which end of the encoded byte string to keep.
    pub(crate) fn set_art_name(&mut self, tid: u32, units: &[u16]) {
        let bytes = crate::strings::encode_art_utf8(units);
        let len = bytes.len().min(COMM_LEN - 1);
        let start = if bytes.contains(&b'.') && !bytes.contains(&b'@') {
            bytes.len() - len
        } else {
            0
        };
        let mut comm = [0; COMM_LEN];
        comm[..len].copy_from_slice(&bytes[start..start + len]);
        self.names.insert(tid, comm);
    }

    pub(crate) fn bytes(&self, tid: u32) -> Option<&[u8]> {
        let comm = self.names.get(&tid)?;
        Some(&comm[..comm.iter().position(|&b| b == 0)?])
    }
    pub(crate) fn inherit(&mut self, parent: u32, child: u32) {
        if let Some(name) = self.names.get(&parent).copied() {
            self.names.insert(child, name);
        } else {
            self.remove(child);
        }
    }

    pub(crate) fn remove(&mut self, tid: u32) {
        self.names.remove(&tid);
    }
}

pub(crate) fn supports(name: &str) -> bool {
    matches!(name, "pthread_setname_np" | "pthread_getname_np" | "prctl")
}

// Linux include/uapi/linux/prctl.h.
const PR_SET_NAME: u64 = 15;
const PR_GET_NAME: u64 = 16;
const EINVAL: u64 = 22;

// Bionic prctl.cpp passes through to the kernel for these two operations, so
// the result is the kernel's errno convention in W0 rather than a libc errno.
fn prctl(e: &mut Engine) -> Result<(), Error> {
    let op = e.reg(0)?;
    let buffer = e.reg(1)?;
    match op {
        PR_SET_NAME => {
            // The kernel copies at most 16 bytes and always NUL-terminates.
            let len = libc_memory::length(e, buffer)?.min(COMM_LEN as u64 - 1);
            let mut comm = [0; COMM_LEN];
            comm[..len as usize].copy_from_slice(&e.read(buffer, len as usize)?);
            e.thread_names.names.insert(e.current_tid, comm);
            e.set_ret(0)
        }
        PR_GET_NAME => {
            let Some(comm) = e.thread_names.names.get(&e.current_tid).copied() else {
                return Err(Error::Scheduler(format!(
                    "initial guest task name unavailable for TID {}",
                    e.current_tid
                )));
            };
            // PR_GET_NAME always copies the whole 16-byte field, NUL padded.
            match e.write(buffer, &comm) {
                Ok(()) => e.set_ret(0),
                Err(Error::Unicorn(uc_error::WRITE_UNMAPPED | uc_error::WRITE_PROT)) => {
                    e.set_ret(EFAULT)
                }
                Err(error) => Err(error),
            }
        }
        // Any other operation is outside this model. Returning EINVAL keeps the
        // guest's own fallback paths reachable without claiming kernel support.
        _ => e.set_ret(EINVAL),
    }
}

fn target(e: &Engine, handle: u64, caller: &str) -> Result<Option<(u32, bool)>, Error> {
    if handle == tls::current_thread(e)? {
        // The prctl path addresses the calling task directly.
        return Ok(Some((e.current_tid, true)));
    }
    let Some(record) = thread_list::find(e, handle, caller)? else {
        return Ok(None);
    };
    // A joinable thread may still have a valid record after CLONE_CHILD_CLEARTID.
    // Its task directory has already disappeared.
    let tid = u32::from_le_bytes(e.read(record + 16, 4)?.try_into().unwrap());
    Ok((tid != 0).then_some((tid, false)))
}

fn set(e: &mut Engine, handle: u64, src: u64) -> Result<(), Error> {
    // Bionic calls strlen first, including for an invalid pthread_t.
    let len = libc_memory::length(e, src)?;
    if len >= COMM_LEN as u64 {
        return e.set_ret(ERANGE);
    }
    let Some((tid, _)) = target(e, handle, "pthread_setname_np")? else {
        return e.set_ret(ENOENT);
    };
    let mut comm = [0; COMM_LEN];
    comm[..len as usize].copy_from_slice(&e.read(src, len as usize)?);
    e.thread_names.names.insert(tid, comm);
    e.set_ret(0)
}

fn get(e: &mut Engine, handle: u64, dst: u64) -> Result<(), Error> {
    if e.reg(2)? < COMM_LEN as u64 {
        return e.set_ret(ERANGE);
    }
    let Some((tid, own)) = target(e, handle, "pthread_getname_np")? else {
        return e.set_ret(ENOENT);
    };
    let comm = e.thread_names.names.get(&tid).copied().ok_or_else(|| {
        Error::Scheduler(format!("initial guest task name unavailable for TID {tid}"))
    })?;
    let n = if own {
        // Linux PR_GET_NAME always copies the entire 16-byte field.
        COMM_LEN
    } else {
        // procfs appends one newline. Bionic replaces only this extra byte
        // with NUL, even when the task name itself ends with a newline.
        comm.iter().position(|&byte| byte == 0).unwrap() + 1
    };
    if dst.checked_add(n as u64).is_none() {
        return e.set_ret(EFAULT);
    }
    match e.write(dst, &comm[..n]) {
        Ok(()) => e.set_ret(0),
        Err(Error::Unicorn(uc_error::WRITE_UNMAPPED | uc_error::WRITE_PROT)) => e.set_ret(EFAULT),
        Err(error) => Err(error),
    }
}

pub(crate) fn call(e: &mut Engine, name: &str) -> Result<(), Error> {
    // Both wrappers use ErrnoRestorer. Return error numbers in W0 only.
    let handle = e.reg(0)?;
    let buffer = e.reg(1)?;
    match name {
        "pthread_setname_np" => set(e, handle, buffer),
        "pthread_getname_np" => get(e, handle, buffer),
        "prctl" => prctl(e),
        _ => Err(Error::UnsupportedImport(name.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const SET: &str = "pthread_setname_np";
    const GET: &str = "pthread_getname_np";

    #[test]
    fn art_name_uses_the_full_name_to_select_prefix_or_suffix() {
        let mut store = Store::default();
        store.initialize_process(7, b"initial");
        for (name, expected) in [
            ("123456789abcdefXYZ", "123456789abcdef"),
            ("123456789abcdef.abcdefghijklmno", "abcdefghijklmno"),
            ("123456789abcdef.xyz@", "123456789abcdef"),
            ("a.b", "a.b"),
            ("", ""),
        ] {
            store.set_art_name(7, &name.encode_utf16().collect::<Vec<_>>());
            let mut padded = [0; COMM_LEN];
            padded[..expected.len()].copy_from_slice(expected.as_bytes());
            assert_eq!(store.names[&7], padded, "{name:?}");
        }
    }

    #[test]
    fn art_name_truncates_encoded_bytes_even_inside_a_surrogate_pair_encoding() {
        let mut store = Store::default();
        store.set_art_name(7, &[0, 0xd83d, 0xde00, 0xd800]);
        assert_eq!(
            store.bytes(7).unwrap(),
            b"\xc0\x80\xf0\x9f\x98\x80\xed\xa0\x80"
        );
        store.set_art_name(7, &"123456789abcde😀".encode_utf16().collect::<Vec<_>>());
        assert_eq!(store.bytes(7).unwrap(), b"123456789abcde\xf0");
        store.set_art_name(7, &".😀123456789abcd".encode_utf16().collect::<Vec<_>>());
        assert_eq!(store.bytes(7).unwrap(), b"\x98\x80123456789abcd");
    }

    #[test]
    fn prctl_get_and_set_name_share_the_task_comm_field() {
        let mut e = Engine::new().unwrap();
        e.thread_names
            .initialize_process(e.current_tid, b"example.app:worker");
        let buffer = e.alloc_data(16, 8).unwrap();
        // PR_GET_NAME copies the whole 16-byte field.
        assert_eq!(
            invoke(&mut e, "prctl", [PR_GET_NAME, buffer, 0]).unwrap(),
            0
        );
        let mut expected = [0; COMM_LEN];
        // initialize_process keeps the last 15 bytes of the argv[0] name.
        expected[..15].copy_from_slice(b"mple.app:worker");
        assert_eq!(e.read(buffer, COMM_LEN).unwrap(), expected);

        // PR_SET_NAME truncates to 15 bytes and NUL-terminates.
        let long = e.alloc_data(32, 8).unwrap();
        e.write(long, b"0123456789abcdefghij\0").unwrap();
        assert_eq!(invoke(&mut e, "prctl", [PR_SET_NAME, long, 0]).unwrap(), 0);
        assert_eq!(
            invoke(&mut e, "prctl", [PR_GET_NAME, buffer, 0]).unwrap(),
            0
        );
        assert_eq!(&e.read(buffer, COMM_LEN).unwrap()[..15], b"0123456789abcde");
        assert_eq!(e.read(buffer, COMM_LEN).unwrap()[15], 0);
    }

    #[test]
    fn unsupported_prctl_operations_report_einval_without_claiming_support() {
        let mut e = Engine::new().unwrap();
        e.thread_names.initialize_process(e.current_tid, b"main");
        let buffer = e.alloc_data(16, 8).unwrap();
        // PR_SET_NAME (15) and PR_GET_NAME (16) are adjacent, so 14 and 17 bracket them.
        for op in [PR_SET_NAME - 1, PR_GET_NAME + 1, 0, u64::MAX] {
            assert_eq!(invoke(&mut e, "prctl", [op, buffer, 0]).unwrap(), EINVAL);
        }
    }

    #[test]
    fn prctl_get_name_reports_a_write_fault_instead_of_failing_the_guest() {
        let mut e = Engine::new().unwrap();
        e.thread_names.initialize_process(e.current_tid, b"main");
        // An unmapped destination must produce EFAULT, not a host error.
        assert_eq!(
            invoke(&mut e, "prctl", [PR_GET_NAME, 0x10, 0]).unwrap(),
            EFAULT
        );
    }

    fn invoke(e: &mut Engine, name: &str, args: [u64; 3]) -> Result<u64, Error> {
        for (index, value) in args.into_iter().enumerate() {
            e.uc.reg_write(crate::reg_x(index as u32), value)?;
        }
        call(e, name)?;
        e.reg(0)
    }

    #[test]
    fn own_name_is_raw_bytes_with_full_padding_and_preserves_errno() {
        let mut e = Engine::new().unwrap();
        let me = tls::current_thread(&e).unwrap();
        let buf = e.alloc_data(32, 8).unwrap();
        crate::clocks::set_errno(&mut e, 71).unwrap();
        assert!(matches!(
            invoke(&mut e, GET, [me, buf, 16]),
            Err(Error::Scheduler(_))
        ));
        e.write(buf, b"\xff\xc0a\0ignored").unwrap();
        assert_eq!(invoke(&mut e, SET, [me, buf, 0]).unwrap(), 0);
        e.write(buf, &[0xbb; 32]).unwrap();
        assert_eq!(invoke(&mut e, GET, [me, buf, 32]).unwrap(), 0);
        assert_eq!(e.read(buf, 3).unwrap(), [0xff, 0xc0, b'a']);
        assert_eq!(e.read(buf + 3, 13).unwrap(), [0; 13]);
        assert_eq!(e.read(buf + 16, 16).unwrap(), [0xbb; 16]);
        for dst in [0, u64::MAX] {
            assert_eq!(invoke(&mut e, GET, [me, dst, 16]).unwrap(), EFAULT);
        }
        let readonly = e.read_u64(crate::TLS_BASE).unwrap();
        assert_eq!(invoke(&mut e, GET, [me, readonly, 16]).unwrap(), EFAULT);
        assert_eq!(
            e.read(tls::errno_address(&e).unwrap(), 4).unwrap(),
            71_u32.to_le_bytes()
        );
    }

    #[test]
    fn length_checks_precede_handle_validation_and_failed_set_keeps_name() {
        let mut e = Engine::new().unwrap();
        let me = tls::current_thread(&e).unwrap();
        let buf = e.alloc_data(32, 8).unwrap();
        e.write(buf, b"123456789abcdef\0").unwrap();
        assert_eq!(invoke(&mut e, SET, [me, buf, 0]).unwrap(), 0);
        e.write(buf, b"123456789abcdefg\0").unwrap();
        for handle in [me, 0, u64::MAX] {
            assert_eq!(invoke(&mut e, SET, [handle, buf, 0]).unwrap(), ERANGE);
            assert_eq!(invoke(&mut e, GET, [handle, 0, 15]).unwrap(), ERANGE);
        }
        assert_eq!(invoke(&mut e, GET, [me, buf, 16]).unwrap(), 0);
        assert_eq!(e.read(buf, 16).unwrap(), b"123456789abcdef\0");
        for name in [GET, SET] {
            assert_eq!(invoke(&mut e, name, [0, buf, 16]).unwrap(), ENOENT);
            assert!(matches!(
                invoke(&mut e, name, [1, buf, 16]),
                Err(Error::GuestAbort(_))
            ));
        }
        assert!(matches!(
            invoke(&mut e, SET, [me, 0, 0]),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }

    #[test]
    fn clone_copies_name_by_value_peer_get_replaces_only_procfs_newline() {
        let mut e = Engine::new().unwrap();
        let parent = tls::current_thread(&e).unwrap();
        let buf = e.alloc_data(32, 8).unwrap();
        e.write(buf, b"parent\0").unwrap();
        invoke(&mut e, SET, [parent, buf, 0]).unwrap();
        e.thread_names.inherit(1, 2);
        let (child, _) = tls::install_test_context(&mut e, 2);
        thread_list::add(&mut e, child).unwrap();
        e.write(buf, b"renamed\n\0").unwrap();
        assert_eq!(invoke(&mut e, SET, [parent, buf, 0]).unwrap(), 0);
        e.write(buf, &[0xcc; 32]).unwrap();
        assert_eq!(invoke(&mut e, GET, [parent, buf, 16]).unwrap(), 0);
        assert_eq!(e.read(buf, 10).unwrap(), b"renamed\n\0\xcc");
        assert_eq!(invoke(&mut e, GET, [child, buf, 16]).unwrap(), 0);
        assert_eq!(e.read(buf, 7).unwrap(), b"parent\0");
        assert_eq!(invoke(&mut e, SET, [child, buf + 6, 0]).unwrap(), 0);
        assert_eq!(invoke(&mut e, GET, [child, buf, 16]).unwrap(), 0);
        assert_eq!(e.read(buf, 16).unwrap(), [0; 16]);
        e.write_u32(parent + 16, 0).unwrap();
        e.thread_names.remove(1);
        assert_eq!(invoke(&mut e, GET, [parent, buf, 16]).unwrap(), ENOENT);
        assert_eq!(invoke(&mut e, SET, [parent, buf, 0]).unwrap(), ENOENT);
        e.thread_names.inherit(1, 2);
        assert!(matches!(
            invoke(&mut e, GET, [child, buf, 16]),
            Err(Error::Scheduler(_))
        ));
    }
}
