// Android 16 ART jni_internal.cc, GetStringRegion / GetStringUTFRegion.
use crate::{jni, Engine, Error, RegisterARM64, PAGE};
use unicorn_engine::{uc_error, unicorn_const::Prot};

const UTF16: u32 = 220;
const UTF8: u32 = 221;

fn region(
    e: &mut Engine,
    slot: u32,
    string: u64,
    start: u64,
    len: u64,
    buf: u64,
) -> Result<(), Error> {
    e.uc.reg_write(RegisterARM64::X1, string)?;
    e.uc.reg_write(RegisterARM64::X2, start)?;
    e.uc.reg_write(RegisterARM64::X3, len)?;
    e.uc.reg_write(RegisterARM64::X4, buf)?;
    jni::call(e, slot)
}

#[test]
fn raw_region_reads_signed_jsize_words_and_copies_exact_utf16_units() {
    let mut e = Engine::new().unwrap();
    let s = e.new_string("a\0😀b").unwrap();
    let buf = e.alloc_data(12, 2).unwrap();
    e.write(buf, &[0x55; 12]).unwrap();
    region(
        &mut e,
        UTF16,
        s,
        0xffff_ffff_0000_0001,
        0x8000_0000_0000_0003,
        buf + 2,
    )
    .unwrap();
    assert_eq!(
        e.read(buf, 12).unwrap(),
        [0x55, 0x55, 0, 0, 0x3d, 0xd8, 0, 0xde, 0x55, 0x55, 0x55, 0x55]
    );
    region(&mut e, UTF16, s, 3, 1, buf + 8).unwrap();
    assert_eq!(e.read(buf + 8, 4).unwrap(), [0, 0xde, 0x55, 0x55]);
    assert!(e.strings.active.is_empty());
}

#[test]
fn utf_region_encodes_only_the_selected_units_then_appends_a_terminator() {
    let mut e = Engine::new().unwrap();
    let s = e.new_string("a\0😀b").unwrap();
    let buf = e.alloc_data(12, 1).unwrap();
    for (start, len, expected) in [
        (1, 3, &b"\xc0\x80\xf0\x9f\x98\x80\0"[..]),
        (2, 1, b"\xed\xa0\xbd\0"),
        (3, 1, b"\xed\xb8\x80\0"),
        (4, 1, b"b\0"),
    ] {
        e.write(buf, &[0x55; 12]).unwrap();
        region(&mut e, UTF8, s, start, len, buf + 1).unwrap();
        let mut bytes = [0x55; 12];
        bytes[1..=expected.len()].copy_from_slice(expected);
        assert_eq!(e.read(buf, 12).unwrap(), bytes);
    }
    assert!(e.strings.active.is_empty());
}

#[test]
fn empty_slices_accept_null_but_only_utf_writes_to_a_nonnull_buffer() {
    let mut e = Engine::new().unwrap();
    let buf = e.alloc_data(3, 1).unwrap();
    for (text, end) in [("", 0), ("abc", 3), ("😀", 2)] {
        let s = e.new_string(text).unwrap();
        e.write(buf, &[0x55; 3]).unwrap();
        for slot in [UTF16, UTF8] {
            region(&mut e, slot, s, end, 0, 0).unwrap();
        }
        region(&mut e, UTF16, s, end, 0, buf + 1).unwrap();
        assert_eq!(e.read(buf, 3).unwrap(), [0x55; 3]);
        region(&mut e, UTF8, s, end, 0, buf + 1).unwrap();
        assert_eq!(e.read(buf, 3).unwrap(), [0x55, 0, 0x55]);
    }
}

