use super::super::file_jni_tests::{call, method};
use crate::{java::bootstrap::uuid::OWNER, jni, strings, Engine};
fn cstr(e: &mut Engine, text: &str) -> u64 {
    let p = e.alloc_data(text.len() as u64 + 1, 8).unwrap();
    e.write(p, format!("{text}\0").as_bytes()).unwrap();
    p
}
fn fixture() -> (Engine, u64) {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let name = cstr(&mut e, OWNER);
    let class = call(&mut e, 6, &[name]);
    (e, class)
}
fn lookup(e: &mut Engine, class: u64, slot: u32, n: &str, d: &str) -> u64 {
    let name = cstr(e, n);
    let desc = cstr(e, d);
    call(e, slot, &[class, name, desc])
}
fn bits(e: &mut Engine, class: u64, id: u64) -> [u64; 2] {
    ["getMostSignificantBits", "getLeastSignificantBits"].map(|name| {
        let m = method(e, class, name, "()J");
        call(e, 52, &[id, m])
    })
}
fn render(e: &mut Engine, class: u64, id: u64) -> String {
    let m = method(e, class, "toString", "()Ljava/lang/String;");
    let s = call(e, 34, &[id, m]);
    let raw = jni::resolve_reference(e, s).unwrap();
    String::from_utf16(&strings::contents(e, raw).unwrap()).unwrap()
}
#[test]
fn random_uuid() {
    let (mut e, class) = fixture();
    let m = lookup(&mut e, class, 113, "randomUUID", "()Ljava/util/UUID;");
    assert_ne!(m, 0);
    let values = [0, 1].map(|_| {
        let id = call(&mut e, 114, &[class, m]);
        assert_ne!(id, 0);
        let [hi, lo] = bits(&mut e, class, id);
        assert_eq!((hi >> 12) & 15, 4);
        assert_eq!(lo >> 62, 2);
        let s = render(&mut e, class, id);
        assert_eq!(s.len(), 36);
        for (i, b) in s.bytes().enumerate() {
            if matches!(i, 8 | 13 | 18 | 23) {
                assert_eq!(b, b'-');
            } else {
                assert!(b.is_ascii_hexdigit() && !b.is_ascii_uppercase());
            }
        }
        [hi, lo]
    });
    assert_ne!(values[0], values[1]);
}
#[test]
fn canonical_round_trip() {
    let (mut e, class) = fixture();
    let init = method(&mut e, class, "<init>", "(JJ)V");
    let [hi, lo] = [0xfedc_ba98_7654_3210, 0x8000_0000_0000_000a];
    let id = call(&mut e, 28, &[class, init, hi, lo]);
    assert_eq!(bits(&mut e, class, id), [hi, lo]);
    let s = render(&mut e, class, id);
    assert_eq!(s, "fedcba98-7654-3210-8000-00000000000a");
    let parse = lookup(
        &mut e,
        class,
        113,
        "fromString",
        "(Ljava/lang/String;)Ljava/util/UUID;",
    );
    for text in [
        &s[..],
        "1-2-3-4-5",
        "fedcba98-7654-3210-8000-00000000000g",
        "fedcba98_7654-3210-8000-00000000000a",
    ] {
        let p = cstr(&mut e, text);
        let arg = call(&mut e, 167, &[p]);
        let parsed = call(&mut e, 114, &[class, parse, arg]);
        if text == s {
            assert_eq!(bits(&mut e, class, parsed), [hi, lo]);
        } else {
            assert_eq!(parsed, 0);
            assert_eq!(
                e.pending_exception_class(),
                Some("java/lang/IllegalArgumentException")
            );
            call(&mut e, 17, &[]);
        }
    }
}
#[test]
fn hidden_members() {
    let (mut e, class) = fixture();
    assert_ne!(lookup(&mut e, class, 144, "serialVersionUID", "J"), 0);
    for (slot, n, d) in [
        (94, "mostSigBits", "J"),
        (94, "leastSigBits", "J"),
        (33, "<init>", "([B)V"),
        (113, "fromString1", "(Ljava/lang/String;)Ljava/util/UUID;"),
        (144, "ENABLE_STRICT_VALIDATION", "J"),
    ] {
        let env = jni::install_env(&mut e).unwrap().0;
        e.set_ret(env).unwrap();
        for (i, v) in [class, cstr(&mut e, n), cstr(&mut e, d)]
            .into_iter()
            .enumerate()
        {
            e.uc.reg_write(crate::reg_x(i as u32 + 1), v).unwrap();
        }
        match slot {
            94 => assert!(matches!(
                jni::guest_call(&mut e, slot),
                Err(crate::Error::JavaLinkingUnavailable(_))
            )),
            144 => assert!(matches!(
                jni::guest_call(&mut e, slot),
                Err(crate::Error::JavaFieldUnavailable { .. })
            )),
            _ => assert!(matches!(
                jni::guest_call(&mut e, slot),
                Err(crate::Error::JavaMethodUnavailable { .. })
            )),
        }
    }
}
