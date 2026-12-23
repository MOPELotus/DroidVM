use crate::{
    java::{
        builder,
        bytecode::{jni_new, Register},
        native_methods,
    },
    Engine, Error,
};
use std::fmt::Write;

pub(in crate::java) fn declared(
    e: &Engine,
    class: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if class != "java/lang/String"
        || !matches!(name, "valueOf" | "copyValueOf")
        || native_methods::string_flags(name, desc) != Some(9)
    {
        return Ok(false);
    }
    if !e.java_methods.classes.get(class).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod("unverified String character factory".into()));
    }
    Ok(true)
}
pub(super) fn invoke(e: &mut Engine, desc: &str, args: &[Register]) -> Result<u64, Error> {
    use Register::{Reference, Word};
    let wide = |lo: u32, hi: u32| u64::from(lo) | (u64::from(hi) << 32);
    let text = match (desc, args) {
        ("(I)Ljava/lang/String;", [Word(i)]) => (*i as i32).to_string(),
        ("(J)Ljava/lang/String;", [Word(l), Word(h)]) => (wide(*l, *h) as i64).to_string(),
        ("(Z)Ljava/lang/String;", [Word(b)]) => {
            return e.intern_utf16_string(
                &if *b == 0 { "false" } else { "true" }
                    .encode_utf16()
                    .collect::<Vec<_>>(),
            )
        }
        ("(C)Ljava/lang/String;", [Word(c)]) => return e.new_utf16_string(&[*c as u16]),
        ("(Ljava/lang/Object;)Ljava/lang/String;", [Reference(0) | Word(0)]) => {
            return e.intern_utf16_string(&[110, 117, 108, 108])
        }
        ("(Ljava/lang/Object;)Ljava/lang/String;", [Reference(id)]) => {
            return builder::object_string(e, *id)
        }
        ("([C)Ljava/lang/String;", [Reference(id)]) => {
            let units = jni_new::chars(e, *id, None)?;
            return e.new_utf16_string(&units);
        }
        ("([CII)Ljava/lang/String;", [Reference(id), Word(start), Word(len)]) => {
            let units = jni_new::chars(e, *id, Some((*start, *len)))?;
            return e.new_utf16_string(&units);
        }
        ("(F)Ljava/lang/String;", [Word(bits)]) => float_text(*bits),
        ("(D)Ljava/lang/String;", [Word(l), Word(h)]) => {
            floating(f64::from_bits(wide(*l, *h)), false)
        }
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid String.valueOf arguments".into(),
            ))
        }
    };
    e.new_string(&text)
}

// Android 16 Float.java:307–309 is shared by String.valueOf and XML attributes.
pub(in crate::java) fn float_text(bits: u32) -> String {
    floating(f64::from(f32::from_bits(bits)), true)
}

fn floating(x: f64, single: bool) -> String {
    if x.is_nan() {
        return "NaN".into();
    }
    let sign = if x.is_sign_negative() { "-" } else { "" };
    let x = x.abs();
    if x.is_infinite() {
        return format!("{sign}Infinity");
    }
    if x == 0.0 {
        return format!("{sign}0.0");
    }
    let (mut digits, exp) = if single {
        float_digits(x as f32)
    } else {
        double_digits(x)
    };
    while digits.ends_with('0') {
        digits.pop();
    }
    let mut out = String::from(sign);
    let scientific = !(-3..7).contains(&exp);
    let point = if scientific { 1 } else { exp + 1 };
    if point <= 0 {
        out.push_str("0.");
        out.extend(std::iter::repeat_n('0', (-point) as usize));
        out.push_str(&digits);
    } else {
        let n = point as usize;
        while digits.len() <= n {
            digits.push('0');
        }
        digits.insert(n, '.');
        out.push_str(&digits);
    }
    if scientific {
        out.push('E');
        out.push_str(&exp.to_string());
    }
    out
}

// FloatToDecimal chooses the closest shortest round-trip decimal, considering
// two significant digits even when a single digit would suffice.
fn float_digits(x: f32) -> (String, i32) {
    for p in 1..=8 {
        let s = format!("{x:.p$e}");
        let rounded = s.parse::<f32>().unwrap();
        if rounded.to_bits() == x.to_bits() {
            let (d, e) = s.split_once('e').unwrap();
            return (d.replace('.', ""), e.parse().unwrap());
        }
        // FloatToDecimal.java:259–307. Normal powers of two have an
        // asymmetric rounding interval. The nearest decimal can lie below
        // it even when the next larger decimal of this precision fits.
        if rounded < x && x.to_bits().trailing_zeros() >= 23 {
            let (d, e) = s.split_once('e').unwrap();
            let exponent = e.parse::<i32>().unwrap() - p as i32;
            let upper = d.replace('.', "").parse::<u32>().unwrap() + 1;
            if format!("{upper}e{exponent}").parse::<f32>() == Ok(x) {
                let digits = upper.to_string();
                return (digits, exponent + upper.ilog10() as i32);
            }
        }
    }
    unreachable!("nine significant digits suffice for binary32")
}

