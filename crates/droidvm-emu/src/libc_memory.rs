//! Byte-based libc memory/string imports; explicit FORTIFY and bounded host work.
use crate::{Engine, Error};
use unicorn_engine::unicorn_const::Prot;

// Bindgen can represent the C enum as either c_int or c_uint. MemRegion uses u32.
pub(crate) const fn protection_bits(prot: Prot) -> u32 {
    u32::from_ne_bytes(prot.0.to_ne_bytes())
}

const MAX_BYTES: u64 = 128 * 1024 * 1024;
pub(crate) fn supports(name: &str) -> bool {
    matches!(
        name,
        "memcpy"
            | "memmove"
            | "memset"
            | "memcmp"
            | "strlen"
            | "strcmp"
            | "strncmp"
            | "strcpy"
            | "strcat"
            | "__strcat_chk"
            | "__memcpy_chk"
            | "__memmove_chk"
            | "__memset_chk"
            | "__strlen_chk"
            | "__strcpy_chk"
            | "tolower"
            | "toupper"
            | "memchr"
            | "memrchr"
            | "strchr"
            | "strstr"
            | "strrchr"
            | "strspn"
            | "strcspn"
            | "strnlen"
            | "isalnum"
            | "isalpha"
            | "isblank"
            | "iscntrl"
            | "isdigit"
            | "isgraph"
            | "islower"
            | "isprint"
            | "ispunct"
            | "isspace"
            | "isupper"
            | "isxdigit"
            | "isascii"
            | "toascii"
    )
}
fn unavailable(reason: &str) -> Error {
    Error::Allocation(reason.into())
}
fn address(pointer: u64, offset: u64) -> Result<u64, Error> {
    pointer
        .checked_add(offset)
        .ok_or_else(|| unavailable("libc address range overflow"))
}
fn bounded(count: u64) -> Result<(), Error> {
    if count > MAX_BYTES {
        return Err(unavailable("libc host byte budget exceeded"));
    }
    Ok(())
}
fn window(pointer: u64, remaining: u64) -> u64 {
    (crate::PAGE - (pointer & (crate::PAGE - 1))).min(remaining)
}
fn fortify(name: &str, count: u64, actual: u64) -> Result<(), Error> {
    if count > actual {
        return Err(Error::GuestAbort(format!(
            "FORTIFY {name}: invalid count or destination buffer overflow"
        )));
    }
    Ok(())
}
pub(crate) fn access(engine: &Engine, pointer: u64, count: u64, write: bool) -> Result<(), Error> {
    let end = address(pointer, count)?;
    let regions = engine.uc.mem_regions()?;
    let mut cursor = pointer;
    let (permission, unmapped, protected) = if write {
        (
            protection_bits(Prot::WRITE),
            unicorn_engine::uc_error::WRITE_UNMAPPED,
            unicorn_engine::uc_error::WRITE_PROT,
        )
    } else {
        (
            protection_bits(Prot::READ),
            unicorn_engine::uc_error::READ_UNMAPPED,
            unicorn_engine::uc_error::READ_PROT,
        )
    };
    while cursor < end {
        let region = regions
            .iter()
            .find(|region| region.begin <= cursor && cursor <= region.end)
            .ok_or(Error::Unicorn(unmapped))?;
        if region.perms & permission == 0 {
            return Err(Error::Unicorn(protected));
        }
        cursor = region.end.saturating_add(1).min(end);
    }
    Ok(())
}
pub(crate) fn read(engine: &Engine, pointer: u64, count: usize) -> Result<Vec<u8>, Error> {
    engine.read(pointer, count)
}
pub(crate) fn write(engine: &mut Engine, pointer: u64, bytes: &[u8]) -> Result<(), Error> {
    engine.write(pointer, bytes)
}

