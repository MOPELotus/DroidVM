//! Android 16 `Log.printlns` and `LineBreakBufferedWriter`.
//! The buffer counts UTF-16 units. The logd payload limit applies later.
use super::{constructors, strings, Engine, Error};

fn emit(
    mut units: &[u16],
    limit: usize,
    mut write: impl FnMut(&[u16]) -> Result<i32, Error>,
) -> Result<u32, Error> {
    let mut total = 0_i32;
    while units.len() > limit {
        let newline = units[..limit].iter().rposition(|&c| c == 10);
        let end = newline.unwrap_or(limit);
        if end != 0 {
            total = total.wrapping_add(write(&units[..end])?);
        }
        units = &units[end + usize::from(newline.is_some())..];
    }
    if !units.is_empty() {
        total = total.wrapping_add(write(units)?);
    }
    Ok(total as u32)
}

pub(super) fn printlns(
    e: &mut Engine,
    priority: u8,
    tag: u64,
    message: u64,
    exception: u64,
) -> Result<u32, Error> {
    let tag = (tag != 0).then(|| strings::contents(e, tag)).transpose()?;
    let limit = 4034_usize
        .saturating_sub(tag.as_ref().map_or(0, |s| s.len()))
        .max(100);
    let tag = tag.as_deref().map(strings::encode_art_utf8);
    let mut text = if message == 0 {
        "null".encode_utf16().collect::<Vec<_>>()
    } else {
        strings::contents(e, message)?.to_vec()
    };
    text.push(10);
    if exception != 0 {
        // Only modeled Throwable hierarchies have a verified rendering.
        let trace = constructors::throwable::render(e, exception, String::new())?;
        text.extend(trace.encode_utf16());
    }
    emit(&text, limit, |chunk| {
        e.main_log
            .write(priority, tag.as_deref(), &strings::encode_art_utf8(chunk))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn line_boundaries_precede_byte_truncation() {
        for (text, expected) in [
            ("ab\ncde\n", vec!["ab", "cde\n"]),
            ("abcd\n", vec!["abcd", "\n"]),
            ("a\nb\n", vec!["a\nb\n"]),
        ] {
            let mut records = Vec::new();
            let count = emit(&text.encode_utf16().collect::<Vec<_>>(), 4, |slice| {
                records.push(String::from_utf16(slice).unwrap());
                Ok(-1)
            })
            .unwrap();
            assert_eq!(records, expected);
            assert_eq!(count as i32, -(expected.len() as i32));
        }
    }
    #[test]
    fn stack_trace_is_part_of_the_log_record_only() {
        let mut e = Engine::new().unwrap();
        let tag = e.new_string("T").unwrap();
        let msg = e.new_string("oops").unwrap();
        let exception =
            constructors::throwable::from_reference(&mut e, "java/lang/IllegalStateException", msg)
                .unwrap();
        assert_eq!(printlns(&mut e, 6, tag, 0, exception).unwrap(), 1);
        assert_eq!(
            e.main_log.records[0],
            b"\x06T\0null\njava.lang.IllegalStateException: oops\n\0"
        );
        assert!(crate::stdio::captured_stderr(&e).is_empty());
    }
}