// FloatingDecimal.dtoa uses a strict half-ULP stopping interval and halves
// the margin at powers of two. Scale both quantities by the same power of
// ten so all digit extraction and midpoint comparisons are exact.
fn scaled(mut n: u64, power: i32) -> String {
    const BASE: u64 = 1_000_000_000;
    let mut limbs = vec![n % BASE];
    n /= BASE;
    if n != 0 {
        limbs.push(n);
    }
    let factor = if power < 0 { 5 } else { 2 };
    for _ in 0..power.unsigned_abs() {
        let mut carry = 0;
        for v in &mut limbs {
            let t = *v * factor + carry;
            *v = t % BASE;
            carry = t / BASE;
        }
        if carry != 0 {
            limbs.push(carry);
        }
    }

    let mut s = limbs.pop().unwrap().to_string();
    for v in limbs.iter().rev() {
        write!(s, "{v:09}").unwrap();
    }
    s
}

fn double_digits(x: f64) -> (String, i32) {
    let bits = x.to_bits();
    let biased = (bits >> 52) as i32;
    let mantissa = (bits & ((1 << 52) - 1)) | (u64::from(biased != 0) << 52);
    let binary = biased.max(1) - 1023 - 52;
    let exponent = binary + mantissa.ilog2() as i32;
    // FloatingDecimal's developLongDigits fast path for exact integers.
    if (0..=62).contains(&exponent) && x.fract() == 0.0 {
        let shift = (exponent - 54).max(0) as u32;
        let scale = 10_u64.pow((1_u64 << shift).ilog10());
        let digits = ((x as u64 + scale / 2) / scale * scale).to_string();
        return (digits.clone(), digits.len() as i32 - 1);
    }
    let extra = if mantissa.is_power_of_two() { 2 } else { 1 };
    let power = binary - extra;
    let exact = scaled(mantissa << extra, power);
    let margin = scaled(1, power);
    let mut exp = exact.len() as i32 - 1 + power.min(0);
    let mut prefix = 0_u64;
    for (i, d) in exact.bytes().enumerate() {
        prefix = 10 * prefix + u64::from(d - b'0');
        let tail = &exact[i + 1..];
        if tail.is_empty() {
            break;
        }
        if i == 0 && !(-3..8).contains(&exp) {
            continue;
        }
        let low = less(tail, &margin);
        let high = less(&complement(tail), &margin);
        if low || high {
            let round_up = tail.starts_with('5')
                && (prefix % 2 == 1 || tail[1..].contains(|c| c != '0'))
                || tail.as_bytes()[0] > b'5';
            if high && (!low || round_up) {
                prefix += 1;
                if prefix.ilog10() > i as u32 {
                    exp += 1;
                }
            }
            break;
        }
    }
    (prefix.to_string(), exp)
}
fn less(a: &str, b: &str) -> bool {
    let a = a.trim_start_matches('0');
    (a.len(), a) < (b.len(), b)
}
fn complement(tail: &str) -> String {
    let mut carry = 1;
    let mut bytes = tail.as_bytes().to_vec();
    for d in bytes.iter_mut().rev() {
        let t = b'9' - *d + carry;
        *d = b'0' + t % 10;
        carry = t / 10;
    }
    if carry != 0 {
        bytes.insert(0, b'1');
    }
    String::from_utf8(bytes).unwrap()
}

#[cfg(test)]
mod tests {
    #[test]
    fn java_float_uses_the_shortest_decimal_inside_an_asymmetric_interval() {
        for (bits, expected) in [
            (0x0f80_0000, "1.2621775E-29"),
            (0x6b00_0000, "1.5474251E26"),
            (0x6c80_0000, "1.2379401E27"),
        ] {
            assert_eq!(super::float_text(bits), expected);
            assert_eq!(
                super::float_text(bits | 0x8000_0000),
                format!("-{expected}")
            );
        }
    }
}
