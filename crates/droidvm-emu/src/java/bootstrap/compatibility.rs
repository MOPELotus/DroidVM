//! Android 16 CompatibilityInfo.java:50–54,71–164,347–362,932–943.
use super::{class_value::store, parcelling};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const INFO: &str = "android/content/res/CompatibilityInfo";
const DEFAULT: &str = "android/content/res/CompatibilityInfo$1";
const TY: &str = "Landroid/content/res/CompatibilityInfo;";
const METRICS: &str = "Landroid/util/DisplayMetrics;";

fn metric(name: &str) -> MemberReference {
    MemberReference {
        owner: METRICS.into(),
        name: name.into(),
        descriptor: "I".into(),
    }
}

fn density(e: &mut Engine, name: &str) -> Result<i32, Error> {
    match fields::read(e, INFO, &metric(name), 0)? {
        Operand::Word(value) => Ok(value as i32),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let id = construct(e, &[INFO, DEFAULT], |e, id, owner| {
        if owner == INFO {
            let current = density(e, "DENSITY_DEVICE")?;
            let stable = density(e, "DENSITY_DEVICE_STABLE")?;
            // Java promotes each int to float before division, including rounding.
            #[expect(clippy::cast_precision_loss)]
            let ratio = stable as f32 / current as f32;
            for (name, value) in [
                ("applicationDisplayRotation", -1),
                ("mCompatibilityFlags", 4),
                ("applicationDensity", current),
            ] {
                assign(e, id, INFO, name, "I", Value::Int(value))?;
            }
            for (name, value) in [
                ("applicationScale", 1.0),
                ("applicationInvertedScale", 1.0),
                ("applicationDensityScale", ratio),
                ("applicationDensityInvertedScale", 1.0 / ratio),
            ] {
                assign(e, id, INFO, name, "F", Value::FloatBits(value.to_bits()))?;
            }
        }
        Ok(())
    })?;
    store(
        e,
        INFO,
        "DEFAULT_COMPATIBILITY_INFO",
        TY,
        Operand::Reference(id),
    )?;
    for name in ["sOverrideInvertedScale", "sOverrideDensityInvertScale"] {
        store(e, INFO, name, "F", Operand::Word(1f32.to_bits()))?;
    }
    store(
        e,
        INFO,
        "sOverrideDisplayRotation",
        "I",
        Operand::Word(u32::MAX),
    )?;
    parcelling::creator(e, INFO)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, instances::Construction};
    #[test]
    fn default_compatibility_uses_the_stable_density_and_a_separate_creator() {
        for (current, ratio) in [(480, 1.0_f32), (320, 1.5_f32)] {
            let mut e = Engine::new().unwrap();
            e.configure_display_properties(Some(480), None).unwrap();
            fields::write(
                &mut e,
                INFO,
                "test",
                &metric("DENSITY_DEVICE"),
                0,
                Operand::Word(current),
            )
            .unwrap();
            classes::initialize_engine(&mut e, INFO, 1).unwrap();
            let class = &e.java_methods.classes[INFO];
            let Value::Reference(id) =
                class.fields[&("DEFAULT_COMPATIBILITY_INFO".into(), TY.into())]
            else {
                panic!()
            };
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.class, DEFAULT);
            assert_eq!(obj.construction, Construction::Complete);
            for (name, n) in [
                ("mCompatibilityFlags", 4),
                ("applicationDensity", current as i32),
                ("applicationDisplayRotation", -1),
            ] {
                assert_eq!(
                    obj.fields[&(INFO.into(), name.into(), "I".into())],
                    Value::Int(n)
                );
            }
            for (name, n) in [
                ("applicationScale", 1.0),
                ("applicationInvertedScale", 1.0),
                ("applicationDensityScale", ratio),
                ("applicationDensityInvertedScale", 1.0 / ratio),
            ] {
                assert_eq!(
                    obj.fields[&(INFO.into(), name.into(), "F".into())],
                    Value::FloatBits(n.to_bits())
                );
            }
            let Value::Reference(creator) =
                class.fields[&("CREATOR".into(), "Landroid/os/Parcelable$Creator;".into())]
            else {
                panic!()
            };
            assert_eq!(e.java_instances.values[&creator].class, format!("{INFO}$2"));
            assert_eq!(
                class.fields[&("sOverrideDisplayRotation".into(), "I".into())],
                Value::Int(-1)
            );
            for name in ["sOverrideInvertedScale", "sOverrideDensityInvertScale"] {
                assert_eq!(
                    class.fields[&(name.into(), "F".into())],
                    Value::FloatBits(1f32.to_bits())
                );
            }
        }
    }
}
