//! LP64 readv/writev, following android16-6.12 `lib/iov_iter.c` and `fs/read_write.c`.
use super::{
    libc_memory, memory_fault, read_abi, user_range, write_abi, Abi, Engine, Error, Target,
    MAX_RW_COUNT,
};

pub(super) fn transfer(
    engine: &mut Engine,
    fd: i32,
    table: u64,
    count: u32,
    write: bool,
    abi: Abi,
) -> Result<(), Error> {
    let Some(desc) = engine.descriptors.get(fd) else {
        return abi.failure(engine, 9);
    };
    if !(if write {
        desc.writable()
    } else {
        desc.readable()
    }) {
        return abi.failure(engine, 9);
    }
    if count == 0 {
        return engine.set_ret(0);
    }
    if count > 1024 {
        return abi.failure(engine, 22);
    }
    if !user_range(table, u64::from(count) * 16) {
        return abi.failure(engine, 14);
    }
    // Copy the entire table before checking data ranges or moving bytes.
    // An earlier destination can overlap a later descriptor.
    let mut vectors = Vec::with_capacity(count as usize);
    for i in 0..u64::from(count) {
        let entry = match libc_memory::read(engine, table + i * 16, 16) {
            Ok(bytes) => bytes,
            Err(error) if memory_fault(&error) => return abi.failure(engine, 14),
            Err(error) => return Err(error),
        };
        let address = u64::from_le_bytes(entry[..8].try_into().unwrap());
        let length = u64::from_le_bytes(entry[8..].try_into().unwrap());
        if length > i64::MAX as u64 {
            return abi.failure(engine, 22);
        }
        vectors.push((address, length));
    }
    let mut total = 0;
    for (address, length) in &mut vectors {
        // Only the single-buffer import_ubuf path caps before access_ok.
        let capped = (*length).min(MAX_RW_COUNT - total);
        if !user_range(*address, if count == 1 { capped } else { *length }) {
            return abi.failure(engine, 14);
        }
        *length = capped;
        total += capped;
    }
    if desc.target == Target::Null || total == 0 {
        return engine.set_ret(if write { total } else { 0 });
    }
    let start = engine.descriptors.snapshot_position(fd).unwrap_or(0);
    if total > i64::MAX as u64 - start {
        return abi.failure(engine, 22);
    }
    let over_budget = if write {
        total > super::MAX_TRANSFER
    } else {
        super::exceeds_read_budget(engine, fd, start, total)
    };
    if over_budget {
        return Err(Error::Allocation(
            "guest vector I/O host byte budget exceeded".into(),
        ));
    }
    let mut completed = 0;
    for (address, length) in vectors {
        if length == 0 {
            continue;
        }
        // A later fault becomes a short transfer. Defer libc errno conversion
        // until it is known that no data was transferred.
        if write {
            write_abi(engine, fd, address, length, Abi::Raw)?;
        } else {
            read_abi(engine, fd, address, length, Abi::Raw)?;
        }
        let result = engine.reg(0)? as i64;
        if result < 0 {
            if completed == 0 {
                return abi.failure(engine, (-result) as u32);
            }
            break;
        }
        completed += result as u64;
        if result as u64 != length {
            break;
        }
    }
    engine.set_ret(completed)
}
