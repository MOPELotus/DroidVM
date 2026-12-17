// Android 16 bionic locale.cpp. The process has a global encoding and
// each thread can instead select a guest heap object via its native TLS.
use crate::{clocks, heap, tls, Engine, Error};
const GLOBAL: u64 = u64::MAX;
const EINVAL: u32 = 22;
const ENOENT: u32 = 2;
const ENOMEM: u32 = 12;
// LC_ALL (6) is a category, not a mask bit.
const ALL_MASK: u32 = 0x1fff & !(1 << 6);

#[derive(Default)]
pub(crate) struct Store {
    // Default bionic encoding is UTF-8.
    single_byte: bool,
    c_name: Option<u64>,
    utf8_name: Option<u64>,
    conventions: Option<u64>,
}

pub(crate) fn supports(name: &str) -> bool {
    matches!(
        name,
        "newlocale"
            | "duplocale"
            | "freelocale"
            | "setlocale"
            | "uselocale"
            | "__ctype_get_mb_cur_max"
            | "localeconv"
    )
}

fn failure(e: &mut Engine, code: u32) -> Result<(), Error> {
    clocks::set_errno(e, code)?;
    e.set_ret(0)
}

fn lookup(e: &Engine, address: u64) -> Result<Option<u64>, Error> {
    // Exact byte comparisons against bionic's five spellings. Don't scan
    // an unbounded string after no valid name can match.
    let mut bytes = [0_u8; 12];
    for i in 0..bytes.len() {
        let p = address
            .checked_add(i as u64)
            .ok_or_else(|| Error::Allocation("locale name overflow".into()))?;
        bytes[i] = e.read(p, 1)?[0];
        if bytes[i] == 0 {
            return Ok(match &bytes[..i] {
                b"C" | b"POSIX" => Some(1),
                b"" | b"C.UTF-8" | b"en_US.UTF-8" => Some(4),
                _ => None,
            });
        }
    }
    Ok(None)
}

fn alloc(e: &mut Engine, width: u64) -> Result<(), Error> {
    let Some(address) = heap::allocate(e, 8)? else {
        return failure(e, ENOMEM);
    };
    if let Err(err) = e.write_u64(address, width) {
        heap::release(e, address)?;
        return Err(err);
    }
    e.set_ret(address)
}

fn width(e: &Engine, handle: u64) -> Result<u64, Error> {
    if handle == GLOBAL {
        Ok(if e.locale.single_byte { 1 } else { 4 })
    } else {
        e.read_u64(handle)
    }
}

fn select(e: &mut Engine, next: u64) -> Result<u64, Error> {
    let address = tls::locale(e)?;
    let old = e.read_u64(address)?;
    if next != 0 {
        e.write_u64(address, next)?;
    }
    Ok(if old == 0 { GLOBAL } else { old })
}

fn process(e: &mut Engine, category: i32, name: u64) -> Result<(), Error> {
    if !(0..=12).contains(&category) {
        return failure(e, EINVAL);
    }
    let single = if name == 0 {
        e.locale.single_byte
    } else {
        let Some(mb) = lookup(e, name)? else {
            return failure(e, ENOENT);
        };
        mb == 1
    };
    let cached = if single {
        e.locale.c_name
    } else {
        e.locale.utf8_name
    };
    let pointer = if let Some(p) = cached {
        p
    } else {
        let text: &[u8] = if single { b"C\0" } else { b"C.UTF-8\0" };
        let p = e.alloc_data(text.len() as u64, 1)?;
        e.write(p, text)?;
        if single {
            e.locale.c_name = Some(p);
        } else {
            e.locale.utf8_name = Some(p);
        }
        p
    };
    e.locale.single_byte = single;
    e.set_ret(pointer)
}

fn conventions(e: &mut Engine) -> Result<(), Error> {
    if let Some(p) = e.locale.conventions {
        return e.set_ret(p);
    }
    // One host import dispatch is atomic with respect to guest threads.
    // Publish only once all fields of the 96-byte LP64 lconv are initialized.
    let text = e.alloc_data(2, 1)?;
    e.write(text, b".\0")?;
    let p = e.alloc_data(96, 8)?;
    let mut data = [0; 96];
    data[..8].copy_from_slice(&text.to_le_bytes());
    for slot in data[8..80].chunks_exact_mut(8) {
        slot.copy_from_slice(&(text + 1).to_le_bytes());
    }
    // Plain char is unsigned on Android AArch64.
    data[80..94].fill(u8::MAX);
    e.write(p, &data)?;
    e.locale.conventions = Some(p);
    e.set_ret(p)
}

pub(crate) fn call(e: &mut Engine, name: &str) -> Result<(), Error> {
    let first = e.reg(0)?;
    match name {
        "newlocale" => {
            let text = e.reg(1)?;
            if first as u32 & !ALL_MASK != 0 || text == 0 {
                return failure(e, EINVAL);
            }
            // The base argument is unused in Android's implementation.
            let Some(mb) = lookup(e, text)? else {
                return failure(e, ENOENT);
            };
            alloc(e, mb)
        }
        "duplocale" => alloc(e, width(e, first)?),
        "freelocale" => heap::release(e, first),
        "setlocale" => process(e, first as i32, e.reg(1)?),
        "uselocale" => {
            let previous = select(e, first)?;
            e.set_ret(previous)
        }
        "__ctype_get_mb_cur_max" => {
            let current = select(e, 0)?;
            e.set_ret(width(e, current)?)
        }
        "localeconv" => conventions(e),
        _ => Err(Error::UnsupportedImport(name.into())),
    }
}

#[cfg(test)]
mod tests;
