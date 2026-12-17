use super::{Abi, Engine, Error};
use droidvm_fs::Descriptors;

// Slot numbers survive removal of earlier entries, unlike ordinal indices.
fn batch(table: &Descriptors, mut next: u64, count: usize) -> Result<(Vec<u8>, u64), u32> {
    let mut bytes = Vec::new();
    for name in table.fd_names() {
        let slot = name.parse::<u64>().expect("decimal descriptor number");
        if slot < next {
            continue;
        }
        let len = (19 + name.len() + 1).next_multiple_of(8);
        if len > count - bytes.len() {
            if bytes.is_empty() {
                return Err(22);
            }
            break;
        }
        next = slot + 1;
        let start = bytes.len();
        bytes.extend_from_slice(&next.to_le_bytes()); // stable nonzero inode
        bytes.extend_from_slice(&next.to_le_bytes()); // d_off
        bytes.extend_from_slice(&(len as u16).to_le_bytes());
        bytes.push(10); // DT_LNK
        bytes.extend_from_slice(name.as_bytes());
        bytes.resize(start + len, 0);
    }
    Ok((bytes, next))
}

pub(super) fn call(e: &mut Engine, base: u32, abi: Abi) -> Result<(), Error> {
    let fd = e.reg(base)? as i32;
    let buffer = e.reg(base + 1)?;
    let count = e.reg(base + 2)? as u32;
    let Some(position) = e.descriptors.directory_position(fd) else {
        let errno = if e.descriptors.get(fd).is_some() {
            20
        } else {
            9
        };
        return abi.failure(e, errno);
    };
    let (bytes, next) = match batch(&e.descriptors, position, count as usize) {
        Ok(result) => result,
        Err(errno) => return abi.failure(e, errno),
    };
    if bytes.is_empty() {
        return e.set_ret(0);
    }
    let size = bytes.len() as u64;
    if let Err(err) = crate::libc_memory::access(e, buffer, size, true)
        .and_then(|()| crate::libc_memory::write(e, buffer, &bytes))
    {
        if crate::files::memory_fault(&err) {
            return abi.failure(e, 14);
        }
        return Err(err);
    }
    e.descriptors.set_directory_position(fd, next);
    e.set_ret(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke(e: &mut Engine, args: [u64; 4]) -> u64 {
        for (i, value) in args.into_iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32), value).unwrap();
        }
        super::super::call(e, "syscall").unwrap();
        e.reg(0).unwrap()
    }

    fn record(data: &[u8], fd: u64) {
        let name = format!("{fd}\0");
        let len = (19 + name.len()).next_multiple_of(8);
        assert_eq!(&data[..8], &(fd + 1).to_le_bytes());
        assert_eq!(&data[8..16], &(fd + 1).to_le_bytes());
        assert_eq!(&data[16..18], &(len as u16).to_le_bytes());
        assert_eq!(data[18], 10);
        assert_eq!(&data[19..19 + name.len()], name.as_bytes());
        assert!(data[19 + name.len()..len].iter().all(|&b| b == 0));
    }

    #[test]
    fn empty_table_and_record_alignment() {
        let mut table = Descriptors::new(10001);
        for fd in 0..3 {
            assert!(table.close(fd));
        }
        assert_eq!(batch(&table, 0, 64), Ok((vec![], 0)));
        table.open_null(0).unwrap();
        table.duplicate_to(0, 10000, false).unwrap();
        assert_eq!(batch(&table, 1, 31), Err(22));
        let (bytes, _) = batch(&table, 1, 32).unwrap();
        assert_eq!(bytes.len(), 32);
        record(&bytes, 10000);
    }

    #[test]
    fn live_slots_and_shared_seek_cookies() {
        let mut e = Engine::new().unwrap();
        let p = e.alloc_data(128, 8).unwrap();
        e.write(p, &[0xaa; 128]).unwrap();
        assert_eq!(e.descriptors.open_fd_directory(0).unwrap(), 3);
        assert_eq!(invoke(&mut e, [61, 3, p, 47]), 24);
        let data = e.read(p, 48).unwrap();
        record(&data, 0);
        assert_eq!(&data[24..], &[0xaa; 24]);
        assert!(e.descriptors.close(0));
        assert!(e.descriptors.close(2));
        e.descriptors.duplicate_to(3, 12, false).unwrap();
        assert_eq!(invoke(&mut e, [61, 12, p, 128]), 72);
        let data = e.read(p, 72).unwrap();
        record(&data, 1);
        record(&data[24..], 3);
        record(&data[48..], 12);
        assert_eq!(invoke(&mut e, [61, 3, p, 128]), 0);
        assert_eq!(invoke(&mut e, [62, 3, 4, 0]), 4);
        assert_eq!(invoke(&mut e, [61, 3, p, 128]), 24);
        record(&e.read(p, 24).unwrap(), 12);
        assert_eq!(invoke(&mut e, [62, 3, 0, 0]), 0);
        assert_eq!(invoke(&mut e, [61, 3, p, 24]), 24);
        record(&e.read(p, 24).unwrap(), 1);
    }

    #[test]
    fn errors_preserve_position() {
        let mut e = Engine::new().unwrap();
        let p = e.alloc_data(48, 8).unwrap();
        e.descriptors.open_fd_directory(0).unwrap();
        for (fd, ptr, count, errno) in [
            (0, p, 48, 20u32),
            (99, p, 48, 9),
            (3, p, 23, 22),
            (3, 0, 48, 14),
        ] {
            assert_eq!(invoke(&mut e, [61, fd, ptr, count]), u64::MAX);
            let cell = crate::clocks::errno_cell(&e).unwrap();
            assert_eq!(e.read(cell, 4).unwrap(), errno.to_le_bytes());
        }
        assert_eq!(invoke(&mut e, [61, 3, p, 48]), 48);
        record(&e.read(p, 24).unwrap(), 0);
    }
}
