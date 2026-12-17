// Android 16 bionic c32rtomb.cpp, wchar.cpp and OpenBSD wctomb.c.
use super::{illegal, state, EILSEQ};
use crate::{clocks, Engine, Error};

pub(super) fn call(e: &mut Engine, name: &str) -> Result<(), Error> {
    let narrow = name == "wctomb";
    let dest = e.reg(0)?;
    let mut code = e.reg(1)? as u32;
    let pointer = if narrow { 0 } else { e.reg(2)? };
    let storage = state(e, name, pointer)?;
    if narrow && dest == 0 {
        // The legacy wrapper uses memset on its entire private mbstate_t.
        e.write_u64(storage, 0)?;
        return e.set_ret(0);
    }
    if dest == 0 || code == 0 {
        if dest != 0 {
            e.write(dest, &[0])?;
        }
        e.write_u32(storage, 0)?;
        return e.set_ret(1);
    }
    if e.read(storage, 4)? != [0; 4] {
        return illegal(e, storage, EILSEQ, narrow);
    }

    // Bionic's encoder accepts the full 21-bit range including surrogates.
    // Converting to Rust char here would reject some inputs it encodes.
    let (lead, length) = match code {
        0..=0x7f => (0, 1),
        0x80..=0x7ff => (0xc0, 2),
        0x800..=0xffff => (0xe0, 3),
        0x1_0000..=0x1f_ffff => (0xf0, 4),
        _ => {
            // The input state is already initial. This path only sets errno.
            clocks::set_errno(e, EILSEQ)?;
            return e.set_ret(if narrow {
                u64::from(u32::MAX)
            } else {
                u64::MAX
            });
        }
    };
    let mut bytes = [0_u8; 4];
    for byte in bytes[1..length].iter_mut().rev() {
        *byte = 0x80 | (code as u8 & 0x3f);
        code >>= 6;
    }
    bytes[0] = lead | code as u8;
    e.write(dest, &bytes[..length])?;
    e.set_ret(length as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RegisterARM64;

    fn invoke(
        e: &mut Engine,
        name: &str,
        dest: u64,
        code: u64,
        pointer: u64,
    ) -> Result<u64, Error> {
        e.set_ret(dest)?;
        e.uc.reg_write(RegisterARM64::X1, code)?;
        e.uc.reg_write(RegisterARM64::X2, pointer)?;
        e.dispatch_host_import(name)?;
        e.reg(0)
    }

    fn errno(e: &Engine) -> u32 {
        let address = clocks::errno_cell(e).unwrap();
        u32::from_le_bytes(e.read(address, 4).unwrap().try_into().unwrap())
    }

    #[test]
    fn guest_encoders_use_w1_and_the_bionic_21_bit_range() {
        let mut e = Engine::new().unwrap();
        let dest = e.alloc_data(8, 8).unwrap();
        clocks::set_errno(&mut e, 71).unwrap();
        for name in ["c32rtomb", "wcrtomb", "wctomb"] {
            for (code, expected) in [
                (0xffff_ffff_0000_007f, &[0x7f][..]),
                (0x80, &[0xc2, 0x80]),
                (0x7ff, &[0xdf, 0xbf]),
                (0x800, &[0xe0, 0xa0, 0x80]),
                (0xd800, &[0xed, 0xa0, 0x80]),
                (0xffff, &[0xef, 0xbf, 0xbf]),
                (0x1_0000, &[0xf0, 0x90, 0x80, 0x80]),
                (0x10_ffff, &[0xf4, 0x8f, 0xbf, 0xbf]),
                (0x11_0000, &[0xf4, 0x90, 0x80, 0x80]),
                (0x1f_ffff, &[0xf7, 0xbf, 0xbf, 0xbf]),
            ] {
                e.write(dest, &[0xa5; 8]).unwrap();
                let count = invoke(&mut e, name, dest, code, 0).unwrap();
                assert_eq!(count, expected.len() as u64);
                assert_eq!(e.read(dest, expected.len()).unwrap(), expected);
                assert_eq!(e.read(dest + count, 1).unwrap(), [0xa5]);
                assert_eq!(errno(&e), 71);
            }
        }
    }

    #[test]
    fn null_output_and_nul_character_reset_the_sequence_before_validating_it() {
        let mut e = Engine::new().unwrap();
        let dest = e.alloc_data(8, 8).unwrap();
        let storage = e.alloc_data(8, 8).unwrap();
        clocks::set_errno(&mut e, 71).unwrap();
        for name in ["c32rtomb", "wcrtomb"] {
            e.write_u64(storage, u64::MAX).unwrap();
            assert_eq!(invoke(&mut e, name, 0, u64::MAX, storage).unwrap(), 1);
            assert_eq!(e.read_u64(storage).unwrap(), 0xffff_ffff_0000_0000);
            e.write_u64(storage, u64::MAX).unwrap();
            e.write(dest, &[0xaa; 2]).unwrap();
            assert_eq!(invoke(&mut e, name, dest, 0, storage).unwrap(), 1);
            assert_eq!(e.read(dest, 2).unwrap(), [0, 0xaa]);
            assert_eq!(e.read_u64(storage).unwrap(), 0xffff_ffff_0000_0000);
            assert_eq!(invoke(&mut e, name, dest, 65, storage).unwrap(), 1);
            assert_eq!(e.read(dest, 2).unwrap(), [65, 0xaa]);
            assert_eq!(errno(&e), 71);
        }
        let private = state(&mut e, "wctomb", 0).unwrap();
        e.write_u64(private, u64::MAX).unwrap();
        assert_eq!(invoke(&mut e, "wctomb", 0, 0, u64::MAX).unwrap(), 0);
        assert_eq!(e.read_u64(private).unwrap(), 0);
    }

    #[test]
    fn encoding_errors_leave_output_untouched_and_preserve_return_width() {
        let mut e = Engine::new().unwrap();
        let dest = e.alloc_data(8, 8).unwrap();
        e.write(dest, &[0x5a; 8]).unwrap();
        for name in ["c32rtomb", "wcrtomb", "wctomb"] {
            let expected = if name == "wctomb" {
                u64::from(u32::MAX)
            } else {
                u64::MAX
            };
            let private = state(&mut e, name, 0).unwrap();
            e.write_u64(private, 0x1122_3344_0000_00c3).unwrap();
            for code in [65, 0x20_0000, 0xffff_ffff] {
                clocks::set_errno(&mut e, 71).unwrap();
                assert_eq!(invoke(&mut e, name, dest, code, 0).unwrap(), expected);
                assert_eq!(errno(&e), 84);
                assert_eq!(e.read_u64(private).unwrap(), 0x1122_3344_0000_0000);
                assert_eq!(e.read(dest, 8).unwrap(), [0x5a; 8]);
            }
        }
    }

    #[test]
    fn private_states_do_not_alias_and_invalid_pointers_stay_host_errors() {
        let mut e = Engine::new().unwrap();
        let dest = e.alloc_data(8, 8).unwrap();
        let private = state(&mut e, "wcrtomb", 0).unwrap();
        e.write_u32(private, 0xe2).unwrap();
        assert_eq!(invoke(&mut e, "c32rtomb", dest, 65, 0).unwrap(), 1);
        assert_eq!(invoke(&mut e, "wctomb", dest, 65, u64::MAX).unwrap(), 1);
        assert_eq!(e.read_u64(private).unwrap(), 0xe2);
        assert!(invoke(&mut e, "wcrtomb", dest, 65, u64::MAX).is_err());
        assert!(invoke(&mut e, "c32rtomb", u64::MAX, 65, 0).is_err());
    }
}
