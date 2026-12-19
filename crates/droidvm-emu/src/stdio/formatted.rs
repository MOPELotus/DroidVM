//! Bounded byte formatting for AAPCS64.
use crate::{Engine, Error, RegisterARM64};

pub(super) const LIMIT: usize = 16 * 1024 * 1024;
const FP_REGISTERS: [RegisterARM64; 8] = [
    RegisterARM64::D0,
    RegisterARM64::D1,
    RegisterARM64::D2,
    RegisterARM64::D3,
    RegisterARM64::D4,
    RegisterARM64::D5,
    RegisterARM64::D6,
    RegisterARM64::D7,
];

fn budget() -> Error {
    Error::Allocation("printf output budget exceeded".into())
}

pub(super) fn string(
    engine: &Engine,
    mut address: u64,
    limit: usize,
    precision: Option<usize>,
) -> Result<Vec<u8>, Error> {
    let mut result = Vec::new();
    let maximum = precision.unwrap_or(limit + 1).min(limit + 1);
    while result.len() < maximum {
        let page = crate::PAGE - address % crate::PAGE;
        let count = (page as usize).min(maximum - result.len());
        let bytes = engine.read(address, count)?;
        if let Some(end) = bytes.iter().position(|&b| b == 0) {
            result.extend_from_slice(&bytes[..end]);
            return Ok(result);
        }
        if count > limit - result.len() {
            return Err(budget());
        }
        result.extend(bytes);
        if result.len() == maximum {
            break;
        }
        address = address.checked_add(count as u64).ok_or_else(budget)?;
    }
    Ok(result)
}

#[derive(Default)]
struct RegisterArea {
    top: u64,
    offset: i32,
}

// Keep all cursor updates local to this invocation.
pub(super) struct Arguments {
    gp_register: u32,
    fp_register: usize,
    stack: u64,
    gp_area: RegisterArea,
    fp_area: RegisterArea,
}

/// Bionic `vfprintf.cpp` length modifiers, in the order they can appear.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Length {
    Default,
    Char,
    Short,
    Long,
    LongLong,
    MaxInt,
    PointerInt,
    SizeInt,
}

// LP64: intmax_t, ptrdiff_t and size_t are all 64-bit, so those modifiers
// only differ from `long` in name.
fn signed_word(value: u64, length: Length) -> i64 {
    match length {
        Length::Short => i64::from(value as i16),
        Length::Char => i64::from(value as i8),
        Length::Default => i64::from(value as i32),
        Length::Long | Length::LongLong | Length::MaxInt | Length::PointerInt | Length::SizeInt => {
            value as i64
        }
    }
}

fn unsigned_word(value: u64, length: Length) -> u64 {
    match length {
        Length::Short => u64::from(value as u16),
        Length::Char => u64::from(value as u8),
        Length::Default => u64::from(value as u32),
        Length::Long | Length::LongLong | Length::MaxInt | Length::PointerInt | Length::SizeInt => {
            value
        }
    }
}

fn invalid() -> Error {
    Error::UnsupportedImport("stdio invalid AArch64 argument area".into())
}

impl RegisterArea {
    fn next_slot(&mut self, stride: i32) -> Result<Option<u64>, Error> {
        if self.offset >= 0 {
            return Ok(None);
        }
        // AAPCS64 aligns the end of both register save areas to 16 bytes.
        if self.offset < -8 * stride || self.offset % stride != 0 || self.top % 16 != 0 {
            return Err(invalid());
        }
        let address = self
            .top
            .checked_add_signed(i64::from(self.offset))
            .filter(|&address| address != 0)
            .ok_or_else(invalid)?;
        self.offset += stride;
        Ok(Some(address))
    }
}

impl Arguments {
    pub(super) fn new(engine: &Engine, first: u32, list: bool) -> Result<Self, Error> {
        if !list {
            return Ok(Self {
                gp_register: first,
                fp_register: 0,
                stack: engine.uc.reg_read(RegisterARM64::SP)?,
                gp_area: RegisterArea::default(),
                fp_area: RegisterArea::default(),
            });
        }
        let address = engine.reg(first)?;
        if address == 0 || address % 8 != 0 {
            return Err(invalid());
        }
        let layout = engine.read(address, 32)?;
        Ok(Self {
            gp_register: 8,
            fp_register: FP_REGISTERS.len(),
            stack: u64::from_le_bytes(layout[..8].try_into().unwrap()),
            gp_area: RegisterArea {
                top: u64::from_le_bytes(layout[8..16].try_into().unwrap()),
                offset: i32::from_le_bytes(layout[24..28].try_into().unwrap()),
            },
            fp_area: RegisterArea {
                top: u64::from_le_bytes(layout[16..24].try_into().unwrap()),
                offset: i32::from_le_bytes(layout[28..32].try_into().unwrap()),
            },
        })
    }

