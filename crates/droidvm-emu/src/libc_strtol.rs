//! Android 16 bionic integer conversions for the `AArch64` LP64 guest.
use crate::{clocks, Engine, Error, PAGE};

const EINVAL: u32 = 22;
const ERANGE: u32 = 34;

pub(crate) fn supports(name: &str) -> bool {
    matches!(name, "strtol" | "strtoul" | "strtoll" | "strtoull")
}

// Read on demand, so a terminator at the end of a mapped page needs no
// access to the following page. Keep at most one page of guest bytes.
#[derive(Default)]
struct InputPage {
    start: u64,
    bytes: Vec<u8>,
}

impl InputPage {
    fn byte(&mut self, engine: &Engine, address: u64) -> Result<u8, Error> {
        if address < self.start || address - self.start >= self.bytes.len() as u64 {
            self.bytes = engine.read(address, (PAGE - address % PAGE) as usize)?;
            self.start = address;
        }
        Ok(self.bytes[(address - self.start) as usize])
    }
}

fn digit(byte: u8) -> Option<u64> {
    match byte {
        b'0'..=b'9' => Some(u64::from(byte - b'0')),
        b'a'..=b'z' => Some(u64::from(byte - b'a') + 10),
        b'A'..=b'Z' => Some(u64::from(byte - b'A') + 10),
        _ => None,
    }
}

fn parse(engine: &Engine, source: u64, base: u64, signed: bool) -> Result<(u64, u64, bool), Error> {
    let mut input = InputPage::default();
    parse_bytes(source, base, signed, |address| input.byte(engine, address))
}

// CursorWindow.cpp stores a NUL-terminated SQLite text column. Use
// bionic's strtoll base-zero conversion without guest-memory staging.
pub(crate) fn signed_column(bytes: &[u8]) -> Result<i64, Error> {
    Ok(parse_bytes(0, 0, true, |i| {
        Ok(bytes.get(i as usize).copied().unwrap_or(0))
    })?
    .0 as i64)
}

fn parse_bytes(
    source: u64,
    mut base: u64,
    signed: bool,
    mut read: impl FnMut(u64) -> Result<u8, Error>,
) -> Result<(u64, u64, bool), Error> {
    let mut cursor = source;
    let mut byte = read(cursor)?;
    while matches!(byte, b' ' | b'\t'..=b'\r') {
        cursor += 1;
        byte = read(cursor)?;
    }
    let negative = byte == b'-';
    if matches!(byte, b'+' | b'-') {
        cursor += 1;
        byte = read(cursor)?;
    }

    if byte == b'0' && matches!(base, 0 | 2 | 16) {
        let prefix_base = match read(cursor + 1)? {
            b'x' | b'X' if matches!(base, 0 | 16) => 16,
            b'b' | b'B' if matches!(base, 0 | 2) => 2,
            _ => 0,
        };
        if prefix_base != 0 {
            let next = read(cursor + 2)?;
            // Bionic's binary prefix check accepts any ASCII decimal digit.
            if next.is_ascii_digit() || (prefix_base == 16 && next.is_ascii_hexdigit()) {
                base = prefix_base;
                cursor += 2;
                byte = next;
            }
        }
    }
    if base == 0 {
        base = if byte == b'0' { 8 } else { 10 };
    }

    let limit = if signed {
        i64::MAX as u64 + u64::from(negative)
    } else {
        u64::MAX
    };
    let start = cursor;
    let mut magnitude = Some(0_u64);
    while let Some(value) = digit(byte).filter(|&value| value < base) {
        magnitude = magnitude
            .and_then(|acc| acc.checked_mul(base)?.checked_add(value))
            .filter(|&acc| acc <= limit);
        cursor += 1;
        byte = read(cursor)?;
    }

    let end = if cursor == start { source } else { cursor };
    let value = match magnitude {
        Some(acc) if negative => acc.wrapping_neg(),
        Some(acc) => acc,
        None if signed && negative => i64::MIN as u64,
        None => limit,
    };
    Ok((value, end, magnitude.is_none()))
}

pub(crate) fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let signed = match name {
        "strtol" | "strtoll" => true,
        "strtoul" | "strtoull" => false,
        _ => return Err(Error::UnsupportedImport(name.into())),
    };
    let source = engine.reg(0)?;
    let endptr = engine.reg(1)?;
    let base = engine.reg(2)? as i32;
    let (value, end, errno) = if matches!(base, 0 | 2..=36) {
        let (value, end, overflow) = parse(engine, source, base as u64, signed)?;
        (value, end, overflow.then_some(ERANGE))
    } else {
        (0, source, Some(EINVAL))
    };

    if endptr != 0 {
        engine.write_u64(endptr, end)?;
    }
    if let Some(errno) = errno {
        clocks::set_errno(engine, errno)?;
    }
    engine.set_ret(value)
}

#[cfg(test)]
mod tests {
    use super::*;
    use unicorn_engine::unicorn_const::Prot;

    const SENTINEL: u32 = 77;

    fn invoke(engine: &mut Engine, name: &str, args: [u64; 3]) -> u64 {
        let stub = engine.import_stub(name).unwrap();
        assert_eq!(
            engine.host_imports.get(&stub).map(String::as_str),
            Some(name)
        );
        for (index, value) in args.into_iter().enumerate() {
            engine
                .uc
                .reg_write(crate::reg_x(index as u32), value)
                .unwrap();
        }
        engine.dispatch_host_import(name).unwrap();
        engine.reg(0).unwrap()
    }

