use super::formatted::{decimal, string, Arguments, LIMIT};
use crate::{Engine, Error};

type Format = std::iter::Peekable<std::vec::IntoIter<u8>>;

fn invalid() -> Error {
    Error::UnsupportedImport("sscanf invalid or unsupported conversion".into())
}

fn space(c: u8) -> bool {
    c.is_ascii_whitespace() || c == 11
}

fn skip_space(rest: &[u8]) -> &[u8] {
    &rest[rest.iter().take_while(|&&c| space(c)).count()..]
}

fn scanset(fmt: &mut Format) -> Result<[bool; 256], Error> {
    let inverted = fmt.next_if_eq(&b'^').is_some();
    let mut set = [inverted; 256];
    // A leading ']' belongs to the set.
    let mut first = fmt.next().ok_or_else(invalid)?;
    loop {
        set[first as usize] = !inverted;
        let next = fmt.next().ok_or_else(invalid)?;
        if next == b']' {
            return Ok(set);
        }
        if next == b'-' && fmt.peek().is_some_and(|&end| end != b']' && end > first) {
            let end = fmt.next().unwrap();
            set[first as usize..=end as usize].fill(!inverted);
            first = end;
        } else {
            first = next;
        }
    }
}

fn integer(bytes: &[u8], spec: u8) -> Option<(usize, u64)> {
    let negative = bytes.first() == Some(&b'-');
    let mut pos = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let digits = &bytes[pos..];
    let hex = matches!(digits, [b'0', b'x' | b'X', ..]);
    let radix = match spec {
        b'x' | b'X' => 16,
        b'i' if hex => 16,
        b'i' if digits.first() == Some(&b'0') => 8,
        b'o' => 8,
        _ => 10,
    };
    if radix == 16 && hex {
        pos += 2;
    }
    let start = pos;
    let mut value = 0u64;
    for &byte in &bytes[pos..] {
        let Some(digit) = char::from(byte).to_digit(radix) else {
            break;
        };
        value = value
            .saturating_mul(radix.into())
            .saturating_add(digit.into());
        pos += 1;
    }
    if pos == start {
        return None;
    }
    if matches!(spec, b'd' | b'i') {
        value = value.min(i64::MAX as u64 + u64::from(negative));
    }
    Some((
        pos,
        if negative {
            value.wrapping_neg()
        } else {
            value
        },
    ))
}

fn float(bytes: &[u8], double: bool) -> Result<Option<(usize, u64)>, Error> {
    let mut pos = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let tail = &bytes[pos..];
    if matches!(tail, [b'0', b'x' | b'X', ..]) {
        return Err(Error::UnsupportedImport("sscanf hexadecimal float".into()));
    }
    if let Some(word) = ["infinity", "inf", "nan"].into_iter().find(|w| {
        tail.get(..w.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(w.as_bytes()))
    }) {
        pos += word.len();
    } else {
        while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
            pos += 1;
        }
        if bytes.get(pos) == Some(&b'.') {
            pos += 1;
            while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
                pos += 1;
            }
        }
        if matches!(bytes.get(pos), Some(b'e' | b'E')) {
            pos += 1;
            pos += usize::from(matches!(bytes.get(pos), Some(b'+' | b'-')));
            while bytes.get(pos).is_some_and(u8::is_ascii_digit) {
                pos += 1;
            }
        }
    }
    let text = std::str::from_utf8(&bytes[..pos]).map_err(|_| invalid())?;
    let bits = if double {
        text.parse::<f64>().ok().map(f64::to_bits)
    } else {
        text.parse::<f32>().ok().map(|f| u64::from(f.to_bits()))
    };
    Ok(bits.map(|value| (pos, value)))
}

struct Field {
    suppress: bool,
    width: usize,
    size: usize,
    spec: u8,
}