    pub(super) fn next(&mut self, engine: &Engine) -> Result<u64, Error> {
        if self.gp_register < 8 {
            let value = engine.reg(self.gp_register)?;
            self.gp_register += 1;
            return Ok(value);
        }
        if let Some(slot) = self.gp_area.next_slot(8)? {
            return engine.read_u64(slot);
        }
        self.next_stack(engine)
    }

    fn next_double(&mut self, engine: &Engine) -> Result<f64, Error> {
        let bits = if let Some(&register) = FP_REGISTERS.get(self.fp_register) {
            self.fp_register += 1;
            engine.uc.reg_read(register)?
        } else if let Some(slot) = self.fp_area.next_slot(16)? {
            engine.read_u64(slot)?
        } else {
            self.next_stack(engine)?
        };
        Ok(f64::from_bits(bits))
    }

    fn next_stack(&mut self, engine: &Engine) -> Result<u64, Error> {
        let slot = self.stack;
        if slot == 0 || slot % 8 != 0 {
            return Err(invalid());
        }
        self.stack = slot.checked_add(8).ok_or_else(invalid)?;
        engine.read_u64(slot)
    }
}

fn hexadecimal_float(value: f64) -> String {
    let bits = value.to_bits();
    let biased_exponent = ((bits >> 52) & 0x7ff) as i32;
    let fraction = bits & ((1 << 52) - 1);
    let leading = u8::from(biased_exponent != 0);
    let exponent = if value == 0.0 {
        0
    } else {
        biased_exponent.max(1) - 1023
    };
    let sign = if value.is_sign_negative() { "-" } else { "" };
    if fraction == 0 {
        format!("{sign}0x{leading}p{exponent:+}")
    } else {
        let fraction = format!("{fraction:013x}");
        let fraction = fraction.trim_end_matches('0');
        format!("{sign}0x{leading}.{fraction}p{exponent:+}")
    }
}

pub(crate) fn float(value: f64, spec: u8) -> String {
    let mut output = if value.is_nan() {
        if value.is_sign_negative() {
            "-nan".into()
        } else {
            "nan".into()
        }
    } else if !value.is_finite() || spec.eq_ignore_ascii_case(&b'f') {
        format!("{value:.6}")
    } else if spec.eq_ignore_ascii_case(&b'a') {
        hexadecimal_float(value)
    } else {
        let general = spec.eq_ignore_ascii_case(&b'g');
        let precision = if general { 5 } else { 6 };
        let scientific = format!("{value:.precision$e}");
        let (mantissa, exponent) = scientific.split_once('e').unwrap();
        let exponent: i32 = exponent.parse().unwrap();
        if general && (-4..6).contains(&exponent) {
            let decimals = (5 - exponent) as usize;
            let fixed = format!("{value:.decimals$}");
            if decimals == 0 {
                fixed
            } else {
                fixed.trim_end_matches('0').trim_end_matches('.').into()
            }
        } else {
            let mantissa = if general {
                mantissa.trim_end_matches('0').trim_end_matches('.')
            } else {
                mantissa
            };
            format!("{mantissa}e{exponent:+03}")
        }
    };
    if spec.is_ascii_uppercase() {
        output.make_ascii_uppercase();
    }
    output
}

fn trailing_percent() -> Error {
    Error::UnsupportedImport("printf trailing %".into())
}

pub(super) fn decimal(
    format: &mut std::iter::Peekable<impl Iterator<Item = u8>>,
) -> Result<usize, Error> {
    let mut value = 0;
    while let Some(digit) = format.next_if(u8::is_ascii_digit) {
        value = value * 10 + usize::from(digit - b'0');
        if value > LIMIT {
            return Err(budget());
        }
    }
    Ok(value)
}

struct Conversion {
    left: bool,
    zero: bool,
    width: usize,
    precision: Option<usize>,
    length: Length,
    spec: u8,
}

impl Conversion {
    fn parse(format: &mut std::iter::Peekable<impl Iterator<Item = u8>>) -> Result<Self, Error> {
        let (mut left, mut zero) = (false, false);
        while let Some(flag) = format.next_if(|byte| matches!(byte, b'-' | b'0')) {
            left |= flag == b'-';
            zero |= flag == b'0';
        }
        let width = decimal(format)?;
        let precision = if format.next_if_eq(&b'.').is_some() {
            Some(decimal(format)?)
        } else {
            None
        };
        let mut length = Length::Default;
        let mut spec = format.next().ok_or_else(trailing_percent)?;
        loop {
            let next = match spec {
                b'l' => {
                    if length == Length::Long {
                        Length::LongLong
                    } else {
                        Length::Long
                    }
                }
                b'h' => {
                    if length == Length::Short {
                        Length::Char
                    } else {
                        Length::Short
                    }
                }
                b'j' => Length::MaxInt,
                b't' => Length::PointerInt,
                b'z' => Length::SizeInt,
                b'q' => Length::LongLong,
                _ => break,
            };
            length = next;
            spec = format.next().ok_or_else(trailing_percent)?;
        }
        Ok(Self {
            left,
            zero,
            width,
            precision,
            length,
            spec,
        })
    }

