// Android 16 bionic mbrtoc32.cpp, wchar.cpp and OpenBSD mbtowc.c/mbrlen.c.
// Drive the ABI through imported names, including the narrower int result.
use crate::{clocks, Engine, Error, RegisterARM64, PAGE};
use unicorn_engine::{uc_error, unicorn_const::Prot};

const INCOMPLETE: u64 = u64::MAX - 1;
const INT_ERROR: u64 = u32::MAX as u64;
const RESERVED: u64 = 0xa5a5_a5a5_0000_0000;

fn invoke(e: &mut Engine, name: &str, args: [u64; 4]) -> Result<u64, Error> {
    e.set_ret(args[0])?;
    e.uc.reg_write(RegisterARM64::X1, args[1])?;
    e.uc.reg_write(RegisterARM64::X2, args[2])?;
    e.uc.reg_write(RegisterARM64::X3, args[3])?;
    e.dispatch_host_import(name)?;
    e.reg(0)
}

fn call(e: &mut Engine, name: &str, args: [u64; 4]) -> u64 {
    invoke(e, name, args).unwrap()
}

fn errno(e: &Engine) -> u32 {
    let p = clocks::errno_cell(e).unwrap();
    u32::from_le_bytes(e.read(p, 4).unwrap().try_into().unwrap())
}

fn fixture() -> (Engine, u64, u64, u64) {
    let mut e = Engine::new().unwrap();
    let input = e.alloc_data(24, 8).unwrap();
    let out = input + 8;
    let state = input + 16;
    e.write(out, &[0x55; 8]).unwrap();
    e.write_u64(state, RESERVED).unwrap();
    clocks::set_errno(&mut e, 71).unwrap();
    (e, input, out, state)
}

#[test]
fn split_utf8_shares_explicit_state_and_reports_only_new_bytes() {
    let (mut e, input, out, state) = fixture();
    e.write(input, "🦀".as_bytes()).unwrap();
    assert_eq!(call(&mut e, "mbsinit", [0; 4]), 1);
    assert_eq!(call(&mut e, "mbsinit", [state, 0, 0, 0]), 1);
    assert_eq!(call(&mut e, "mbrtoc32", [out, input, 2, state]), INCOMPLETE);
    assert_eq!(e.read_u64(state).unwrap(), RESERVED | 0x9ff0);
    assert_eq!(call(&mut e, "mbsinit", [state, 0, 0, 0]), 0);
    assert_eq!(
        call(&mut e, "mbrlen", [input + 2, 1, state, u64::MAX]),
        INCOMPLETE
    );
    assert_eq!(e.read_u64(state).unwrap(), RESERVED | 0x00a6_9ff0);
    assert_eq!(e.read(out, 8).unwrap(), [0x55; 8]);
    assert_eq!(call(&mut e, "mbrtowc", [out, input + 3, 1, state]), 1);
    assert_eq!(e.read_u64(out).unwrap(), 0x5555_5555_0001_f980);
    assert_eq!(e.read_u64(state).unwrap(), RESERVED);
    assert_eq!(call(&mut e, "mbsinit", [state, 0, 0, 0]), 1);
    assert_eq!(errno(&e), 71);
}

#[test]
fn private_states_are_separate_and_mbtowc_retains_a_truncated_sequence() {
    let (mut e, input, out, _) = fixture();
    e.write(input, "中".as_bytes()).unwrap();
    // The OpenBSD wrapper translates -2 to int -1 and sets EILSEQ,
    // but only its NULL-source path explicitly discards a valid prefix.
    assert_eq!(call(&mut e, "mbtowc", [out, input, 1, u64::MAX]), INT_ERROR);
    assert_eq!(errno(&e), 84);
    clocks::set_errno(&mut e, 71).unwrap();
    for api in ["mbrtowc", "mbrtoc32"] {
        assert_eq!(call(&mut e, api, [out, input, 1, 0]), INCOMPLETE);
    }
    assert_eq!(call(&mut e, "mbrlen", [input, 1, 0, 0]), INCOMPLETE);
    assert_eq!(e.read(out, 8).unwrap(), [0x55; 8]);
    for api in ["mbtowc", "mbrtowc", "mbrtoc32"] {
        e.write_u32(out, 0).unwrap();
        assert_eq!(call(&mut e, api, [out, input + 1, 2, 0]), 2);
        assert_eq!(e.read(out, 4).unwrap(), u32::from('中').to_le_bytes());
    }
    assert_eq!(call(&mut e, "mbrlen", [input + 1, 2, 0, 0]), 2);
    assert_eq!(errno(&e), 71);
    assert_eq!(call(&mut e, "mbtowc", [0, input, 2, 0]), INT_ERROR);
    assert_eq!(call(&mut e, "mbtowc", [u64::MAX, 0, 0, 0]), 0);
    assert_eq!(call(&mut e, "mbtowc", [0, input, 3, 0]), 3);
}

