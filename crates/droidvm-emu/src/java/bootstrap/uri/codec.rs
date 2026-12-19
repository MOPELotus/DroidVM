//! Android 16 Uri.java:2023–2029 and UriCodec.java:36–48,73–80,88–175.
//! AOSP core/java/android/net/UriCodec.java, android-16.0.0_r1, SHA-256
//! 19ed9a4c5fc0c1ab322cc91c09e80c8b99e1637b00ae0a2b648afd76d2c50f78.
use crate::{Engine, Error};

fn flush(out: &mut Vec<u16>, bytes: &mut Vec<u8>) {
    if !bytes.is_empty() {
        out.extend(String::from_utf8_lossy(bytes).encode_utf16());
        bytes.clear();
    }
}

pub(super) fn decode(e: &mut Engine, text: &[u16]) -> Result<u64, Error> {
    let mut out = Vec::with_capacity(text.len());
    let mut bytes = Vec::new();
    let mut input = text.iter().copied();
    while let Some(unit) = input.next() {
        if unit != 37 {
            flush(&mut out, &mut bytes);
            out.push(unit);
            continue;
        }
        let mut byte = 0;
        for _ in 0..2 {
            let Some(digit) = input.next() else {
                flush(&mut out, &mut bytes);
                out.push(0xfffd);
                return e.new_utf16_string(&out);
            };
            let Some(n) = char::from_u32(u32::from(digit)).and_then(|c| c.to_digit(16)) else {
                // UriCodec breaks only the inner loop and enqueues any partial byte.
                flush(&mut out, &mut bytes);
                out.push(0xfffd);
                break;
            };
            byte = byte * 16 + n as u8;
        }
        bytes.push(byte);
    }
    flush(&mut out, &mut bytes);
    e.new_utf16_string(&out)
}