pub(crate) fn copy(
    engine: &mut Engine,
    destination: u64,
    source: u64,
    count: u64,
) -> Result<(), Error> {
    bounded(count)?;
    if count == 0 {
        return Ok(());
    }
    let source_end = address(source, count)?;
    address(destination, count)?;
    // Backward chunks keep overlapping memmove safe without an unbounded host snapshot.
    if destination > source && destination < source_end {
        let mut remaining = count;
        while remaining != 0 {
            let size = remaining.min(crate::PAGE);
            let offset = remaining - size;
            let bytes = read(engine, source + offset, size as usize)?;
            write(engine, destination + offset, &bytes)?;
            remaining = offset;
        }
    } else {
        let mut offset = 0;
        while offset < count {
            let size = (count - offset).min(crate::PAGE);
            let bytes = read(engine, source + offset, size as usize)?;
            write(engine, destination + offset, &bytes)?;
            offset += size;
        }
    }
    Ok(())
}
fn fill(engine: &mut Engine, destination: u64, value: u8, count: u64) -> Result<(), Error> {
    bounded(count)?;
    if count == 0 {
        return Ok(());
    }
    address(destination, count)?;
    let bytes = [value; crate::PAGE as usize];
    let mut offset = 0;
    while offset < count {
        let size = (count - offset).min(crate::PAGE);
        write(engine, destination + offset, &bytes[..size as usize])?;
        offset += size;
    }
    Ok(())
}
pub(crate) fn length(engine: &Engine, source: u64) -> Result<u64, Error> {
    let mut offset = 0;
    while offset < MAX_BYTES {
        let at = address(source, offset)?;
        let count = window(at, MAX_BYTES - offset);
        let bytes = read(engine, at, count as usize)?;
        if let Some(index) = bytes.iter().position(|&byte| byte == 0) {
            return Ok(offset + index as u64);
        }
        offset += count;
    }
    Err(unavailable(
        "unterminated string exceeds libc host byte budget",
    ))
}
fn compare(
    engine: &Engine,
    left: u64,
    right: u64,
    count: Option<u64>,
    string: bool,
) -> Result<u32, Error> {
    let maximum = count.unwrap_or(MAX_BYTES).min(MAX_BYTES);
    let mut offset = 0;
    while offset < maximum {
        let a = address(left, offset)?;
        let b = address(right, offset)?;
        let size = window(a, maximum - offset).min(window(b, maximum - offset));
        let left = read(engine, a, size as usize)?;
        let right = read(engine, b, size as usize)?;
        for (&a, &b) in left.iter().zip(&right) {
            if a != b {
                return Ok((i32::from(a) - i32::from(b)) as u32);
            }
            if string && a == 0 {
                return Ok(0);
            }
        }
        offset += size;
    }
    if count == Some(offset) {
        return Ok(0);
    }
    Err(unavailable("comparison exceeds libc host byte budget"))
}
/// Bionic's `strnlen(s, maxlen)` scans at most `maxlen` bytes and answers the
/// length of the prefix before the first NUL. A string with no NUL inside the
/// window answers `maxlen` itself; the bytes past the window are never read.
fn bounded_length(engine: &Engine, source: u64, maxlen: u64) -> Result<u64, Error> {
    bounded(maxlen)?;
    let mut offset = 0;
    while offset < maxlen {
        let at = address(source, offset)?;
        let size = window(at, maxlen - offset);
        let bytes = read(engine, at, size as usize)?;
        if let Some(index) = bytes.iter().position(|&byte| byte == 0) {
            return Ok(offset + index as u64);
        }
        offset += size;
    }
    Ok(maxlen)
}

/// Bionic scans at most `count` bytes and compares each one against the low 8
/// bits of `c`. `memchr` reports the first match and `memrchr` the last; a
/// miss is the null pointer, never an error.
fn search(engine: &Engine, haystack: u64, count: u64, from_the_end: bool) -> Result<u64, Error> {
    let needle = engine.reg(1)? as u8;
    bounded(count)?;
    // Android 16 arm-optimized-routines/string/aarch64/memrchr.S:44–110.
    // Search pages in descending order as well as bytes within a page.
    let mut visited = 0;
    while visited < count {
        let remaining = count - visited;
        let (offset, size) = if from_the_end {
            let last = address(haystack, remaining - 1)?;
            let size = remaining.min((last & (crate::PAGE - 1)) + 1);
            (remaining - size, size)
        } else {
            (visited, window(address(haystack, visited)?, remaining))
        };
        let at = address(haystack, offset)?;
        let bytes = read(engine, at, size as usize)?;
        let hit = if from_the_end {
            bytes.iter().rposition(|&byte| byte == needle)
        } else {
            bytes.iter().position(|&byte| byte == needle)
        };
        if let Some(index) = hit {
            return address(haystack, offset + index as u64);
        }
        visited += size;
    }
    Ok(0)
}

// Android 16 bionic upstream-openbsd/lib/libc/string/{strspn.c:36–51,
// strcspn.c:39–58}. The second string defines a set of unsigned bytes.
fn scan_string(
    engine: &Engine,
    source: u64,
    mut stop: impl FnMut(u8) -> bool,
) -> Result<u64, Error> {
    let mut offset = 0;
    while offset < MAX_BYTES {
        let at = address(source, offset)?;
        let count = window(at, MAX_BYTES - offset);
        for byte in read(engine, at, count as usize)? {
            if byte == 0 || stop(byte) {
                return Ok(offset);
            }
            offset += 1;
        }
    }
    Err(unavailable("libc string span exceeds byte budget"))
}

fn span(engine: &Engine, text: u64, set: u64, accept: bool) -> Result<u64, Error> {
    let mut member = [false; 256];
    scan_string(engine, set, |byte| {
        member[usize::from(byte)] = true;
        false
    })?;
    scan_string(engine, text, |byte| member[usize::from(byte)] != accept)
}

