//! Android 16 SimpleDateFormat.java:830–1012 pattern bytecode compiler.
//! This compiles syntax only; it does not imply formatting support.

/// A Java `IllegalArgumentException` diagnostic from pattern compilation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternError {
    IllegalLetter(u16),
    UnterminatedQuote,
    InvalidIsoZoneLength(usize),
    TooLong,
}

const LETTERS: &[u8] = b"GyMdkHmsSEDFwWahKzZYuXLcbB";
fn letter(c: u16) -> bool {
    (65..=90).contains(&c) || (97..=122).contains(&c)
}
fn encode(out: &mut Vec<u16>, tag: u16, count: usize) -> Result<(), PatternError> {
    if tag == 21 && count >= 4 {
        return Err(PatternError::InvalidIsoZoneLength(count));
    }
    let count = u32::try_from(count).map_err(|_| PatternError::TooLong)?;
    if count < 255 {
        out.push((tag << 8) | count as u16);
    } else {
        out.extend([(tag << 8) | 0xff, (count >> 16) as u16, count as u16]);
    }
    Ok(())
}
fn literal(out: &mut Vec<u16>, units: &[u16]) -> Result<(), PatternError> {
    if units.len() == 1 && units[0] < 128 {
        out.push((100 << 8) | units[0]);
    } else {
        encode(out, 101, units.len())?;
        out.extend_from_slice(units);
    }
    Ok(())
}

/// Compile Java UTF-16 code units to Android's tagged char[] representation.
/// All Android pattern letters are accepted; no locale or host state is read.
pub fn compile(pattern: &[u16]) -> Result<Vec<u16>, PatternError> {
    if pattern.len() > i32::MAX as usize {
        return Err(PatternError::TooLong);
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < pattern.len() {
        let c = pattern[i];
        if c == 39 {
            i += 1;
            if pattern.get(i) == Some(&39) {
                out.push((100 << 8) | 0x27);
                i += 1;
                continue;
            }
            let mut quoted = Vec::new();
            loop {
                let Some(&c) = pattern.get(i) else {
                    return Err(PatternError::UnterminatedQuote);
                };
                i += 1;
                if c == 39 {
                    if pattern.get(i) == Some(&39) {
                        quoted.push(39);
                        i += 1;
                    } else {
                        break;
                    }
                } else {
                    quoted.push(c);
                }
            }
            literal(&mut out, &quoted)?;
        } else if letter(c) {
            let tag = LETTERS
                .iter()
                .position(|&x| u16::from(x) == c)
                .ok_or(PatternError::IllegalLetter(c))? as u16;
            let start = i;
            while pattern.get(i) == Some(&c) {
                i += 1;
            }
            encode(&mut out, tag, i - start)?;
        } else if c < 128 {
            out.push((100 << 8) | c);
            i += 1;
        } else {
            let start = i;
            i += 1;
            while pattern.get(i).is_some_and(|&x| x != 39 && !letter(x)) {
                i += 1;
            }
            literal(&mut out, &pattern[start..i])?;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn c(s: &str) -> Result<Vec<u16>, PatternError> {
        compile(&s.encode_utf16().collect::<Vec<_>>())
    }
    #[test]
    fn six_fields() {
        assert_eq!(
            c("yy-MM-dd HH:mm:ss").unwrap(),
            [0x102, 0x642d, 0x202, 0x642d, 0x302, 0x6420, 0x502, 0x643a, 0x602, 0x643a, 0x702]
        );
    }
    #[test]
    fn quoting_and_empty() {
        assert_eq!(c("yyyy-MM-dd'T'HH:mm:ss").unwrap()[5], 0x6454);
        assert_eq!(c("yyyy''MM").unwrap(), [0x104, 0x6427, 0x202]);
        assert_eq!(c("'a''b'").unwrap(), [0x6503, 97, 39, 98]);
        assert_eq!(c("").unwrap(), Vec::<u16>::new());
        assert_eq!(c("''").unwrap(), [0x6427]);
    }
    #[test]
    fn rejects_only_invalid_syntax() {
        assert_eq!(c("yyyy'"), Err(PatternError::UnterminatedQuote));
        assert_eq!(c("q"), Err(PatternError::IllegalLetter(113)));
        assert_eq!(c("XXXX"), Err(PatternError::InvalidIsoZoneLength(4)));
        for &ch in LETTERS {
            assert!(compile(&[u16::from(ch)]).is_ok());
        }
    }
    #[test]
    fn extended_lengths() {
        for count in [254, 255, 256, 65535, 65536] {
            let got = compile(&vec![121; count]).unwrap();
            let expected = if count < 255 {
                vec![0x100 | count as u16]
            } else {
                vec![0x1ff, (count >> 16) as u16, count as u16]
            };
            assert_eq!(got, expected);
        }
    }
    #[test]
    fn utf16_literals_preserve_surrogates_and_contiguous_punctuation() {
        assert_eq!(
            compile(&[0xd800, 45, 0xdc00]).unwrap(),
            [0x6503, 0xd800, 45, 0xdc00]
        );
        assert_eq!(c("'中'").unwrap(), [0x6501, 0x4e2d]);
    }
}
