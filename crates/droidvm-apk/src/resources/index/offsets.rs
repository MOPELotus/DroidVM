//! Android 16 ResourceTypes.h:1478–1566. All returned offsets are in bytes.
use super::{invalid, word, ApkError, Chunk};

pub(super) fn read(c: &Chunk<'_>, slots: usize) -> Result<Vec<(usize, usize)>, ApkError> {
    let count = word(c.data, 12)? as usize;
    let start = word(c.data, 16)? as usize;
    let flags = c.data[9];
    let width = match flags {
        0 | 1 => 4,
        2 => 2,
        _ => return Err(invalid("类型索引标志无效")),
    };
    if count > slots || (flags != 1 && count != slots) {
        return Err(invalid("类型索引长度不一致"));
    }
    let end = c.header + width * count;
    if start != end.next_multiple_of(4)
        || start > c.data.len()
        || c.data[end..start].iter().any(|&b| b != 0)
    {
        return Err(invalid("条目起点或对齐填充错误"));
    }
    let mut entries = Vec::with_capacity(count);
    for (i, chunk) in c.data[c.header..end].chunks_exact(width).enumerate() {
        let low = usize::from(u16::from_le_bytes([chunk[0], chunk[1]]));
        let pair = match flags {
            1 => {
                if low >= slots || entries.last().is_some_and(|&(id, _)| id >= low) {
                    return Err(invalid("稀疏索引越界或未严格递增"));
                }
                (
                    low,
                    usize::from(u16::from_le_bytes([chunk[2], chunk[3]])) * 4,
                )
            }
            2 if low == 0xffff => continue,
            2 => (i, low * 4),
            _ => {
                let offset = word(chunk, 0)?;
                if offset == u32::MAX {
                    continue;
                }
                (i, offset as usize)
            }
        };
        entries.push(pair);
    }
    Ok(entries)
}