impl Field {
    fn parse(fmt: &mut Format) -> Result<Self, Error> {
        let suppress = fmt.next_if_eq(&b'*').is_some();
        let width = decimal(fmt)?;
        let mut spec = fmt.next().ok_or_else(invalid)?;
        let mut single_long = false;
        let size = match spec {
            b'h' if fmt.next_if_eq(&b'h').is_some() => 1,
            b'h' => 2,
            b'l' => {
                single_long = fmt.next_if_eq(&b'l').is_none();
                8
            }
            b'z' | b'j' | b't' => 8,
            _ => 4,
        };
        if size != 4 {
            spec = fmt.next().ok_or_else(invalid)?;
        }
        if matches!(spec, b'X' | b'F' | b'E' | b'G') {
            spec = spec.to_ascii_lowercase();
        }
        match spec {
            b'd' | b'i' | b'o' | b'u' | b'x' | b'n' => (),
            b'c' | b's' | b'[' if size == 4 => (),
            b'f' | b'e' | b'g' if size == 4 || single_long => (),
            _ => return Err(invalid()),
        }
        let width = match (width, spec) {
            (0, b'c') => 1,
            (0, _) => LIMIT,
            _ => width,
        };
        Ok(Self {
            suppress,
            width,
            size,
            spec,
        })
    }

    fn read(
        &self,
        fmt: &mut Format,
        input: &[u8],
        consumed: usize,
    ) -> Result<Option<(usize, Vec<u8>)>, Error> {
        let bytes = &input[..input.len().min(self.width)];
        let number = match self.spec {
            b'n' => Some((0, consumed as u64)),
            b'f' | b'e' | b'g' => float(bytes, self.size == 8)?,
            b'c' | b's' | b'[' => {
                let count = match self.spec {
                    b'c' if bytes.len() < self.width => return Ok(None),
                    b'c' => bytes.len(),
                    b's' => bytes.iter().position(|&c| space(c)).unwrap_or(bytes.len()),
                    _ => {
                        let set = scanset(fmt)?;
                        bytes.iter().take_while(|&&c| set[c as usize]).count()
                    }
                };
                if count == 0 {
                    return Ok(None);
                }
                let mut out = bytes[..count].to_vec();
                if self.spec != b'c' {
                    out.push(0);
                }
                return Ok(Some((count, out)));
            }
            _ => integer(bytes, self.spec),
        };
        Ok(number.map(|(n, value)| (n, value.to_le_bytes()[..self.size].to_vec())))
    }
}

pub(super) fn scan(engine: &mut Engine, list: bool) -> Result<(), Error> {
    let input = string(engine, engine.reg(0)?, LIMIT, None)?;
    let mut fmt = string(engine, engine.reg(1)?, LIMIT, None)?
        .into_iter()
        .peekable();
    let mut args = Arguments::new(engine, 2, list)?;
    let mut rest = input.as_slice();
    let mut assigned = 0;
    while let Some(byte) = fmt.next() {
        if space(byte) {
            rest = skip_space(rest);
        } else if byte != b'%' || fmt.next_if_eq(&b'%').is_some() {
            let Some(next) = rest.strip_prefix(&[byte]) else {
                break;
            };
            rest = next;
        } else {
            let field = Field::parse(&mut fmt)?;
            if !matches!(field.spec, b'c' | b'[' | b'n') {
                rest = skip_space(rest);
            }
            let Some((used, out)) = field.read(&mut fmt, rest, input.len() - rest.len())? else {
                break;
            };
            rest = &rest[used..];
            if !field.suppress {
                let address = args.next(engine)?;
                if address == 0 {
                    return Err(Error::UnsupportedImport("sscanf NULL destination".into()));
                }
                engine.write(address, &out)?;
                assigned += u64::from(field.spec != b'n');
            }
        }
    }
    engine.set_ret(assigned)
}

#[cfg(test)]
mod tests {
    use crate::{stdio, Engine, RegisterARM64::*};

