//! Android 16 `StringFactory.newStringFromBytes` with a named charset.
//! These constructors use standard UTF-8, independent of JNI modified UTF-8.
use crate::Error;

const REPLACEMENT: u16 = 0xfffd;
use crate::strings::MAX_UNITS;

fn unavailable() -> Error {
    Error::JavaLinkingUnavailable("unsupported StringFactory charset or alias".into())
}

fn limit() -> Error {
    Error::InvalidJavaString("decoded string exceeds VM resource limit".into())
}

pub(in crate::java) fn decode(input: &[u8], charset: &[u16]) -> Result<Vec<u16>, Error> {
    // Charset names ignore ASCII case. No lossy conversion, trimming or
    // punctuation folding: aliases require separate evidence from Android ICU.
    let mut name = [0; 10];
    let name = name.get_mut(..charset.len()).ok_or_else(unavailable)?;
    for (&unit, byte) in charset.iter().zip(name.iter_mut()) {
        *byte = u8::try_from(unit)
            .map_err(|_| unavailable())?
            .to_ascii_uppercase();
    }
    let name = &*name;
    let mut output = Vec::new();
    match name {
        b"UTF-8" => {
            // Each UTF-16 unit needs at least one and at most three input bytes.
            if input.len() > MAX_UNITS * 3 {
                return Err(limit());
            }
            output
                .try_reserve_exact(input.len().min(MAX_UNITS))
                .map_err(|_| limit())?;
            utf8(input, &mut output)?;
        }
        b"US-ASCII" | b"ISO-8859-1" => {
            if input.len() > MAX_UNITS {
                return Err(limit());
            }
            output.try_reserve_exact(input.len()).map_err(|_| limit())?;
            let ascii = name == b"US-ASCII";
            for &byte in input {
                output.push(if ascii && !byte.is_ascii() {
                    REPLACEMENT
                } else {
                    u16::from(byte)
                });
            }
        }
        b"UTF-16" | b"UTF-16LE" | b"UTF-16BE" => {
            // Charset.java: only UTF-16 consumes an initial BOM. Without it,
            // UTF-16 defaults to big-endian. Fixed byte orders preserve marks.
            let (bytes, little) = match (name, input) {
                (b"UTF-16", [0xff, 0xfe, rest @ ..]) => (rest, true),
                (b"UTF-16", [0xfe, 0xff, rest @ ..]) => (rest, false),
                _ => (input, name == b"UTF-16LE"),
            };
            utf16(bytes, little, &mut output)?;
        }
        _ => return Err(unavailable()),
    }
    Ok(output)
}

// ART android-16.0.0_r1 runtime/native/java_lang_StringFactory.cc:122.
// Each maximal subpart yields one replacement. On a bad continuation the
// current byte remains available to begin the next sequence.
fn utf8(mut input: &[u8], output: &mut Vec<u16>) -> Result<(), Error> {
    'next: while let Some((&first, rest)) = input.split_first() {
        input = rest;
        if output.len() == MAX_UNITS {
            return Err(limit());
        }
        let needed = match first {
            0..=0x7f => {
                output.push(u16::from(first));
                continue;
            }
            0xc2..=0xdf => 1,
            0xe0..=0xef => 2,
            0xf0..=0xf4 => 3,
            _ => {
                output.push(REPLACEMENT);
                continue;
            }
        };
        let mut scalar = u32::from(first & (0x3f >> needed));
        let mut valid = match first {
            0xe0 => 0xa0..=0xbf,
            0xed => 0x80..=0x9f,
            0xf0 => 0x90..=0xbf,
            0xf4 => 0x80..=0x8f,
            _ => 0x80..=0xbf,
        };
        for _ in 0..needed {
            let Some((&byte, rest)) = input.split_first().filter(|(b, _)| valid.contains(*b))
            else {
                output.push(REPLACEMENT);
                continue 'next;
            };
            input = rest;
            scalar = (scalar << 6) | u32::from(byte & 63);
            valid = 0x80..=0xbf;
        }
        if scalar < 0x1_0000 {
            output.push(scalar as u16);
        } else {
            if output.len() + 2 > MAX_UNITS {
                return Err(limit());
            }
            let pair = scalar - 0x1_0000;
            output.push(0xd800 | (pair >> 10) as u16);
            output.push(0xdc00 | (pair & 0x3ff) as u16);
        }
    }
    Ok(())
}

