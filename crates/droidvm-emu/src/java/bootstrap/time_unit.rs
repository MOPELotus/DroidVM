//! Android 16 TimeUnit.java:72–144,153–165,251–358.
//! The class and field layout is pinned in `time_unit.json`.
use crate::java::{
    bytecode::{Register, Returned},
    constructors::assign,
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const UNITS: [(&str, &str, i64); 7] = [
    ("NANOSECONDS", "toNanos", 1),
    ("MICROSECONDS", "toMicros", 1_000),
    ("MILLISECONDS", "toMillis", 1_000_000),
    ("SECONDS", "toSeconds", 1_000_000_000),
    ("MINUTES", "toMinutes", 60_000_000_000),
    ("HOURS", "toHours", 3_600_000_000_000),
    ("DAYS", "toDays", 86_400_000_000_000),
];

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid TimeUnit".into())
}

pub(in crate::java) const UNIT: &str = "java/util/concurrent/TimeUnit";
pub(super) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    super::class_value::initialize_enum_constants(e, name, UNITS.map(|(label, _, _)| label))?;
    for (label, _, scale) in UNITS {
        let Value::Reference(id) =
            e.java_methods.classes[name].fields[&(label.into(), format!("L{name};"))]
        else {
            return Err(invalid());
        };
        assign(e, id, name, "scale", "J", Value::Long(scale))?;
        for (max, ratio, base) in [
            ("maxNanos", "", 1),
            ("maxMicros", "microRatio", 1000),
            ("maxMillis", "milliRatio", 1_000_000),
            ("maxSecs", "secRatio", 1_000_000_000),
        ] {
            let r = scale.max(base) / scale.min(base);
            assign(e, id, name, max, "J", Value::Long(i64::MAX / r))?;
            if base == 1000 {
                assign(e, id, name, ratio, "J", Value::Long(r))?;
            } else if base > 1000 {
                assign(e, id, name, ratio, "I", Value::Int(r as i32))?;
            }
        }
    }
    Ok(())
}

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    UNITS
        .into_iter()
        .filter(move |_| class == UNIT)
        .map(|(_, name, _)| Method {
            name: name.into(),
            descriptor: "(J)J".into(),
            access_flags: 1,
            code: None,
        })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != UNIT || desc != "(J)J" || !UNITS.iter().any(|(_, method, _)| *method == name) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(owner).is_some_and(|class| {
        class.source.is_none()
            && class.bootstrap_shape.is_some()
            && class.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 1 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unexpected TimeUnit conversion".into(),
        ));
    }
    Ok(true)
}

fn scale(e: &Engine, id: u64) -> Result<i64, Error> {
    let obj = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.class == UNIT && v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    match obj.fields.get(&(UNIT.into(), "scale".into(), "J".into())) {
        Some(&Value::Long(v)) if UNITS.iter().any(|&(_, _, s)| s == v) => Ok(v),
        _ => Err(invalid()),
    }
}

// TimeUnit.java:153–165. All scales are exact multiples of every smaller
// scale. Java division truncates toward zero and overflow clamps either way.
fn convert(source: i64, target: i64, duration: i64) -> i64 {
    if source < target {
        duration / (target / source)
    } else {
        duration.saturating_mul(source / target)
    }
}

pub(in crate::java) fn to_nanos(e: &Engine, id: u64, duration: i64) -> Result<i64, Error> {
    Ok(convert(scale(e, id)?, 1, duration))
}

pub(in crate::java) fn invoke(
    e: &Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    let [Register::Word(lo), Register::Word(hi)] = args else {
        return Err(Error::InvalidJavaMethod("expected long duration".into()));
    };
    let duration = (i64::from(*hi) << 32) | i64::from(*lo);
    let (_, _, target) = UNITS
        .iter()
        .find(|(_, method, _)| *method == name)
        .ok_or_else(invalid)?;
    Ok(Returned::Wide(
        convert(scale(e, id)?, *target, duration) as u64
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> Engine {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        crate::java::classes::initialize_engine(&mut e, UNIT, 1).unwrap();
        e
    }
    fn unit(e: &Engine, label: &str) -> u64 {
        let Value::Reference(id) =
            e.java_methods.classes[UNIT].fields[&(label.into(), format!("L{UNIT};"))]
        else {
            panic!()
        };
        id
    }
    #[test]
    fn all_conversions_round_toward_zero_and_saturate_at_long_limits() {
        let e = fixture();
        for (label, _, src) in UNITS {
            let id = unit(&e, label);
            assert_eq!(scale(&e, id).unwrap(), src);
            for (_, name, dst) in UNITS {
                assert!(declared(&e, UNIT, name, "(J)J").unwrap());
                let cutoff = i64::MAX / (src / dst).max(1);
                for n in [
                    i64::MIN,
                    i64::MAX,
                    -cutoff,
                    cutoff,
                    cutoff.saturating_add(1),
                    -cutoff - 1,
                    -1001,
                    -1,
                    0,
                    1,
                    1001,
                ] {
                    let args = [Register::Word(n as u32), Register::Word((n >> 32) as u32)];
                    let exact = i128::from(n) * i128::from(src) / i128::from(dst);
                    let expected = exact.clamp(i128::from(i64::MIN), i128::from(i64::MAX));
                    assert_eq!(
                        invoke(&e, id, name, &args).unwrap(),
                        Returned::Wide(expected as u64)
                    );
                }
            }
        }
    }

    #[test]
    fn milliseconds_require_a_real_constant_and_two_registers() {
        let e = fixture();
        let id = unit(&e, "MILLISECONDS");
        assert_eq!(to_nanos(&e, id, 123).unwrap(), 123_000_000);
        assert!(to_nanos(&e, 0, 123).is_err());
        assert!(invoke(&e, id, "toNanos", &[Register::Word(1)]).is_err());
        assert!(!declared(&e, UNIT, "toNanos", "(I)J").unwrap());
    }
}
