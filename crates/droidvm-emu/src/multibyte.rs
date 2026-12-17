// Android 16 bionic mbrtoc32.cpp, wchar.cpp, private/bionic_mbstate.h,
// and the OpenBSD mbtowc.c / mbrlen.c wrappers in libc. The first four
// bytes of an LP64 mbstate_t hold the sequence. The rest are reserved.
mod encode;
use crate::{clocks, Engine, Error};
use std::collections::HashMap;

const EILSEQ: u32 = 84;
const EINVAL: u32 = 22;
const INCOMPLETE: u64 = u64::MAX - 1;

#[derive(Default)]
pub(crate) struct Store(HashMap<String, u64>);

pub(crate) fn supports(name: &str) -> bool {
    matches!(
        name,
        "mbtowc"
            | "mbrtowc"
            | "mbrtoc32"
            | "mbrlen"
            | "mbsinit"
            | "wctomb"
            | "wcrtomb"
            | "c32rtomb"
    )
}

// A null state selects one process-local static object per wrapper.
fn state(e: &mut Engine, name: &str, pointer: u64) -> Result<u64, Error> {
    if pointer != 0 {
        return Ok(pointer);
    }
    if let Some(&addr) = e.multibyte.0.get(name) {
        return Ok(addr);
    }
    let addr = e.alloc_data(8, 4)?;
    e.write_u64(addr, 0)?;
    e.multibyte.0.insert(name.into(), addr);
    Ok(addr)
}

fn illegal(e: &mut Engine, object: u64, errno: u32, narrow: bool) -> Result<(), Error> {
    clocks::set_errno(e, errno)?;
    e.write_u32(object, 0)?;
    e.set_ret(if narrow {
        u64::from(u32::MAX)
    } else {
        u64::MAX
    })
}

fn incomplete(e: &mut Engine, narrow: bool) -> Result<(), Error> {
    // mbtowc converts the incomplete result to EILSEQ but does not reset
    // the private prefix. A subsequent call can supply the remaining bytes.
    if narrow {
        clocks::set_errno(e, EILSEQ)?;
        e.set_ret(u64::from(u32::MAX))
    } else {
        e.set_ret(INCOMPLETE)
    }
}

fn byte(e: &Engine, source: u64, index: usize) -> Result<u8, Error> {
    if source == 0 {
        return Ok(0);
    }
    let ptr = source
        .checked_add(index as u64)
        .ok_or_else(|| Error::Allocation("multibyte input address overflow".into()))?;
    Ok(e.read(ptr, 1)?[0])
}

fn decode(
    e: &mut Engine,
    mut out: u64,
    src: u64,
    mut n: u64,
    object: u64,
    narrow: bool,
) -> Result<(), Error> {
    let mut prefix: [u8; 4] = e.read(object, 4)?.try_into().unwrap();
    if prefix[3] != 0 {
        return illegal(e, object, EINVAL, narrow);
    }
    if src == 0 {
        out = 0;
        n = 1;
    }
    if n == 0 {
        return incomplete(e, narrow);
    }
    let stored = prefix.iter().rposition(|&b| b != 0).map_or(0, |i| i + 1);
    let first = if stored == 0 {
        byte(e, src, 0)?
    } else {
        prefix[0]
    };
    if stored == 0 && first < 128 {
        if out != 0 {
            e.write_u32(out, u32::from(first))?;
        }
        return e.set_ret(u64::from(first != 0));
    }
    // Delay checking overlong encodings, surrogate code points and the
    // Unicode upper bound until the last continuation byte has arrived.
    let (total, mask, min) = match first {
        0xc0..=0xdf => (2, 0x1f, 0x80),
        0xe0..=0xef => (3, 0xf, 0x800),
        0xf0..=0xf7 => (4, 7, 0x10000),
        _ => return illegal(e, object, EILSEQ, narrow),
    };
    if stored >= total {
        return illegal(e, object, EINVAL, narrow);
    }
    let needed = total - stored;
    let consumed = needed.min(n as usize);
    for i in 0..consumed {
        let b = byte(e, src, i)?;
        let pos = stored + i;
        if pos != 0 && b & 0xc0 != 0x80 {
            return illegal(e, object, EILSEQ, narrow);
        }
        prefix[pos] = b;
        e.write(object + pos as u64, &[b])?;
    }
    if consumed < needed {
        return incomplete(e, narrow);
    }
    let point = prefix[1..total]
        .iter()
        .fold(u32::from(first & mask), |v, &b| {
            (v << 6) | u32::from(b & 63)
        });
    if point < min || char::from_u32(point).is_none() {
        return illegal(e, object, EILSEQ, narrow);
    }
    if out != 0 {
        e.write_u32(out, point)?;
    }
    e.write_u32(object, 0)?;
    e.set_ret(needed as u64)
}

pub(crate) fn call(e: &mut Engine, name: &str) -> Result<(), Error> {
    if matches!(name, "wctomb" | "wcrtomb" | "c32rtomb") {
        return encode::call(e, name);
    }
    let x0 = e.reg(0)?;
    if name == "mbsinit" {
        return e.set_ret(u64::from(x0 == 0 || e.read(x0, 4)? == [0; 4]));
    }
    let x1 = e.reg(1)?;
    let x2 = e.reg(2)?;
    let (out, src, n, ps) = match name {
        "mbtowc" => (x0, x1, x2, 0),
        "mbrlen" => (0, x0, x1, x2),
        "mbrtowc" | "mbrtoc32" => (x0, x1, x2, e.reg(3)?),
        _ => return Err(Error::UnsupportedImport(name.into())),
    };
    let object = state(e, name, ps)?;
    let narrow = name == "mbtowc";
    if narrow && src == 0 {
        e.write_u64(object, 0)?;
        return e.set_ret(0);
    }
    decode(e, out, src, n, object, narrow)
}

#[cfg(test)]
mod tests;