#[test]
fn invalid_utf8_clears_the_sequence_and_preserves_output_and_reserved_bytes() {
    let (mut e, input, out, state) = fixture();
    for invalid in [
        &b"\x80"[..],
        b"\xc0\x80",
        b"\xe0\x80\x80",
        b"\xed\xa0\x80",
        b"\xf4\x90\x80\x80",
        b"\xf8",
        b"\xe2a",
    ] {
        e.write(input, invalid).unwrap();
        clocks::set_errno(&mut e, 71).unwrap();
        assert_eq!(
            call(&mut e, "mbrtowc", [out, input, invalid.len() as u64, state]),
            u64::MAX
        );
        assert_eq!(errno(&e), 84);
        assert_eq!(e.read_u64(state).unwrap(), RESERVED);
        assert_eq!(e.read(out, 8).unwrap(), [0x55; 8]);
    }
    // A populated fourth state byte is EINVAL even before the n == 0 check.
    e.write_u64(state, RESERVED | 0x0100_0000).unwrap();
    assert_eq!(
        call(&mut e, "mbrtoc32", [out, u64::MAX, 0, state]),
        u64::MAX
    );
    assert_eq!(errno(&e), 22);
    assert_eq!(e.read_u64(state).unwrap(), RESERVED);
    assert_eq!(call(&mut e, "mbtowc", [out, input, 2, 0]), INT_ERROR);
    assert_eq!(errno(&e), 84);
}

#[test]
fn null_source_decodes_an_implicit_nul_but_zero_length_does_not_read() {
    let (mut e, input, out, state) = fixture();
    e.write(input, b"\xc2\0").unwrap();
    assert_eq!(
        call(&mut e, "mbrtowc", [out, u64::MAX, 0, state]),
        INCOMPLETE
    );
    assert_eq!(call(&mut e, "mbrtowc", [out, 0, 0, state]), 0);
    assert_eq!(errno(&e), 71);
    assert_eq!(call(&mut e, "mbrtowc", [out, input, 1, state]), INCOMPLETE);
    assert_eq!(call(&mut e, "mbrtowc", [out, 0, 0, state]), u64::MAX);
    assert_eq!(errno(&e), 84);
    assert_eq!(e.read_u64(state).unwrap(), RESERVED);
    assert_eq!(e.read(out, 8).unwrap(), [0x55; 8]);
    assert_eq!(call(&mut e, "mbrtowc", [out, input + 1, 1, state]), 0);
    assert_eq!(e.read_u64(out).unwrap(), 0x5555_5555_0000_0000);
}

#[test]
fn accesses_stop_at_the_first_character_and_the_fourth_output_byte() {
    let (mut e, input, out, state) = fixture();
    let page = 0x7900_0000;
    e.uc.mem_map(page, PAGE, Prot::READ | Prot::WRITE).unwrap();
    let end = page + PAGE;
    e.write(end - 1, b"a").unwrap();
    assert_eq!(call(&mut e, "mbrtoc32", [out, end - 1, u64::MAX, state]), 1);
    assert_eq!(e.read(out, 4).unwrap(), 97_u32.to_le_bytes());
    e.write(input, "é".as_bytes()).unwrap();
    assert_eq!(call(&mut e, "mbrtowc", [end - 4, input, 2, state]), 2);
    assert_eq!(e.read(end - 4, 4).unwrap(), u32::from('é').to_le_bytes());
    assert!(matches!(
        invoke(&mut e, "mbrtowc", [end - 3, input, 2, state]),
        Err(Error::Unicorn(uc_error::WRITE_UNMAPPED))
    ));
    assert_eq!(e.read(end - 4, 4).unwrap(), u32::from('é').to_le_bytes());
}