    fn assert_cases(name: &str, cases: &[(&[u8], u64, u64, u64, u32)]) {
        let mut engine = Engine::new().unwrap();
        let source = engine.alloc_data(64, 1).unwrap();
        let endptr = engine.alloc_data(8, 8).unwrap();
        let errno = clocks::errno_cell(&engine).unwrap();
        for &(input, base, value, consumed, expected_errno) in cases {
            engine.write(source, input).unwrap();
            engine.write_u64(endptr, u64::MAX).unwrap();
            clocks::set_errno(&mut engine, SENTINEL).unwrap();
            assert_eq!(
                invoke(&mut engine, name, [source, endptr, base]),
                value,
                "{name}({input:?}, {base})"
            );
            assert_eq!(
                engine.read_u64(endptr).unwrap(),
                source + consumed,
                "{name}({input:?}, {base}) endptr"
            );
            assert_eq!(
                engine.read(errno, 4).unwrap(),
                expected_errno.to_le_bytes(),
                "{name}({input:?}, {base}) errno"
            );
        }
    }

    #[test]
    fn converts_digits_and_reports_where_conversion_stopped() {
        assert_cases(
            "strtoul",
            &[
                (b"123\0", 0, 123, 3, SENTINEL),
                (b" \t\n\x0b\x0c\r+42!\0", 10, 42, 9, SENTINEL),
                (b"-42\0", 10, 42_u64.wrapping_neg(), 3, SENTINEL),
                (b"0XfF\0", 16, 255, 4, SENTINEL),
                (b"0xff\0", 0, 255, 4, SENTINEL),
                (b"ff\0", 16, 255, 2, SENTINEL),
                (b"0779\0", 0, 63, 3, SENTINEL),
                (b"77\0", 8, 63, 2, SENTINEL),
                (b"1012\0", 2, 5, 3, SENTINEL),
                (b"Zz\0", 36, 1295, 2, SENTINEL),
                (b"1\xff\0", 10, 1, 1, SENTINEL),
            ],
        );
    }

    #[test]
    fn bionic_handles_empty_inputs_prefixes_and_invalid_bases() {
        assert_cases(
            "strtoul",
            &[
                (b"\0", 10, 0, 0, SENTINEL),
                (b"-\0", 10, 0, 0, SENTINEL),
                (b" \t\r\0", 10, 0, 0, SENTINEL),
                (b" +q\0", 10, 0, 0, SENTINEL),
                (b"0x\0", 0, 0, 1, SENTINEL),
                (b"-0xg\0", 16, 0, 2, SENTINEL),
                (b"0B11\0", 0, 3, 4, SENTINEL),
                (b"0b10\0", 2, 2, 4, SENTINEL),
                (b"0b2\0", 0, 0, 0, SENTINEL),
                (b"0bX\0", 2, 0, 1, SENTINEL),
                (b"12\0", 1, 0, 0, EINVAL),
                (b"12\0", 37, 0, 0, EINVAL),
                (b"12\0", u64::from(u32::MAX), 0, 0, EINVAL),
                (b"12\0", 0xffff_ffff_0000_000a, 12, 2, SENTINEL),
            ],
        );
    }

    #[test]
    fn unsigned_conversions_clamp_overflow_and_keep_scanning() {
        for name in ["strtoul", "strtoull"] {
            assert_cases(
                name,
                &[
                    (b"18446744073709551615\0", 10, u64::MAX, 20, SENTINEL),
                    (b"-18446744073709551615\0", 10, 1, 21, SENTINEL),
                    (b"18446744073709551616\0", 10, u64::MAX, 20, ERANGE),
                    (b"-18446744073709551616\0", 10, u64::MAX, 21, ERANGE),
                    (b"0x10000000000000000ff!\0", 0, u64::MAX, 21, ERANGE),
                ],
            );
        }
    }

    #[test]
    fn signed_conversions_use_both_lp64_limits() {
        for name in ["strtol", "strtoll"] {
            assert_cases(
                name,
                &[
                    (b"9223372036854775807\0", 10, i64::MAX as u64, 19, SENTINEL),
                    (b"9223372036854775808\0", 10, i64::MAX as u64, 19, ERANGE),
                    (b"-9223372036854775808\0", 10, i64::MIN as u64, 20, SENTINEL),
                    (b"-9223372036854775809\0", 10, i64::MIN as u64, 20, ERANGE),
                ],
            );
        }
    }

    #[test]
    fn reads_prefix_across_pages_and_needs_no_bytes_after_the_terminator() {
        let mut engine = Engine::new().unwrap();
        let page = 0x7000_0000;
        engine
            .uc
            .mem_map(page, PAGE * 2, Prot::READ | Prot::WRITE)
            .unwrap();
        let boundary = page + PAGE;
        engine.write(boundary - 2, b"0xA\0").unwrap();
        assert_eq!(invoke(&mut engine, "strtoul", [boundary - 2, 0, 0]), 10);
        let end = boundary + PAGE;
        engine.write(end - 2, b"4\0").unwrap();
        assert_eq!(invoke(&mut engine, "strtoul", [end - 2, 0, 10]), 4);
        // An invalid base does not dereference the input pointer.
        assert_eq!(invoke(&mut engine, "strtoul", [u64::MAX, 0, 1]), 0);
    }
}
