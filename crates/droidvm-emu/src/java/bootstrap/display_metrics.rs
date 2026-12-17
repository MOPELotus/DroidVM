//! Android 16 DisplayMetrics.java:96,288–297,436–451,508–514.
use super::class_value::store;
use crate::java::{classes::State, fields::Operand, instances::Construction, values::Value};
use crate::{Engine, Error};

const METRICS: &str = "android/util/DisplayMetrics";

const CONVERTER: &str = "Landroid/content/res/FontScaleConverter;";

impl Engine {
    /// Reset an existing guest `DisplayMetrics` using the current mutable device density.
    /// The public Java constructor leaves all fields at their zero values.
    pub fn reset_display_metrics(&mut self, id: u64) -> Result<(), Error> {
        let object = self
            .java_instances
            .values
            .get_mut(&id)
            .filter(|o| o.class == METRICS && o.construction == Construction::Complete)
            .ok_or_else(|| Error::InvalidJavaObject(METRICS.into()))?;
        let Some(&Value::Int(dpi)) = self.java_methods.classes[METRICS]
            .fields
            .get(&("DENSITY_DEVICE".into(), "I".into()))
        else {
            return Err(Error::InvalidJavaField("DENSITY_DEVICE".into()));
        };
        // Java converts the integer to a float before dividing by DENSITY_DEFAULT.
        #[expect(clippy::cast_precision_loss)]
        let physical = dpi as f32;
        let scale = (physical / 160.0_f32).to_bits();
        let xy = physical.to_bits();
        let updates = [
            ("widthPixels", "I", Value::Int(0)),
            ("heightPixels", "I", Value::Int(0)),
            ("density", "F", Value::FloatBits(scale)),
            ("densityDpi", "I", Value::Int(dpi)),
            ("scaledDensity", "F", Value::FloatBits(scale)),
            ("xdpi", "F", Value::FloatBits(xy)),
            ("ydpi", "F", Value::FloatBits(xy)),
            ("noncompatWidthPixels", "I", Value::Int(0)),
            ("noncompatHeightPixels", "I", Value::Int(0)),
            ("noncompatDensity", "F", Value::FloatBits(scale)),
            ("noncompatDensityDpi", "I", Value::Int(dpi)),
            ("noncompatScaledDensity", "F", Value::FloatBits(scale)),
            ("noncompatXdpi", "F", Value::FloatBits(xy)),
            ("noncompatYdpi", "F", Value::FloatBits(xy)),
            ("fontScaleConverter", CONVERTER, Value::Reference(0)),
        ]
        .map(|(name, ty, value)| ((METRICS.into(), String::from(name), ty.into()), value));
        for (key, _) in &updates {
            if !object.fields.contains_key(key) {
                return Err(Error::InvalidJavaField(key.1.clone()));
            }
        }
        object.fields.extend(updates);
        Ok(())
    }