// Android 16 arm-optimized-routines/string/aarch64/strchr.S:53–124.
fn first_byte(engine: &Engine, text: u64, needle: u8) -> Result<u64, Error> {
    let mut found = false;
    let offset = scan_string(engine, text, |byte| {
        found = byte == needle;
        found
    })?;
    if found || needle == 0 {
        address(text, offset)
    } else {
        Ok(0)
    }
}

// Android 16 bionic upstream-openbsd/lib/libc/string/strstr.c:172–188.
// A linear prefix search keeps repetitive input bounded and can stop at
// the first match without reading the next guest page.
fn substring(engine: &Engine, text: u64, pattern: u64) -> Result<u64, Error> {
    let count = length(engine, pattern)?;
    if count == 0 {
        return Ok(text);
    }
    bounded(count * 5)?;
    let needle = read(engine, pattern, count as usize)?;
    let mut prefix = Vec::<u32>::new();
    prefix
        .try_reserve_exact(needle.len())
        .map_err(|_| unavailable("strstr prefix table"))?;
    prefix.push(0);
    let extend = |mut matched: usize, byte: u8, table: &[u32]| {
        while matched != 0 && byte != needle[matched] {
            matched = table[matched - 1] as usize;
        }
        matched + usize::from(byte == needle[matched])
    };
    for (i, &byte) in needle.iter().enumerate().skip(1) {
        let matched = extend(prefix[i - 1] as usize, byte, &prefix);
        prefix.push(matched as u32);
    }
    let mut matched = 0;
    let end = scan_string(engine, text, |byte| {
        matched = extend(matched, byte, &prefix);
        matched == needle.len()
    })?;
    if matched == needle.len() {
        address(text, end + 1 - count)
    } else {
        Ok(0)
    }
}

