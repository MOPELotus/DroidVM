//! Android 16 bionic `pthread_internal.cpp`, target SDK 34.
//! Newest record is the head. Keep allocation order separately so guest links
//! are never trusted as arbitrary addresses for host reads or writes.
use crate::{libc_memory, tls, Engine, Error};

#[derive(Default)]
pub(crate) struct List {
    records: Vec<u64>,
}

fn inconsistent() -> Error {
    Error::Scheduler("inconsistent guest pthread list".into())
}

impl List {
    fn head(&self) -> u64 {
        self.records.last().copied().unwrap_or(0)
    }
    fn links(&self, index: usize) -> (u64, u64) {
        let next = index.checked_sub(1).map_or(0, |i| self.records[i]);
        let prev = self.records.get(index + 1).copied().unwrap_or(0);
        (next, prev)
    }
}

fn validate_links(e: &Engine, index: usize) -> Result<(), Error> {
    let record = e.threads.records[index];
    if (e.read_u64(record)?, e.read_u64(record + 8)?) != e.threads.links(index) {
        return Err(inconsistent());
    }
    Ok(())
}

// Host imports and bootstrap run between guest instructions, without rotation.
pub(crate) fn add(e: &mut Engine, record: u64) -> Result<(), Error> {
    if record == 0 || record % 8 != 0 || e.threads.records.contains(&record) {
        return Err(inconsistent());
    }
    let old = e.threads.head();
    libc_memory::access(e, record, 16, true)?;
    if old != 0 {
        validate_links(e, e.threads.records.len() - 1)?;
        libc_memory::access(e, old + 8, 8, true)?;
    }
    e.threads
        .records
        .try_reserve(1)
        .map_err(|_| Error::Allocation("pthread list capacity".into()))?;
    e.write_u64(record, old)?;
    e.write_u64(record + 8, 0)?;
    if old != 0 {
        e.write_u64(old + 8, record)?;
    }
    e.threads.records.push(record);
    Ok(())
}

pub(crate) fn overlaps(e: &Engine, start: u64, size: u64) -> bool {
    e.threads
        .records
        .iter()
        .any(|&p| start < p + 824 && p < start + size)
}

pub(crate) fn remove(e: &mut Engine, record: u64) -> Result<(), Error> {
    let index = e
        .threads
        .records
        .iter()
        .position(|&p| p == record)
        .ok_or_else(inconsistent)?;
    let (next, prev) = e.threads.links(index);
    validate_links(e, index)?;
    if next != 0 {
        validate_links(e, index - 1)?;
        libc_memory::access(e, next + 8, 8, true)?;
    }
    if prev != 0 {
        validate_links(e, index + 1)?;
        libc_memory::access(e, prev, 8, true)?;
    }
    if next != 0 {
        e.write_u64(next + 8, prev)?;
    }
    if prev != 0 {
        e.write_u64(prev, next)?;
    }
    e.threads.records.remove(index);
    Ok(())
}

pub(crate) fn find(e: &Engine, handle: u64, caller: &str) -> Result<Option<u64>, Error> {
    if handle == 0 {
        return Ok(None);
    }
    if handle == tls::current_thread(e)? {
        return Ok(Some(handle));
    }
    for index in (0..e.threads.records.len()).rev() {
        let record = e.threads.records[index];
        if record == handle {
            return Ok(Some(record));
        }
        validate_links(e, index)?;
    }
    Err(Error::GuestAbort(format!(
        "invalid pthread_t {handle:#x} passed to {caller}"
    )))
}

pub(crate) fn gettid(e: &mut Engine) -> Result<(), Error> {
    let value = match find(e, e.reg(0)?, "pthread_gettid_np")? {
        Some(record) => u32::from_le_bytes(e.read(record + 16, 4)?.try_into().unwrap()),
        None => u32::MAX,
    };
    e.set_ret(u64::from(value))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RegisterARM64;

    fn query(e: &mut Engine, handle: u64) -> Result<u64, Error> {
        e.uc.reg_write(RegisterARM64::X0, handle)?;
        e.dispatch_host_import("pthread_gettid_np")?;
        e.reg(0)
    }

    #[test]
    fn main_and_children_use_native_links_and_distinct_handle_and_tid() {
        let mut e = Engine::new().unwrap();
        let main = tls::current_thread(&e).unwrap();
        assert_eq!(e.threads.head(), main);
        let stub = e.import_stub("pthread_gettid_np").unwrap();
        assert_eq!(e.host_imports[&stub], "pthread_gettid_np");
        let (a, _) = tls::install_test_context(&mut e, 2);
        add(&mut e, a).unwrap();
        let (b, _) = tls::install_test_context(&mut e, 3);
        add(&mut e, b).unwrap();
        assert_eq!(e.threads.head(), b);
        for (p, next, prev, tid) in [(b, a, 0, 3), (a, main, b, 2), (main, 0, a, 1)] {
            assert_eq!(e.read_u64(p).unwrap(), next);
            assert_eq!(e.read_u64(p + 8).unwrap(), prev);
            assert_eq!(query(&mut e, p).unwrap(), tid);
        }
        // Joined-later records remain listed after the kernel clears their TID.
        e.write_u32(a + 16, 0).unwrap();
        assert_eq!(query(&mut e, a).unwrap(), 0);
    }

    #[test]
    fn invalid_nonzero_handle_is_fatal_but_null_returns_minus_one_and_keeps_errno() {
        let mut e = Engine::new().unwrap();
        crate::clocks::set_errno(&mut e, 77).unwrap();
        let invalid = e.alloc_data(824, 8).unwrap();
        e.write_u32(invalid + 16, 1).unwrap();
        assert_eq!(query(&mut e, 0).unwrap(), 0xffff_ffff);
        for bad in [invalid, 1, u64::MAX] {
            assert!(matches!(query(&mut e, bad), Err(Error::GuestAbort(_))));
        }
        assert_eq!(
            e.read(tls::errno_address(&e).unwrap(), 4).unwrap(),
            77_u32.to_le_bytes()
        );
    }

    #[test]
    fn damaged_links_cannot_redirect_publication_or_cause_unbounded_traversal() {
        let mut e = Engine::new().unwrap();
        let main = e.threads.head();
        let other = e.alloc_data(824, 8).unwrap();
        e.write(other, &[0xaa; 16]).unwrap();
        assert!(add(&mut e, main).is_err());
        e.write_u64(main, main).unwrap();
        assert!(matches!(query(&mut e, other), Err(Error::Scheduler(_))));
        assert!(matches!(add(&mut e, other), Err(Error::Scheduler(_))));
        assert_eq!(e.read(other, 16).unwrap(), [0xaa; 16]);
        assert_eq!(e.threads.head(), main);
        assert_eq!(query(&mut e, main).unwrap(), 1);
    }
}