    fn setup(input: &str, format: &str) -> (Engine, u64) {
        let mut e = Engine::new().unwrap();
        let out = e.alloc_data(96, 16).unwrap();
        e.write(out, &[0xaa; 96]).unwrap();
        for (reg, text) in [(X0, input), (X1, format)] {
            let bytes = std::ffi::CString::new(text).unwrap();
            let addr = e
                .alloc_data(bytes.as_bytes_with_nul().len() as u64, 1)
                .unwrap();
            e.write(addr, bytes.as_bytes_with_nul()).unwrap();
            e.uc.reg_write(reg, addr).unwrap();
        }
        for (i, r) in [X2, X3, X4, X5, X6, X7].into_iter().enumerate() {
            e.uc.reg_write(r, out + 16 * i as u64).unwrap();
        }
        (e, out)
    }

    fn check(input: &str, fmt: &str, count: u64, values: &[&[u8]]) {
        let (mut e, out) = setup(input, fmt);
        assert!(stdio::supports("sscanf"));
        stdio::call(&mut e, "sscanf").unwrap();
        assert_eq!(e.reg(0).unwrap(), count, "{fmt}");
        let mut expected = [0xaa; 96];
        for (slot, value) in expected.chunks_mut(16).zip(values) {
            slot[..value.len()].copy_from_slice(value);
        }
        assert_eq!(e.read(out, 96).unwrap(), expected, "{fmt}");
    }

    #[test]
    fn integers_and_count() {
        check(
            "aF01 -2 0x10 077",
            "%2hhx%2hhx%hd %li%o%n",
            5,
            &[
                &[175],
                &[1],
                &(-2i16).to_le_bytes(),
                &16u64.to_le_bytes(),
                &63u32.to_le_bytes(),
                &16u32.to_le_bytes(),
            ],
        );
        check(
            "-1 2 3 4 5 ff",
            "%lld%zu%jd%ti%u%x",
            6,
            &[
                &[255; 8],
                &2u64.to_le_bytes(),
                &3u64.to_le_bytes(),
                &4u64.to_le_bytes(),
                &5u32.to_le_bytes(),
                &255u32.to_le_bytes(),
            ],
        );
    }

    #[test]
    fn strings_and_matching() {
        check(
            " \t -7%abc,DEF!",
            "%c%d%%%[a-z],%[^!]!",
            4,
            &[b" ", &(-7i32).to_le_bytes(), b"abc\0", b"DEF\0"],
        );
        check(
            "12fooXX 1.25e1",
            "%*d%3s%*2c %f",
            2,
            &[b"foo\0", &12.5f32.to_le_bytes()],
        );
        check("9?", "%d!%s", 1, &[&9u32.to_le_bytes()]);
        check("xx", "%d", 0, &[]);
        check("", "%s", 0, &[]);
        check("ab", "%c%2c", 1, &[b"a"]);
    }

    #[test]
    fn list_uses_pointer_slots_then_stack() {
        let (mut e, out) = setup("1.5 -3", "%lg%d");
        let list = e.alloc_data(64, 16).unwrap();
        for (offset, value) in [(0, list + 48), (8, list + 48), (40, out), (48, out + 16)] {
            e.write_u64(list + offset, value).unwrap();
        }
        e.write(list + 24, &(-8i32).to_le_bytes()).unwrap();
        e.uc.reg_write(X2, list).unwrap();
        assert!(stdio::supports("vsscanf"));
        stdio::call(&mut e, "vsscanf").unwrap();
        assert_eq!(e.reg(0).unwrap(), 2);
        assert_eq!(e.read_u64(out).unwrap(), 1.5f64.to_bits());
        assert_eq!(e.read(out + 16, 4).unwrap(), (-3i32).to_le_bytes());
    }

    #[test]
    fn validates_entire_destination() {
        let (mut e, _) = setup("a", "%s");
        let page = 0x7900_0000;
        e.uc.mem_map(page, crate::PAGE, crate::Prot::READ | crate::Prot::WRITE)
            .unwrap();
        let end = page + crate::PAGE - 1;
        e.write(end, &[42]).unwrap();
        for addr in [0, end] {
            e.uc.reg_write(X2, addr).unwrap();
            assert!(stdio::call(&mut e, "sscanf").is_err());
            assert_eq!(e.read(end, 1).unwrap(), [42]);
        }
    }
}