/// The C-locale classification of one byte, as bionic's `_C_ctype` table holds
/// it. Bionic answers the `is*` family with the table's bit mask rather than a
/// normalized 1, so the mask itself is the return value.
///
/// Source: bionic android-16.0.0_r1/libc/bionic/ctype.cpp.
fn classify(name: &str, byte: u8) -> Option<u32> {
    let upper = byte.is_ascii_uppercase();
    let lower = byte.is_ascii_lowercase();
    let digit = byte.is_ascii_digit();
    let space = matches!(byte, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r');
    let blank = matches!(byte, b' ' | b'\t');
    let cntrl = byte < 0x20 || byte == 0x7f;
    let graph = byte.is_ascii_graphic();
    let print = byte == b' ' || graph;
    // Bionic's punct excludes space and every alphanumeric byte.
    let punct = graph && !byte.is_ascii_alphanumeric();
    Some(match name {
        "isalnum" => u32::from(upper || lower || digit),
        "isalpha" => u32::from(upper || lower),
        "isblank" => u32::from(blank),
        "iscntrl" => u32::from(cntrl),
        "isdigit" => u32::from(digit),
        "isgraph" => u32::from(graph),
        "islower" => u32::from(lower),
        "isprint" => u32::from(print),
        "ispunct" => u32::from(punct),
        "isspace" => u32::from(space),
        "isupper" => u32::from(upper),
        "isxdigit" => u32::from(digit || matches!(byte, b'a'..=b'f' | b'A'..=b'F')),
        // isascii and toascii are not table lookups: they mask the argument.
        "isascii" => return Some(u32::from(byte < 0x80)),
        "toascii" => return Some(u32::from(byte & 0x7f)),
        _ => return None,
    })
}

pub(crate) fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let first = engine.reg(0)?;
    let result = match name {
        "memcpy" | "memmove" | "__memcpy_chk" | "__memmove_chk" => {
            let source = engine.reg(1)?;
            let count = engine.reg(2)?;
            if name.ends_with("_chk") {
                fortify(name, count, engine.reg(3)?)?;
            }
            copy(engine, first, source, count)?;
            first
        }
        "memset" | "__memset_chk" => {
            let value = engine.reg(1)? as u8;
            let count = engine.reg(2)?;
            if name == "__memset_chk" {
                fortify(name, count, engine.reg(3)?)?;
            }
            fill(engine, first, value, count)?;
            first
        }
        "strlen" | "__strlen_chk" => {
            let length = length(engine, first)?;
            // Bionic scans first, then diagnoses ret >= supplied object size.
            if name == "__strlen_chk" && length >= engine.reg(1)? {
                return Err(Error::GuestAbort(
                    "FORTIFY strlen: read past end of buffer".into(),
                ));
            }
            length
        }
        "strcpy" | "__strcpy_chk" => {
            let source = engine.reg(1)?;
            let count = length(engine, source)? + 1;
            if name == "__strcpy_chk" {
                fortify(name, count, engine.reg(2)?)?;
            }
            copy(engine, first, source, count)?;
            first
        }
        "strcat" | "__strcat_chk" => {
            let source = engine.reg(1)?;
            let prefix = length(engine, first)?;
            let count = length(engine, source)? + 1;
            if name == "__strcat_chk" {
                fortify(name, prefix + count, engine.reg(2)?)?;
            }
            copy(engine, address(first, prefix)?, source, count)?;
            first
        }
        "memcmp" | "strcmp" | "strncmp" => {
            let count = if name == "strcmp" {
                None
            } else {
                Some(engine.reg(2)?)
            };
            u64::from(compare(
                engine,
                first,
                engine.reg(1)?,
                count,
                name != "memcmp",
            )?)
        }
        "memchr" | "memrchr" => search(engine, first, engine.reg(2)?, name == "memrchr")?,
        "strchr" => first_byte(engine, first, engine.reg(1)? as u8)?,
        "strstr" => substring(engine, first, engine.reg(1)?)?,
        // Android 16 arm-optimized-routines/string/aarch64/strrchr.S:57–147.
        "strrchr" => search(engine, first, length(engine, first)? + 1, true)?,
        "strspn" | "strcspn" => span(engine, first, engine.reg(1)?, name == "strspn")?,
        "strnlen" => bounded_length(engine, first, engine.reg(1)?)?,
        // Bionic's is* family answers with the C-locale table's value for the
        // low byte of an int argument. A value outside 0..=0xff, including
        // EOF, is never classified and answers zero.
        "isalnum" | "isalpha" | "isblank" | "iscntrl" | "isdigit" | "isgraph" | "islower"
        | "isprint" | "ispunct" | "isspace" | "isupper" | "isxdigit" | "isascii" | "toascii" => {
            let argument = first as u32;
            match u8::try_from(argument) {
                Ok(byte) => u64::from(classify(name, byte).unwrap_or(0)),
                // isascii and toascii are defined for any int; the is* family
                // answers zero for every value outside the table.
                Err(_) if matches!(name, "isascii" | "toascii") => {
                    u64::from(classify(name, argument as u8).unwrap_or(0))
                }
                Err(_) => 0,
            }
        }
        // Bionic's tolower/toupper are int-to-int and only fold the ASCII
        // letter ranges; every other value, including EOF, is returned as is.
        "tolower" | "toupper" => {
            let argument = first as u32 as i32;
            let folded = if name == "tolower" {
                if (65..=90).contains(&argument) {
                    argument + 32
                } else {
                    argument
                }
            } else if (97..=122).contains(&argument) {
                argument - 32
            } else {
                argument
            };
            u64::from(folded as u32)
        }
        _ => return Err(Error::UnsupportedImport(name.into())),
    };
    engine.set_ret(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};
    use unicorn_engine::{uc_error, unicorn_const::Prot};
    fn invoke(engine: &mut Engine, name: &str, args: &[u64]) -> Result<u64, Error> {
        for (i, &value) in args.iter().enumerate() {
            engine.uc.reg_write(crate::reg_x(i as u32), value).unwrap();
        }
        call(engine, name)?;
        engine.reg(0)
    }
    fn bytes(engine: &mut Engine, value: &[u8]) -> u64 {
        let pointer = engine.alloc_data(value.len().max(1) as u64, 8).unwrap();
        engine.write(pointer, value).unwrap();
        pointer
    }
    #[test]
    fn first_byte_and_substring_stop_at_nul_and_return_guest_addresses() {
        let mut e = Engine::new().unwrap();
        let s = bytes(&mut e, b"ababaababac\xff\0after");
        let needle = bytes(&mut e, b"ababac\0");
        assert_eq!(invoke(&mut e, "strstr", &[s, needle]).unwrap(), s + 5);
        assert_eq!(invoke(&mut e, "strstr", &[s, s + 13]).unwrap(), 0);
        assert_eq!(invoke(&mut e, "strstr", &[s, s + 12]).unwrap(), s);
        assert_eq!(invoke(&mut e, "strchr", &[s, 0x161]).unwrap(), s);
        assert_eq!(invoke(&mut e, "strchr", &[s, 0xff]).unwrap(), s + 11);
        assert_eq!(invoke(&mut e, "strchr", &[s, 0]).unwrap(), s + 12);
        assert_eq!(invoke(&mut e, "strchr", &[s, b'f'.into()]).unwrap(), 0);
    }

    #[test]
    fn strnlen_stops_at_the_first_nul_and_never_reads_past_the_window() {
        let mut engine = Engine::new().unwrap();
        let text = bytes(&mut engine, b"abc\0def");
        // A NUL inside the window ends the scan.
        assert_eq!(invoke(&mut engine, "strnlen", &[text, 7]).unwrap(), 3);
        assert_eq!(invoke(&mut engine, "strnlen", &[text, 4]).unwrap(), 3);
        // No NUL inside the window answers the window itself.
        assert_eq!(invoke(&mut engine, "strnlen", &[text, 2]).unwrap(), 2);
        assert_eq!(invoke(&mut engine, "strnlen", &[text, 0]).unwrap(), 0);
        // An unbounded-looking request past the string still stops at the NUL.
        assert_eq!(invoke(&mut engine, "strnlen", &[text, 64]).unwrap(), 3);
        // A zero window never reads the source.
        assert_eq!(invoke(&mut engine, "strnlen", &[u64::MAX, 0]).unwrap(), 0);
    }

    #[test]
    fn reverse_search_checks_later_pages_first_and_respects_the_end() {
        let mut e = Engine::new().unwrap();
        let start = e.alloc_data(crate::PAGE * 3, crate::PAGE).unwrap() + crate::PAGE - 1;
        for offset in [0, 1, crate::PAGE, crate::PAGE + 1] {
            e.write(start + offset, b"x").unwrap();
        }
        for len in [1, 2, crate::PAGE + 1, crate::PAGE + 2] {
            assert_eq!(
                invoke(&mut e, "memrchr", &[start, 120, len]).unwrap(),
                start + len - 1
            );
        }
        assert_eq!(
            invoke(&mut e, "memchr", &[start, 120, crate::PAGE + 2]).unwrap(),
            start
        );
    }

    #[test]
    fn nul_terminated_search_and_spans_use_unsigned_bytes_across_pages() {
        let mut e = Engine::new().unwrap();
        let text = e.alloc_data(crate::PAGE * 2, crate::PAGE).unwrap() + crate::PAGE - 1;
        e.write(text, b"x\xffxy\0x").unwrap();
        let set = bytes(&mut e, b"\xffxx\0");
        let empty = bytes(&mut e, b"\0");
        let stop = bytes(&mut e, b"y\0");
        for (needle, expected) in [(0x178, text + 2), (0, text + 4), (255, text + 1), (88, 0)] {
            assert_eq!(
                invoke(&mut e, "strrchr", &[text, needle]).unwrap(),
                expected
            );
        }
        for (name, chars, expected) in [
            ("strspn", set, 3),
            ("strcspn", stop, 3),
            ("strspn", empty, 0),
            ("strcspn", empty, 4),
            ("strcspn", set, 0),
        ] {
            assert_eq!(invoke(&mut e, name, &[text, chars]).unwrap(), expected);
        }
    }

    #[test]
    fn memchr_reports_the_first_and_last_match_inside_the_bounded_range() {
        let mut engine = Engine::new().unwrap();
        let haystack = bytes(&mut engine, b"abcXdefXghi");
        // The first match, the last match, and a miss.
        assert_eq!(
            invoke(&mut engine, "memchr", &[haystack, u64::from(b'X'), 11]).unwrap(),
            haystack + 3
        );
        assert_eq!(
            invoke(&mut engine, "memrchr", &[haystack, u64::from(b'X'), 11]).unwrap(),
            haystack + 7
        );
        assert_eq!(
            invoke(&mut engine, "memchr", &[haystack, u64::from(b'z'), 11]).unwrap(),
            0
        );
        // Only the low 8 bits of `c` take part in the comparison.
        assert_eq!(
            invoke(
                &mut engine,
                "memchr",
                &[haystack, 0x100 | u64::from(b'a'), 11]
            )
            .unwrap(),
            haystack
        );
        // A match beyond the requested count is not reported.
        assert_eq!(
            invoke(&mut engine, "memchr", &[haystack, u64::from(b'X'), 3]).unwrap(),
            0
        );
        assert_eq!(
            invoke(&mut engine, "memrchr", &[haystack, u64::from(b'X'), 3]).unwrap(),
            0
        );
        // A zero count never reads the haystack.
        assert_eq!(
            invoke(&mut engine, "memchr", &[u64::MAX, u64::from(b'a'), 0]).unwrap(),
            0
        );
    }

    #[test]
    fn the_ctype_family_classifies_the_c_locale_and_answers_zero_outside_it() {
        let mut engine = Engine::new().unwrap();
        // (name, byte, expected truthiness)
        for (name, byte, expected) in [
            ("isspace", b' ', true),
            ("isspace", b'\t', true),
            ("isspace", b'\n', true),
            ("isspace", 0x0b, true),
            ("isspace", 0x0c, true),
            ("isspace", b'\r', true),
            ("isspace", b'a', false),
            ("isspace", 0x00, false),
            ("isdigit", b'0', true),
            ("isdigit", b'9', true),
            ("isdigit", b'a', false),
            ("isalpha", b'a', true),
            ("isalpha", b'Z', true),
            ("isalpha", b'0', false),
            ("isalnum", b'0', true),
            ("isalnum", b'a', true),
            ("isalnum", b' ', false),
            ("isupper", b'A', true),
            ("isupper", b'a', false),
            ("islower", b'a', true),
            ("islower", b'A', false),
            ("isxdigit", b'f', true),
            ("isxdigit", b'F', true),
            ("isxdigit", b'g', false),
            ("isblank", b' ', true),
            ("isblank", b'\t', true),
            ("isblank", b'\n', false),
            ("iscntrl", 0x00, true),
            ("iscntrl", 0x1f, true),
            ("iscntrl", 0x7f, true),
            ("iscntrl", b'a', false),
            ("isgraph", b'a', true),
            ("isgraph", b' ', false),
            ("isprint", b' ', true),
            ("isprint", b'a', true),
            ("isprint", 0x01, false),
            ("ispunct", b'!', true),
            ("ispunct", b'a', false),
            ("ispunct", b' ', false),
            ("isascii", 0x7f, true),
            ("isascii", 0x80, false),
        ] {
            let got = invoke(&mut engine, name, &[u64::from(byte)]).unwrap();
            assert_eq!(got != 0, expected, "{name}({byte:#04x}) = {got}");
        }
    }

    #[test]
    fn ctype_answers_zero_for_values_outside_the_table_and_masks_toascii() {
        let mut engine = Engine::new().unwrap();
        // EOF and every value past the table are never classified.
        for name in [
            "isalnum", "isalpha", "isblank", "iscntrl", "isdigit", "isgraph", "islower", "isprint",
            "ispunct", "isspace", "isupper", "isxdigit",
        ] {
            for argument in [u64::from(u32::MAX), 0x100, 0x1_0000] {
                assert_eq!(
                    invoke(&mut engine, name, &[argument]).unwrap(),
                    0,
                    "{name}({argument:#x})"
                );
            }
        }
        // toascii masks the argument to seven bits for any int.
        assert_eq!(invoke(&mut engine, "toascii", &[0x1ff]).unwrap(), 0x7f);
        assert_eq!(invoke(&mut engine, "isascii", &[0x1ff]).unwrap(), 0);
    }

    #[test]
    fn case_folding_only_touches_the_ascii_letter_ranges() {
        let mut engine = Engine::new().unwrap();
        for (name, input, expected) in [
            ("tolower", 65_u64, 97_u64),
            ("tolower", 90, 122),
            ("tolower", 97, 97),
            ("tolower", 64, 64),
            ("tolower", 91, 91),
            ("toupper", 97, 65),
            ("toupper", 122, 90),
            ("toupper", 65, 65),
            ("toupper", 96, 96),
            ("toupper", 123, 123),
            // Every other value, including a negative int, is returned as is.
            ("tolower", u64::from(u32::MAX), u64::from(u32::MAX)),
            ("toupper", u64::from(u32::MAX), u64::from(u32::MAX)),
        ] {
            assert_eq!(
                invoke(&mut engine, name, &[input]).unwrap(),
                expected,
                "{name}({input})"
            );
        }
    }

    #[test]
    fn zero_length_memory_calls_do_not_touch_invalid_pointers_or_errno() {
        let mut engine = Engine::new().unwrap();
        crate::clocks::set_errno(&mut engine, 77).unwrap();
        for name in [
            "memcpy",
            "memmove",
            "memset",
            "__memcpy_chk",
            "__memmove_chk",
            "__memset_chk",
        ] {
            assert_eq!(
                invoke(&mut engine, name, &[u64::MAX, 0, 0, 0]).unwrap(),
                u64::MAX
            );
        }
        for name in ["memcmp", "strncmp"] {
            assert_eq!(invoke(&mut engine, name, &[0, u64::MAX, 0]).unwrap(), 0);
        }
        let errno = crate::clocks::errno_cell(&engine).unwrap();
        assert_eq!(engine.read(errno, 4).unwrap(), 77_u32.to_le_bytes());
    }
    #[test]
    fn memory_copy_and_fill_preserve_boundaries_and_original_destination_returns() {
        let mut engine = Engine::new().unwrap();
        for count in [1, 7, 4095, 4096, 4103] {
            let source: Vec<u8> = (0..count).map(|i| (i % 251) as u8).collect();
            let src = bytes(&mut engine, &source);
            let dst = bytes(&mut engine, &vec![0xcc; count + 2]);
            assert_eq!(
                invoke(&mut engine, "memcpy", &[dst + 1, src, count as u64]).unwrap(),
                dst + 1
            );
            assert_eq!(engine.read(dst + 1, count).unwrap(), source);
            assert_eq!(engine.read(dst, 1).unwrap(), [0xcc]);
            assert_eq!(engine.read(dst + 1 + count as u64, 1).unwrap(), [0xcc]);
            assert_eq!(
                invoke(&mut engine, "memset", &[dst + 1, 0x1234, count as u64]).unwrap(),
                dst + 1
            );
            assert_eq!(engine.read(dst + 1, count).unwrap(), vec![0x34; count]);
            assert_eq!(engine.read(src, count).unwrap(), source);
        }
    }
    #[test]
    fn memmove_handles_overlap_in_both_directions_across_chunk_boundaries() {
        let mut engine = Engine::new().unwrap();
        let original: Vec<u8> = (0..13000).map(|i| (i % 251) as u8).collect();
        for (from, to, count) in [
            (0, 1, 10000),
            (0, 4095, 8000),
            (0, 4096, 8000),
            (4095, 0, 8000),
            (1, 0, 10000),
            (0, 0, 10000),
        ] {
            let pointer = bytes(&mut engine, &original);
            let mut expected = original.clone();
            expected.copy_within(from..from + count, to);
            assert_eq!(
                invoke(
                    &mut engine,
                    "memmove",
                    &[pointer + to as u64, pointer + from as u64, count as u64]
                )
                .unwrap(),
                pointer + to as u64
            );
            assert_eq!(engine.read(pointer, original.len()).unwrap(), expected);
        }
    }
    #[test]
    fn strcat_appends_through_nul_and_checks_total_capacity_before_writing() {
        let mut engine = Engine::new().unwrap();
        let src = bytes(&mut engine, b"cd\0");
        let empty = bytes(&mut engine, b"\0");
        for (name, initial, source, expected) in [
            ("strcat", b"ab\0!!", src, b"abcd\0"),
            ("strcat", b"\0!!!!", src, b"cd\0!!"),
            ("strcat", b"ab\0!!", empty, b"ab\0!!"),
            ("__strcat_chk", b"ab\0!!", src, b"abcd\0"),
        ] {
            assert!(supports(name));
            let dst = bytes(&mut engine, initial);
            assert_eq!(invoke(&mut engine, name, &[dst, source, 5]).unwrap(), dst);
            assert_eq!(engine.read(dst, 5).unwrap(), *expected);
        }
        let dst = bytes(&mut engine, b"ab\0!!");
        assert!(matches!(
            invoke(&mut engine, "__strcat_chk", &[dst, src, 4]),
            Err(Error::GuestAbort(reason)) if reason.starts_with("FORTIFY __strcat_chk:")
        ));
        assert_eq!(engine.read(dst, 5).unwrap(), b"ab\0!!");
    }
    #[test]
    fn string_scan_copy_and_compare_stop_at_a_page_end_nul_without_reading_the_next_page() {
        let mut engine = Engine::new().unwrap();
        let page = 0x7900_0000;
        engine
            .uc
            .mem_map(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        let source = page + crate::PAGE - 3;
        engine.write(source, &[0xff, 0x80, 0]).unwrap();
        let other = bytes(&mut engine, &[0xff, 0x80, 0]);
        assert_eq!(invoke(&mut engine, "strlen", &[source]).unwrap(), 2);
        assert_eq!(invoke(&mut engine, "strlen", &[source + 2]).unwrap(), 0);
        assert_eq!(invoke(&mut engine, "strcmp", &[source, other]).unwrap(), 0);
        assert_eq!(
            invoke(&mut engine, "strncmp", &[source, other, u64::MAX]).unwrap(),
            0
        );
        let dst = bytes(&mut engine, &[0xcc; 5]);
        assert_eq!(
            invoke(&mut engine, "strcpy", &[dst + 1, source]).unwrap(),
            dst + 1
        );
        assert_eq!(engine.read(dst, 5).unwrap(), [0xcc, 0xff, 0x80, 0, 0xcc]);
        engine.write(source + 2, &[1]).unwrap();
        assert!(matches!(
            invoke(&mut engine, "strlen", &[source]),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }
    #[test]
    fn comparisons_return_unsigned_byte_differences_and_honor_nul_and_count() {
        let mut engine = Engine::new().unwrap();
        let a = bytes(&mut engine, &[0x80, 0, 9]);
        let b = bytes(&mut engine, &[0x7f, 0, 1]);
        assert_eq!(invoke(&mut engine, "strcmp", &[a, b]).unwrap(), 1);
        assert_eq!(
            invoke(&mut engine, "strcmp", &[b, a]).unwrap(),
            u64::from(u32::MAX)
        );
        let c = bytes(&mut engine, &[0x80, 0, 1]);
        assert_eq!(invoke(&mut engine, "strcmp", &[a, c]).unwrap(), 0);
        assert_eq!(invoke(&mut engine, "strncmp", &[a, c, 3]).unwrap(), 0);
        assert_eq!(invoke(&mut engine, "memcmp", &[a, c, 3]).unwrap(), 8);
        assert_eq!(invoke(&mut engine, "memcmp", &[a, c, 2]).unwrap(), 0);
        let d = bytes(&mut engine, &[0x80, 1, 0]);
        assert_eq!(invoke(&mut engine, "strncmp", &[a, d, 1]).unwrap(), 0);
        assert_eq!(
            invoke(&mut engine, "strncmp", &[a, d, 2]).unwrap(),
            u64::from(u32::MAX)
        );
    }
    #[test]
    fn fortify_checks_real_abi_object_sizes_and_never_reports_overflow_as_success() {
        let mut engine = Engine::new().unwrap();
        let dst = bytes(&mut engine, &[0xcc; 8]);
        let src = bytes(&mut engine, b"ab\0");
        for name in ["__memcpy_chk", "__memmove_chk", "__memset_chk"] {
            assert!(matches!(
                invoke(&mut engine, name, &[dst, src, 3, 2]),
                Err(Error::GuestAbort(_))
            ));
            assert_eq!(engine.read(dst, 8).unwrap(), [0xcc; 8]);
        }
        for name in ["__memcpy_chk", "__memset_chk"] {
            assert!(matches!(
                invoke(&mut engine, name, &[dst, src, u64::MAX, u64::MAX]),
                Err(Error::Allocation(_))
            ));
        }
        assert!(matches!(
            invoke(&mut engine, "__strcpy_chk", &[dst, src, 2]),
            Err(Error::GuestAbort(_))
        ));
        assert_eq!(engine.read(dst, 8).unwrap(), [0xcc; 8]);
        assert_eq!(
            invoke(&mut engine, "__strcpy_chk", &[dst, src, 3]).unwrap(),
            dst
        );
        assert_eq!(invoke(&mut engine, "__strlen_chk", &[src, 3]).unwrap(), 2);
        assert!(matches!(
            invoke(&mut engine, "__strlen_chk", &[src, 2]),
            Err(Error::GuestAbort(_))
        ));
        assert!(matches!(
            invoke(&mut engine, "__strlen_chk", &[0, 0]),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
        assert_eq!(
            invoke(&mut engine, "__memcpy_chk", &[dst, src, 3, 3]).unwrap(),
            dst
        );
        assert_eq!(
            invoke(&mut engine, "__memmove_chk", &[dst + 1, dst, 3, 3]).unwrap(),
            dst + 1
        );
        assert_eq!(
            invoke(&mut engine, "__memset_chk", &[dst, 0xff, 3, 3]).unwrap(),
            dst
        );
    }
    #[test]
    fn host_imports_respect_guest_page_permissions_and_resource_limits() {
        let mut engine = Engine::new().unwrap();
        let page = 0x7900_0000;
        engine
            .uc
            .mem_map(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        engine.write(page, b"a\0").unwrap();
        engine
            .uc
            .mem_protect(page, crate::PAGE, Prot::READ)
            .unwrap();
        assert!(matches!(
            invoke(&mut engine, "memset", &[page, 0, 1]),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(invoke(&mut engine, "memset", &[page, 0, 0]).unwrap(), page);
        engine
            .uc
            .mem_protect(page, crate::PAGE, Prot::WRITE)
            .unwrap();
        assert!(matches!(
            invoke(&mut engine, "strlen", &[page]),
            Err(Error::Unicorn(uc_error::READ_PROT))
        ));
        assert!(matches!(
            invoke(&mut engine, "memcpy", &[page, page, MAX_BYTES + 1]),
            Err(Error::Allocation(_))
        ));
        assert!(matches!(
            invoke(&mut engine, "memset", &[u64::MAX, 0, 1]),
            Err(Error::Allocation(_))
        ));
    }
    #[test]
    fn real_arm64_imports_return_destination_lengths_and_c_int_comparison_results() {
        let mut engine = Engine::new().unwrap();
        let src = bytes(&mut engine, b"ab\0");
        let dst = bytes(&mut engine, &[0xcc; 8]);
        let other = bytes(&mut engine, b"ac\0");
        for (name, args, expected) in [
            ("memcpy", [dst, src, 3, 0], dst),
            ("strcpy", [dst, src, 0, 0], dst),
            ("strlen", [src, 0, 0, 0], 2),
            ("strcmp", [src, other, 0, 0], u64::from(u32::MAX)),
            ("memcmp", [src, other, 3, 0], u64::from(u32::MAX)),
        ] {
            let function = engine.import_stub(name).unwrap();
            engine.uc.reg_write(RegisterARM64::X20, function).unwrap();
            for (i, value) in args.into_iter().enumerate() {
                engine
                    .uc
                    .reg_write(crate::reg_x(21 + i as u32), value)
                    .unwrap();
            }
            let words = [
                0xa9bf_7bfd,
                0xaa15_03e0,
                0xaa16_03e1,
                0xaa17_03e2,
                0xaa18_03e3,
                0xd63f_0280,
                0xaa00_03f3,
                0xd280_00c0,
                0xf2a0_0020,
                0xa8c1_7bfd,
                0xd65f_03c0,
            ];
            let base = engine.words_stub(&words).unwrap();
            engine.export("JNI_OnLoad", base);
            engine
                .run_onload(&Module {
                    name: "libc-memory.so".into(),
                    base,
                    size: 44,
                })
                .unwrap();
            assert_eq!(engine.uc.reg_read(RegisterARM64::X19).unwrap(), expected);
        }
    }
}