// Android Charset.decode uses CharsetDecoderICU with REPLACE. See ICU
// ucnv_u16.cpp, _UTF16BEToUnicodeWithOffsets and _UTF16LEToUnicodeWithOffsets.
// An invalid second unit is retried. At end of input the buffered high
// surrogate plus an optional first byte of the next unit are one truncation.
fn utf16(mut bytes: &[u8], little: bool, output: &mut Vec<u16>) -> Result<(), Error> {
    if bytes.len() / 2 > MAX_UNITS {
        return Err(limit());
    }
    output
        .try_reserve_exact(bytes.len().div_ceil(2).min(MAX_UNITS))
        .map_err(|_| limit())?;
    let read = if little {
        u16::from_le_bytes
    } else {
        u16::from_be_bytes
    };
    while let [a, b, rest @ ..] = bytes {
        let unit = read([*a, *b]);
        bytes = rest;
        match unit {
            0xd800..=0xdbff => {
                let [c, d, after @ ..] = bytes else {
                    output.push(REPLACEMENT);
                    return Ok(());
                };
                let next = read([*c, *d]);
                if (0xdc00..=0xdfff).contains(&next) {
                    output.extend([unit, next]);
                    bytes = after;
                } else {
                    output.push(REPLACEMENT);
                }
            }
            0xdc00..=0xdfff => output.push(REPLACEMENT),
            _ => output.push(unit),
        }
    }
    if !bytes.is_empty() {
        if output.len() == MAX_UNITS {
            return Err(limit());
        }
        output.push(REPLACEMENT);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(input: &[u8], charset: &str) -> Vec<u16> {
        decode(input, &charset.encode_utf16().collect::<Vec<_>>()).unwrap()
    }

    #[test]
    fn utf8_preserves_nul_bom_scalar_boundaries_and_supplementary_pairs() {
        let text =
            "\u{feff}\0\u{7f}\u{80}\u{7ff}\u{800}\u{d7ff}\u{e000}\u{ffff}\u{10000}😀\u{10ffff}";
        assert_eq!(
            read(text.as_bytes(), "uTf-8"),
            text.encode_utf16().collect::<Vec<_>>()
        );
        assert_eq!(read(&[], "UTF-8"), Vec::<u16>::new());
    }

    #[test]
    fn utf8_replaces_each_maximal_subpart_without_swallowing_the_next_starter() {
        let r = REPLACEMENT;
        let cases: &[(&[u8], &[u16])] = &[
            // ART's documented maximal-subpart example.
            (
                &[65, 0xc0, 0xaf, 65, 0xf4, 0x80, 0x80, 65],
                &[65, r, r, 65, r, 65],
            ),
            (&[0xc0, 0x80, 0xc1, 0xbf], &[r, r, r, r]),
            (&[0xe0, 0x9f, 0xbf], &[r, r, r]),
            (&[0xed, 0xa0, 0x80], &[r, r, r]),
            (&[0xf0, 0x8f, 0xbf, 0xbf], &[r, r, r, r]),
            (&[0xf4, 0x90, 0x80, 0x80], &[r, r, r, r]),
            (&[0xff, 0xf5, 0x80], &[r, r, r]),
            (&[0xe1, 0x81, 0xc2, 0xa9], &[r, 0xa9]),
            (&[0xe0, 0xa0, 0x80, 0xed, 0x9f, 0xbf], &[0x800, 0xd7ff]),
            (&[0xc2], &[r]),
            (&[0xe1, 0x80], &[r]),
            (&[0xf0, 0x90, 0x80], &[r]),
        ];
        for &(input, expected) in cases {
            assert_eq!(read(input, "UTF-8"), expected, "{input:x?}");
        }
    }

    #[test]
    fn ascii_and_latin1_distinguish_every_high_byte() {
        let input: Vec<_> = (0..=u8::MAX).collect();
        let latin = read(&input, "iso-8859-1");
        let ascii = read(&input, "us-ascii");
        assert_eq!(latin, (0..=255_u16).collect::<Vec<_>>());
        assert_eq!(&ascii[..128], &latin[..128]);
        assert_eq!(&ascii[128..], &[REPLACEMENT; 128]);
    }

    #[test]
    fn utf16_only_auto_detects_a_bom_in_the_unsuffixed_encoding() {
        let le = [0xff, 0xfe, 65, 0, 0xff, 0xfe];
        let be = [0xfe, 0xff, 0, 65, 0xfe, 0xff];
        assert_eq!(read(&le, "UTF-16"), [65, 0xfeff]);
        assert_eq!(read(&be, "UTF-16"), [65, 0xfeff]);
        assert_eq!(read(&be[2..], "UTF-16"), [65, 0xfeff]);
        assert_eq!(read(&le, "UTF-16LE"), [0xfeff, 65, 0xfeff]);
        assert_eq!(read(&be, "utf-16be"), [0xfeff, 65, 0xfeff]);
        assert_eq!(read(&le, "UTF-16BE"), [0xfffe, 0x4100, 0xfffe]);
        assert_eq!(read(&be[..2], "UTF-16"), Vec::<u16>::new());
    }

    #[test]
    fn utf16_retries_a_non_trail_unit_and_combines_a_truncated_tail() {
        let r = REPLACEMENT;
        for (name, little) in [("UTF-16BE", false), ("UTF-16LE", true)] {
            let encode = if little {
                u16::to_le_bytes
            } else {
                u16::to_be_bytes
            };
            let units = [0xd800, 65, 0xdc00, 0xd801, 0xd83d, 0xde00];
            let mut bytes: Vec<_> = units.into_iter().flat_map(encode).collect();
            assert_eq!(read(&bytes, name), [r, 65, r, r, 0xd83d, 0xde00]);
            bytes.push(0x80);
            assert_eq!(read(&bytes, name), [r, 65, r, r, 0xd83d, 0xde00, r]);
            let mut tail = encode(0xd800).to_vec();
            assert_eq!(read(&tail, name), [r]);
            tail.push(0x80);
            assert_eq!(read(&tail, name), [r]);
            assert_eq!(read(&[0xff], name), [r]);
        }
    }

    #[test]
    fn unknown_aliases_and_invalid_names_fail_even_for_empty_inputs() {
        for name in [
            "",
            "UTF8",
            "UTF-8 ",
            "UTF-8\0",
            "UTF_16",
            "windows-1252",
            "UTF-☃",
        ] {
            let units: Vec<_> = name.encode_utf16().collect();
            assert!(matches!(
                decode(&[], &units),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
        assert!(matches!(
            decode(b"abc", &[0xd800]),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
}