    fn render(
        &self,
        engine: &Engine,
        args: &mut Arguments,
        limit: usize,
    ) -> Result<Vec<u8>, Error> {
        let Self {
            spec,
            length,
            precision,
            ..
        } = *self;
        let mut bytes = match spec {
            b'%' => vec![b'%'],
            b's' => match args.next(engine)? {
                0 => b"(null)".to_vec(),
                address => string(engine, address, limit, precision)?,
            },
            b'c' if length == Length::Default => vec![args.next(engine)? as u8],
            b'd' | b'i' => signed_word(args.next(engine)?, length)
                .to_string()
                .into_bytes(),
            b'u' => unsigned_word(args.next(engine)?, length)
                .to_string()
                .into_bytes(),
            b'x' | b'X' => {
                let unsigned = unsigned_word(args.next(engine)?, length);
                if spec == b'x' {
                    format!("{unsigned:x}").into_bytes()
                } else {
                    format!("{unsigned:X}").into_bytes()
                }
            }
            b'p' => format!("{:#x}", args.next(engine)?).into_bytes(),
            b'f' | b'F' | b'e' | b'E' | b'g' | b'G' | b'a' | b'A'
                if matches!(length, Length::Default | Length::Long) && precision.is_none() =>
            {
                float(args.next_double(engine)?, spec).into_bytes()
            }
            other => {
                return Err(Error::UnsupportedImport(format!(
                    "printf format specifier {:?}",
                    char::from(other)
                )))
            }
        };
        if let (b's', Some(precision)) = (spec, precision) {
            bytes.truncate(precision);
        }
        Ok(bytes)
    }

    fn append(&self, output: &mut Vec<u8>, mut bytes: Vec<u8>, limit: usize) -> Result<(), Error> {
        let integer = matches!(self.spec, b'd' | b'i' | b'u' | b'x' | b'X');
        let numeric = integer || !matches!(self.spec, b's' | b'c' | b'%');
        let prefix = if numeric && bytes.starts_with(b"-") {
            1
        } else if self.spec == b'p' && bytes.starts_with(b"0x") {
            2
        } else {
            0
        };
        let mut zeroes = 0;
        if let Some(precision) = self.precision.filter(|_| integer) {
            if precision == 0 && bytes == b"0" {
                bytes.clear();
            }
            zeroes = precision.saturating_sub(bytes.len() - prefix);
        }
        let size = (bytes.len() + zeroes).max(self.width);
        if size > limit - output.len() {
            return Err(budget());
        }
        let mut spaces = size - bytes.len() - zeroes;
        if self.zero && !self.left && numeric && !(integer && self.precision.is_some()) {
            zeroes += spaces;
            spaces = 0;
        }
        if !self.left {
            output.resize(output.len() + spaces, b' ');
        }
        output.extend_from_slice(&bytes[..prefix]);
        output.resize(output.len() + zeroes, b'0');
        output.extend_from_slice(&bytes[prefix..]);
        if self.left {
            output.resize(output.len() + spaces, b' ');
        }
        Ok(())
    }
}

fn render(engine: &Engine, first: u32, list: bool, limit: usize) -> Result<Vec<u8>, Error> {
    let format = string(engine, engine.reg(first - 1)?, LIMIT, None)?;
    let mut args = Arguments::new(engine, first, list)?;
    let mut output = Vec::new();
    let mut iter = format.into_iter().peekable();
    while let Some(byte) = iter.next() {
        if byte == b'%' {
            let conversion = Conversion::parse(&mut iter)?;
            let bytes = conversion.render(engine, &mut args, limit - output.len())?;
            conversion.append(&mut output, bytes, limit)?;
        } else {
            if output.len() == limit {
                return Err(budget());
            }
            output.push(byte);
        }
    }
    Ok(output)
}

pub(super) fn printf(engine: &mut Engine, list: bool, bounded: bool) -> Result<(), Error> {
    let destination = engine.reg(0)?;
    // sprintf has no guest-supplied capacity. Reserve one byte from the host
    // write budget for its NUL and validate the complete write before copying.
    let (first, limit, capacity) = if bounded {
        (3, LIMIT, Some(engine.reg(1)?))
    } else {
        (2, LIMIT - 1, None)
    };
    let mut output = render(engine, first, list, limit)?;
    let required = output.len() as u64;
    if let Some(capacity) = capacity {
        if capacity == 0 {
            return engine.set_ret(required);
        }
        output.truncate(required.min(capacity - 1) as usize);
    }
    output.push(0);
    engine.write(destination, &output)?;
    engine.set_ret(required)
}
