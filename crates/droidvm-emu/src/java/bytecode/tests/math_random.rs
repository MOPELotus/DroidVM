use super::*;
use crate::java::{
    bytecode::file_jni_tests::call,
    classes::{self, State},
    types,
    values::Value,
};
use crate::{jni, Engine, RegisterARM64};
use std::time::Duration;
const OWNER: &str = "java/lang/Math";
const HOLDER: &str = "java/lang/Math$RandomNumberGeneratorHolder";

#[test]
fn math_constants_initialize_boxed_types_without_allocating_random() {
    let mut e = Engine::new().unwrap();
    classes::initialize_engine(&mut e, OWNER, 1).unwrap();
    assert_eq!(e.java_methods.classes[HOLDER].state, State::Uninitialized);
    assert_eq!(
        e.java_methods.classes["java/util/Random"].state,
        State::Uninitialized
    );
    let float = types::resolve(&mut e, OWNER, "F").unwrap();
    let fields = &e.java_methods.classes["java/lang/Float"].fields;
    assert_eq!(
        fields[&("TYPE".into(), "Ljava/lang/Class;".into())],
        Value::Reference(float)
    );
    assert_eq!(
        fields[&("NEGATIVE_INFINITY".into(), "F".into())],
        Value::FloatBits(f32::NEG_INFINITY.to_bits())
    );
    let fields = &e.java_methods.classes[OWNER].fields;
    assert_eq!(
        fields[&("negativeZeroFloatBits".into(), "J".into())],
        Value::Long(i64::from(i32::MIN))
    );
    assert_eq!(
        fields[&("negativeZeroDoubleBits".into(), "J".into())],
        Value::Long(i64::MIN)
    );
    for (key, value) in [
        ("TAU", std::f64::consts::TAU),
        ("twoToTheDoubleScaleUp", 2.0f64.powi(512)),
        ("twoToTheDoubleScaleDown", 2.0f64.powi(-512)),
    ] {
        assert_eq!(
            fields[&(key.into(), "D".into())],
            Value::DoubleBits(value.to_bits())
        );
    }
}

#[test]
fn dex_and_jni_advance_the_same_lazy_generator() {
    let mut e = Engine::new().unwrap();
    e.configure_clock(Duration::ZERO, Duration::from_nanos(13))
        .unwrap();
    jni::install_jvm(&mut e).unwrap();
    let class = e.intern_class(OWNER).unwrap();
    let mirror = call(&mut e, 21, &[class]);
    let addr = e.alloc_data(11, 8).unwrap();
    e.write(addr, b"random\0()D\0").unwrap();
    let method = call(&mut e, 113, &[mirror, addr, addr + 7]);
    assert_ne!(method, 0);
    assert_eq!(e.java_methods.classes[HOLDER].state, State::Uninitialized);
    let seed = 8_682_522_807_148_012i64.wrapping_mul(1_181_783_497_276_652_981) ^ 0x0d;
    let control = e.new_java_random(Some(seed)).unwrap();
    let source = bootstrap_method_source("Ljava/lang/Math;", "random", "D", "D");
    for opcode in [0x0071, 0x0077] {
        let m = ordinary("()D", 2, 0, &[opcode, 0, 0, 0x000b, 0x0010]);
        let value =
            execute_static("java/lang/Object", &m, Some(&source), &[], Some(&mut e)).unwrap();
        let expected = crate::java::bootstrap::random::invoke(&mut e, control, "()D", &[]).unwrap();
        assert_eq!(value, expected);
        call(&mut e, 138, &[mirror, method]);
        let bits = e.uc.reg_read(RegisterARM64::D0).unwrap();
        assert_eq!(
            Returned::Wide(bits),
            crate::java::bootstrap::random::invoke(&mut e, control, "()D", &[]).unwrap()
        );
    }
}
