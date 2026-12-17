//! Android 16 Math.java:974–976,1012–1014,2185–2186,3625–3636.
//! Only the nested holder creates the generator. Other uses of Math
//! must leave Random's seed uniquifier untouched.
use super::{class_value::store, random};
use crate::java::{bytecode::Returned, classes, fields::Operand, types, values::Value};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;
const OWNER: &str = "java/lang/Math";
const HOLDER: &str = "java/lang/Math$RandomNumberGeneratorHolder";
const TYPE: &str = "Ljava/util/Random;";
const GENERATOR: &str = "randomNumberGenerator";

pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    if owner == HOLDER {
        let id = e.new_java_random(None)?;
        return store(e, HOLDER, GENERATOR, TYPE, Operand::Reference(id));
    }
    if !matches!(owner, OWNER | "java/lang/Float") {
        return Err(Error::JavaClassInitializationUnavailable(owner.into()));
    }
    // Class.java:3995–4006. The generated assertion guard is true.
    e.intern_class(owner)?;
    store(e, owner, "$assertionsDisabled", "Z", Operand::Word(1))?;
    if owner == "java/lang/Float" {
        let mirror = types::resolve(e, owner, "F")?;
        return store(
            e,
            owner,
            "TYPE",
            "Ljava/lang/Class;",
            Operand::Reference(mirror),
        );
    }
    classes::initialize_engine(e, "java/lang/Float", e.current_tid)?;
    // floatToRawIntBits returns a signed int, widened to long.
    store(
        e,
        owner,
        "negativeZeroFloatBits",
        "J",
        Operand::Wide(i64::from(i32::MIN) as u64),
    )?;
    classes::initialize_engine(e, "java/lang/Double", e.current_tid)?;
    store(
        e,
        owner,
        "negativeZeroDoubleBits",
        "J",
        Operand::Wide((-0.0f64).to_bits()),
    )?;
    for (field, exponent) in [
        ("twoToTheDoubleScaleUp", 512),
        ("twoToTheDoubleScaleDown", -512),
    ] {
        store(
            e,
            owner,
            field,
            "D",
            Operand::Wide(((1023 + exponent) as u64) << 52),
        )?;
    }
    Ok(())
}

pub(in crate::java) fn definition(owner: &str) -> Option<Method> {
    (owner == OWNER).then(|| Method {
        name: "random".into(),
        descriptor: "()D".into(),
        access_flags: 9,
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || name != "random" || desc != "()D" {
        return Ok(false);
    }
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod("missing Math.random".into()));
    }
    Ok(true)
}

pub(in crate::java) fn next(e: &mut Engine) -> Result<f64, Error> {
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    classes::initialize_engine(e, HOLDER, e.current_tid)?;
    let Value::Reference(generator) =
        e.java_methods.classes[HOLDER].fields[&(GENERATOR.into(), TYPE.into())]
    else {
        return Err(Error::InvalidJavaField(GENERATOR.into()));
    };
    match random::invoke(e, generator, "()D", &[])? {
        Returned::Wide(bits) => Ok(f64::from_bits(bits)),
        _ => Err(Error::InvalidJavaMethod("Random.nextDouble".into())),
    }
}
