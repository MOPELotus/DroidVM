use super::*;
use Register::{Reference, Word};

fn result_id(value: Returned) -> u64 {
    let Returned::Reference(id) = value else {
        panic!("expected a Java reference")
    };
    id
}

fn mac(e: &mut Engine, algorithm: u64) -> u64 {
    result_id(
        invoke(
            e,
            None,
            "getInstance",
            "(Ljava/lang/String;)Ljavax/crypto/Mac;",
            &[Reference(algorithm)],
        )
        .unwrap(),
    )
}

#[test]
fn hmac_sha256_rfc4231_case_one_copies_keys_and_resets_after_final() {
    let mut e = Engine::new().unwrap();
    let algorithm = e.new_string("HmacSHA256").unwrap();
    let input = e.new_byte_array(&[0x0b; 20]).unwrap();
    let key = constructor(&mut e, None, &[Reference(input), Reference(algorithm)]).unwrap();
    arrays::byte_slice_mut(&mut e, input).unwrap().fill(0);
    let encoded = result_id(invoke(&mut e, Some(key), "getEncoded", "()[B", &[]).unwrap());
    arrays::byte_slice_mut(&mut e, encoded).unwrap().fill(0xff);
    assert_eq!(
        key_material(&e, key).unwrap(),
        ("HmacSHA256".into(), vec![0x0b; 20])
    );
    let id = Some(mac(&mut e, algorithm));
    assert_eq!(
        invoke(&mut e, id, "getMacLength", "()I", &[]).unwrap(),
        Returned::Word(32)
    );
    invoke(
        &mut e,
        id,
        "init",
        "(Ljava/security/Key;)V",
        &[Reference(key)],
    )
    .unwrap();
    let msg = e.new_byte_array(b"Hi There").unwrap();
    let expected = [
        0xb0, 0x34, 0x4c, 0x61, 0xd8, 0xdb, 0x38, 0x53, 0x5c, 0xa8, 0xaf, 0xce, 0xaf, 0x0b, 0xf1,
        0x2b, 0x88, 0x1d, 0xc2, 0x00, 0xc9, 0x83, 0x3d, 0xa7, 0x26, 0xe9, 0x37, 0x6c, 0x2e, 0x32,
        0xcf, 0xf7,
    ];
    let out = result_id(invoke(&mut e, id, "doFinal", "([B)[B", &[Reference(msg)]).unwrap());
    assert_eq!(bytes(&e, out).unwrap(), expected);
    invoke(&mut e, id, "update", "([B)V", &[Reference(msg)]).unwrap();
    invoke(&mut e, id, "reset", "()V", &[]).unwrap();
    invoke(&mut e, id, "update", "(B)V", &[Word(u32::from(b'H'))]).unwrap();
    invoke(
        &mut e,
        id,
        "update",
        "([BII)V",
        &[Reference(msg), Word(1), Word(7)],
    )
    .unwrap();
    let second = result_id(invoke(&mut e, id, "doFinal", "()[B", &[]).unwrap());
    assert_ne!(out, second);
    assert_eq!(bytes(&e, second).unwrap(), expected);
}

#[test]
fn uninitialized_mac_and_empty_key_raise_guest_exceptions() {
    let mut e = Engine::new().unwrap();
    let algorithm = e.new_string("HmacSHA256").unwrap();
    let id = Some(mac(&mut e, algorithm));
    let Err(Error::UncaughtJavaException { object }) = invoke(&mut e, id, "doFinal", "()[B", &[])
    else {
        panic!("missing IllegalStateException")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        throwable::ILLEGAL_STATE
    );
    let input = e.new_byte_array(&[]).unwrap();
    let Err(Error::UncaughtJavaException { object }) =
        constructor(&mut e, None, &[Reference(input), Reference(algorithm)])
    else {
        panic!("missing IllegalArgumentException")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/IllegalArgumentException"
    );
    let unsupported = e.new_string("unknown").unwrap();
    assert!(matches!(
        create(&mut e, unsupported),
        Err(Error::JavaLinkingUnavailable(_))
    ));
}
