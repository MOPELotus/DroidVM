use super::*;
use Register::{Reference, Word};
const PATH: &str = "/data/user/0/example.app/shared_prefs/f.xml";

fn setup() -> (Engine, u64, u64) {
    let (mut e, ctx, pkg) = fixture();
    e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
    e.mount_writable(DIR.as_bytes()).unwrap();
    let store = prefs(&mut e, ctx, pkg, "f").unwrap();
    let Returned::Reference(id) = invoke(&mut e, store, "edit", &[]).unwrap() else {
        panic!()
    };
    (e, store, id)
}
fn get_bits(e: &mut Engine, store: u64, default: u32) -> u32 {
    let Returned::Word(bits) = invoke(e, store, "getFloat", &[Word(0), Word(default)]).unwrap()
    else {
        panic!()
    };
    bits
}
fn put(e: &mut Engine, editor: u64, bits: u32) {
    assert_eq!(
        invoke(e, editor, "putFloat", &[Word(0), Word(bits)]).unwrap(),
        Returned::Reference(editor)
    );
}
#[test]
fn special_values_and_decimal_xml_round_trip_binary32() {
    let (mut e, store, id) = setup();
    let default = 0x7fc0_beef;
    assert_eq!(get_bits(&mut e, store, default), default);
    for (bits, expected) in [
        (0, "0.0"),
        (0x8000_0000, "-0.0"),
        (1, "1.4E-45"),
        (0x7f7f_ffff, "3.4028235E38"),
        (0x6b00_0000, "1.5474251E26"),
        (0x7f80_0000, "Infinity"),
        (0xff80_0000, "-Infinity"),
        (0xffc0_1234, "NaN"),
    ] {
        put(&mut e, id, bits);
        assert_eq!(
            invoke(&mut e, id, "commit", &[]).unwrap(),
            Returned::Word(1)
        );
        assert_eq!(get_bits(&mut e, store, 0), bits);
        let bytes = e.writable_file_bytes(PATH).unwrap();
        assert!(std::str::from_utf8(&bytes)
            .unwrap()
            .contains(&format!(r#"<float value="{expected}" />"#)));
        let Preference::FloatBits(loaded) = load(&mut e, PATH).unwrap()[&None] else {
            panic!()
        };
        assert_eq!(loaded, if expected == "NaN" { 0x7fc0_0000 } else { bits });
    }
    let generation = loaded(&e, store).unwrap().memory;
    put(&mut e, id, 0x7fc0_abcd);
    invoke(&mut e, id, "apply", &[]).unwrap();
    assert_eq!(loaded(&e, store).unwrap().memory, generation);
    assert_eq!(get_bits(&mut e, store, 0), 0xffc0_1234);
}
#[test]
fn java_special_spellings_and_decimal_syntax_reject_unsupported_xml() {
    for (value, bits) in [
        ("  +1.25e2F  ", 125_f32.to_bits()),
        ("-.5d", (-0.5_f32).to_bits()),
        ("-0e-100", 0x8000_0000),
        ("-NaN", 0x7fc0_0000),
        ("+Infinity", 0x7f80_0000),
        ("1e+200", 0x7f80_0000),
        ("-1e-100", 0x8000_0000),
    ] {
        assert_eq!(parse_float(value).unwrap(), bits);
    }
    for value in [
        "",
        "inf",
        "nan",
        "infinity",
        "0x1.8p1",
        "1e",
        "1fD",
        "1_0",
        "2,1",
        "NaNf",
        "- Infinity",
    ] {
        assert!(parse_float(value).is_err(), "{value}");
    }
    for tag in [
        "<float/>",
        "<float value='1'> </float>",
        "<float value='x'/>",
    ] {
        assert!(parse(format!("<map>{tag}</map>").as_bytes()).is_err());
    }
}

#[test]
fn float_and_integer_preferences_never_coerce_each_other() {
    let (mut e, store, id) = setup();
    let key = e.new_string("key").unwrap();
    for (setter, getter, from, to) in [
        ("putFloat", "getInt", "Float", "Integer"),
        ("putInt", "getFloat", "Integer", "Float"),
    ] {
        invoke(&mut e, id, setter, &[Reference(key), Word(0)]).unwrap();
        invoke(&mut e, id, "apply", &[]).unwrap();
        let Err(Error::UncaughtJavaException { object }) =
            invoke(&mut e, store, getter, &[Reference(key), Word(0)])
        else {
            panic!()
        };
        let description = throwable::to_string(&mut e, object).unwrap();
        assert_eq!(
            text(&e, description).unwrap(),
            format!(
                "java.lang.ClassCastException: java.lang.{from} cannot be cast to java.lang.{to}"
            )
        );
    }
}