    /// Supply the immutable guest LCD property snapshot before startup. None
    /// explicitly denotes an absent key. This is independent of logical DPI.
    pub fn configure_display_properties(
        &mut self,
        panel: Option<i32>,
        emulator: Option<i32>,
    ) -> Result<(), Error> {
        if self.java_methods.classes[METRICS].state != State::Uninitialized {
            return Err(Error::DeviceProfile(
                "display metrics initialization already started".into(),
            ));
        }
        self.properties.bind_density(panel, emulator)
    }
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    for name in ["DENSITY_DEVICE", "DENSITY_DEVICE_STABLE"] {
        let value = e.properties.device_density()?;
        store(e, METRICS, name, "I", Operand::Word(value))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::bootstrap::new_default;

    #[test]
    fn density_precedence_and_empty_constructor_are_independent() {
        for (panel, emulator, expected) in [
            (None, None, 160),
            (Some(420), None, 420),
            (Some(420), Some(480), 480),
            (None, Some(320), 320),
        ] {
            let mut e = Engine::new().unwrap();
            assert!(e.configure_display_properties(Some(250), Some(-1)).is_err());
            e.configure_display_properties(panel, emulator).unwrap();
            assert!(e.configure_display_properties(None, None).is_err());
            let id = new_default(&mut e, METRICS, "Landroid/util/DisplayMetrics;").unwrap();
            for name in ["DENSITY_DEVICE", "DENSITY_DEVICE_STABLE"] {
                assert_eq!(
                    e.java_methods.classes[METRICS].fields[&(name.into(), "I".into())],
                    Value::Int(expected)
                );
            }
            let fields = &e.java_instances.values[&id].fields;
            assert_eq!(
                fields[&(METRICS.into(), "densityDpi".into(), "I".into())],
                Value::Int(0)
            );
            assert_eq!(
                fields[&(METRICS.into(), "density".into(), "F".into())],
                Value::FloatBits(0)
            );
        }
    }

    #[test]
    fn reset_uses_mutable_density_and_clears_dimensions_and_font_scaling() {
        let mut e = Engine::new().unwrap();
        e.configure_display_properties(Some(480), None).unwrap();
        let id = new_default(&mut e, METRICS, "Landroid/util/DisplayMetrics;").unwrap();
        let other = new_default(&mut e, METRICS, "Ljava/lang/Object;").unwrap();
        assert!(e.reset_display_metrics(0).is_err());
        assert!(e.reset_display_metrics(other).is_err());
        let key = |name: &str, ty: &str| (METRICS.into(), name.into(), ty.into());
        let fields = &mut e.java_instances.values.get_mut(&id).unwrap().fields;
        for name in [
            "widthPixels",
            "heightPixels",
            "noncompatWidthPixels",
            "noncompatHeightPixels",
        ] {
            fields.insert(key(name, "I"), Value::Int(999));
        }
        fields.insert(
            key("fontScaleConverter", CONVERTER),
            Value::Reference(other),
        );
        for (dpi, scale, xy) in [(420, 2.625_f32, 420.0_f32), (320, 2.0, 320.0)] {
            e.java_methods
                .classes
                .get_mut(METRICS)
                .unwrap()
                .fields
                .insert(("DENSITY_DEVICE".into(), "I".into()), Value::Int(dpi));
            e.reset_display_metrics(id).unwrap();
            let fields = &e.java_instances.values[&id].fields;
            for name in [
                "widthPixels",
                "heightPixels",
                "noncompatWidthPixels",
                "noncompatHeightPixels",
            ] {
                assert_eq!(fields[&key(name, "I")], Value::Int(0));
            }
            for name in ["densityDpi", "noncompatDensityDpi"] {
                assert_eq!(fields[&key(name, "I")], Value::Int(dpi));
            }
            for name in [
                "density",
                "scaledDensity",
                "noncompatDensity",
                "noncompatScaledDensity",
            ] {
                assert_eq!(fields[&key(name, "F")], Value::FloatBits(scale.to_bits()));
            }
            for name in ["xdpi", "ydpi", "noncompatXdpi", "noncompatYdpi"] {
                assert_eq!(fields[&key(name, "F")], Value::FloatBits(xy.to_bits()));
            }
            assert_eq!(
                fields[&key("fontScaleConverter", CONVERTER)],
                Value::Reference(0)
            );
            assert_eq!(
                e.java_methods.classes[METRICS].fields
                    [&("DENSITY_DEVICE_STABLE".into(), "I".into())],
                Value::Int(480)
            );
        }
    }

    #[test]
    fn unknown_properties_do_not_assume_the_default_density() {
        let mut e = Engine::new().unwrap();
        assert!(
            matches!(new_default(&mut e, METRICS, "Landroid/util/DisplayMetrics;"), Err(Error::DeviceProfile(reason)) if reason == "missing display property snapshot")
        );
        let class = &e.java_methods.classes[METRICS];
        assert_eq!(class.state, State::Uninitialized);
        for name in ["DENSITY_DEVICE", "DENSITY_DEVICE_STABLE"] {
            assert_eq!(class.fields[&(name.into(), "I".into())], Value::Int(0));
        }
        e.configure_display_properties(Some(420), None).unwrap();
        new_default(&mut e, METRICS, "Landroid/util/DisplayMetrics;").unwrap();
        assert_eq!(
            e.java_methods.classes[METRICS].fields[&("DENSITY_DEVICE_STABLE".into(), "I".into())],
            Value::Int(420)
        );
    }
}
