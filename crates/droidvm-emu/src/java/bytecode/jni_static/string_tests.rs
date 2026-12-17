use super::super::file_jni_tests::call;
fn string(e: &mut Engine, s: &str) -> u64 {
    let p = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
    e.write(p, format!("{s}\0").as_bytes()).unwrap();
    p
}
fn lookup(e: &mut Engine, class: u64, n: &str, d: &str) -> u64 {
    let name = string(e, n);
    let desc = string(e, d);
    call(e, 113, &[class, name, desc])
}
use crate::{java::arrays, jni, Engine};
const OWNER: &str = "java/lang/String";
fn check(e: &mut Engine, sig: &str, args: &[u64], expected: &[u16]) {
    let class = e.intern_class(OWNER).unwrap();
    let id = lookup(e, class, "valueOf", &format!("({sig})Ljava/lang/String;"));
    assert_ne!(id, 0);
    let data = e.alloc_data(24, 8).unwrap();
    let list = e.alloc_data(32, 8).unwrap();
    e.write(list, &[0; 32]).unwrap();
    e.write_u64(list, data).unwrap();
    let bytes: Vec<_> = expected.iter().flat_map(|v| v.to_le_bytes()).collect();
    for slot in 114..=116 {
        let mut a = vec![class, id];
        let mut values = args.to_vec();
        if sig == "F" && slot != 116 {
            values[0] = f64::from(f32::from_bits(args[0] as u32)).to_bits();
        }
        for (i, v) in values.iter().enumerate() {
            e.write_u64(data + i as u64 * 8, *v).unwrap();
        }
        if slot == 114 {
            if matches!(sig, "F" | "D") {
                e.uc.reg_write(unicorn_engine::RegisterARM64::D0, values[0])
                    .unwrap();
            }
            a.extend(values);
        } else {
            a.push(if slot == 115 { list } else { data });
        }
        let obj = call(e, slot, &a);
        assert_eq!(call(e, 164, &[obj]), expected.len() as u64, "{sig} {slot}");
        let p = call(e, 165, &[obj, 0]);
        assert_eq!(e.read(p, bytes.len()).unwrap(), bytes, "{sig} {slot}");
        call(e, 166, &[obj, p]);
    }
}
#[test]
fn all_forms() {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    for (sig, arg, s) in [
        ("I", 0, "0"),
        ("I", u64::MAX, "-1"),
        ("I", 0x8000_0000, "-2147483648"),
        ("I", 0x7fff_ffff, "2147483647"),
        ("J", 1 << 63, "-9223372036854775808"),
        ("Z", 1, "true"),
        ("Z", 0, "false"),
        ("Ljava/lang/Object;", 0, "null"),
    ] {
        check(&mut e, sig, &[arg], &s.encode_utf16().collect::<Vec<_>>());
    }
    let units = [65, 0xd800, 0, 66];
    let obj = e.new_utf16_string(&units).unwrap();
    check(&mut e, "Ljava/lang/Object;", &[obj], &units);
    check(&mut e, "C", &[0xd800], &units[1..2]);
    let arr = arrays::from_chars(&mut e, OWNER, &units).unwrap();
    check(&mut e, "[C", &[arr], &units);
    check(&mut e, "[CII", &[arr, 1, 2], &units[1..3]);
}
#[test]
fn decimals() {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    for (x, s) in [
        (f64::NAN, "NaN"),
        (f64::INFINITY, "Infinity"),
        (f64::NEG_INFINITY, "-Infinity"),
        (0., "0.0"),
        (-0., "-0.0"),
        (0.001, "0.001"),
        (0.0001, "1.0E-4"),
        (1e7, "1.0E7"),
        (1.25, "1.25"),
    ] {
        let units = s.encode_utf16().collect::<Vec<_>>();
        check(&mut e, "F", &[u64::from((x as f32).to_bits())], &units);
        check(&mut e, "D", &[x.to_bits()], &units);
    }
    for (sig, bits, s) in [
        ("D", 1, "4.9E-324"),
        ("F", 1, "1.4E-45"),
        ("D", 1e23_f64.to_bits(), "9.999999999999999E22"),
    ] {
        check(&mut e, sig, &[bits], &s.encode_utf16().collect::<Vec<_>>());
    }
}
#[test]
fn denied() {
    for sig in ["[B", "[BII", "[BIILjava/lang/String;", "S"] {
        let mut e = Engine::new().unwrap();
        jni::install_jvm(&mut e).unwrap();
        let class = e.intern_class(OWNER).unwrap();
        let name = string(&mut e, "valueOf");
        let desc = string(&mut e, &format!("({sig})Ljava/lang/String;"));
        let env = jni::install_env(&mut e).unwrap().0;
        e.set_ret(env).unwrap();
        for (i, v) in [class, name, desc].into_iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32 + 1), v).unwrap();
        }
        assert!(matches!(
            jni::guest_call(&mut e, 113),
            Err(crate::Error::JavaLinkingUnavailable(_)
                | crate::Error::JavaMethodUnavailable { .. })
        ));
    }
}