#[test]
fn invalid_ranges_and_handles_cannot_touch_guest_output() {
    let mut e = Engine::new().unwrap();
    let s = e.new_string("abc").unwrap();
    let other = e.new_object(8).unwrap();
    let buf = e.alloc_data(12, 2).unwrap();
    e.write(buf, &[0x55; 12]).unwrap();
    let negative = u64::from(u32::MAX);
    let max = i32::MAX as u64;
    for slot in [UTF16, UTF8] {
        for (start, len) in [
            (negative, 1),
            (0, negative),
            (4, 0),
            (3, 1),
            (1, max),
            (max, max),
        ] {
            region(&mut e, slot, s, start, len, buf).unwrap();
            let exception = jni::pending(&e).unwrap();
            assert_eq!(
                e.pending_exception_class(),
                Some("java/lang/StringIndexOutOfBoundsException")
            );
            jni::call(&mut e, 16).unwrap();
            let message = format!("java.lang.StringIndexOutOfBoundsException: offset={} length={} string.length()=3\n", start as i32, len as i32);
            assert!(crate::stdio::captured_stderr(&e).ends_with(message.as_bytes()));
            assert_eq!(jni::pending(&e), Some(exception));
            jni::call(&mut e, 17).unwrap();
            assert_eq!(e.read(buf, 12).unwrap(), [0x55; 12]);
        }
        for invalid in [0, other] {
            assert!(region(&mut e, slot, invalid, 0, 0, buf).is_err());
        }
        assert!(region(&mut e, slot, s, 0, 1, 0).is_err());
        assert!(region(&mut e, slot, s, 0, 1, u64::MAX).is_err());
    }
    assert_eq!(e.read(buf, 12).unwrap(), [0x55; 12]);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn boundary_checks_include_only_the_required_payload_and_terminator() {
    let mut e = Engine::new().unwrap();
    let s = e.new_string("abcd").unwrap();
    let base = 0x7900_0000;
    e.uc.mem_map(base, PAGE, Prot::READ | Prot::WRITE).unwrap();
    let end = base + PAGE;
    for (slot, expected) in [(UTF16, &b"b\0c\0"[..]), (UTF8, b"bc\0")] {
        let start = end - expected.len() as u64;
        region(&mut e, slot, s, 1, 2, start).unwrap();
        assert_eq!(e.read(start, expected.len()).unwrap(), expected);
        e.write(end - 4, &[0x55; 4]).unwrap();
        assert!(matches!(
            region(&mut e, slot, s, 1, 2, start + 1),
            Err(Error::Unicorn(uc_error::WRITE_UNMAPPED))
        ));
        assert_eq!(e.read(end - 4, 4).unwrap(), [0x55; 4]);
    }
    e.uc.mem_protect(base, PAGE, Prot::READ).unwrap();
    for slot in [UTF16, UTF8] {
        assert!(matches!(
            region(&mut e, slot, s, 0, 1, base),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
    }
    region(&mut e, UTF16, s, 0, 0, base).unwrap();
    assert!(matches!(
        region(&mut e, UTF8, s, 0, 0, base),
        Err(Error::Unicorn(uc_error::WRITE_PROT))
    ));
}

#[test]
fn pending_exception_prevents_region_copies_and_survives_until_cleared() {
    let mut e = Engine::new().unwrap();
    let s = e.new_string("abc").unwrap();
    let buf = e.alloc_data(4, 2).unwrap();
    e.write(buf, &[0x55; 4]).unwrap();
    // A missing field on Object produces a real pending NoSuchFieldError.
    let class = e.intern_class("java/lang/Object").unwrap();
    let name = e.alloc_data(10, 1).unwrap();
    e.write(name, b"missing\0I\0").unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, name).unwrap();
    e.uc.reg_write(RegisterARM64::X3, name + 8).unwrap();
    jni::call(&mut e, 94).unwrap();
    let pending = jni::pending(&e).unwrap();
    for slot in [UTF16, UTF8] {
        assert!(matches!(
            region(&mut e, slot, s, 0, 1, buf),
            Err(Error::JniContext(_))
        ));
        assert_eq!(jni::pending(&e), Some(pending));
        assert_eq!(e.read(buf, 4).unwrap(), [0x55; 4]);
    }
    jni::call(&mut e, 17).unwrap();
    region(&mut e, UTF8, s, 0, 1, buf).unwrap();
    assert_eq!(e.read(buf, 4).unwrap(), [b'a', 0, 0x55, 0x55]);
}
