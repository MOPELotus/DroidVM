//! Android 16 Build fields backed by the explicit process property snapshot.
use super::class_value::store;
use crate::java::fields::Operand;
use crate::{Engine, Error};
const OWNER: &str = "android/os/Build";
const STRING: &str = "Ljava/lang/String;";
const PROPERTIES: &[(&str, &str)] = &[
    ("MODEL", "ro.product.model"),
    ("MANUFACTURER", "ro.product.manufacturer"),
    ("BRAND", "ro.product.brand"),
    ("DEVICE", "ro.product.device"),
    ("BOARD", "ro.product.board"),
    ("PRODUCT", "ro.product.name"),
    ("HARDWARE", "ro.hardware"),
    ("ID", "ro.build.id"),
    ("TYPE", "ro.build.type"),
    ("TAGS", "ro.build.tags"),
    ("FINGERPRINT", "ro.build.fingerprint"),
];
pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    // Validate the entire input snapshot before publishing any field.
    let values = PROPERTIES
        .iter()
        .map(|&(field, property)| Ok((field, e.properties.required_text(property)?.to_owned())))
        .collect::<Result<Vec<_>, Error>>()?;
    for (field, value) in values {
        let text = e.new_string(&value)?;
        store(e, OWNER, field, STRING, Operand::Reference(text))?;
    }
    let unknown = e.new_string("unknown")?;
    store(e, OWNER, "UNKNOWN", STRING, Operand::Reference(unknown))
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, values::Value};
    #[test]
    fn build_publishes_the_process_snapshot_and_unknown() {
        let mut e = Engine::new().unwrap();
        e.properties = crate::properties::Store::device_fixture();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let fields = &e.java_methods.classes[OWNER].fields;
        assert_eq!(fields.len(), 12);
        for (name, expected) in PROPERTIES
            .iter()
            .map(|&(name, property)| (name, e.properties.required_text(property).unwrap()))
            .chain(std::iter::once(("UNKNOWN", "unknown")))
        {
            let Value::Reference(id) = fields[&(name.into(), STRING.into())] else {
                panic!("expected string {name}")
            };
            assert!(crate::strings::contents(&e, id)
                .unwrap()
                .iter()
                .copied()
                .eq(expected.encode_utf16()));
        }
    }
    #[test]
    fn build_without_device_does_not_publish_any_field() {
        let mut e = Engine::new().unwrap();
        let before = e.java_methods.classes[OWNER].fields.clone();
        assert!(matches!(
            classes::initialize_engine(&mut e, OWNER, 1),
            Err(Error::DeviceProfile(_))
        ));
        assert_eq!(e.java_methods.classes[OWNER].fields, before);
        assert!(before.values().all(|value| *value == Value::Reference(0)));
    }
    #[test]
    fn build_initialization_is_idempotent() {
        let mut e = Engine::new().unwrap();
        e.properties = crate::properties::Store::device_fixture();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let before = e.java_methods.classes[OWNER].fields.clone();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(e.java_methods.classes[OWNER].fields, before);
    }
    #[test]
    fn build_declares_only_supported_sdk_fields() {
        let e = Engine::new().unwrap();
        let definition = &e.java_methods.classes[OWNER].definition;
        assert_eq!(definition.fields.len(), 12);
        for field in &definition.fields {
            assert!(
                field.name == "UNKNOWN" || PROPERTIES.iter().any(|&(name, _)| name == field.name)
            );
            assert_eq!(field.descriptor, STRING);
            assert_eq!(field.access_flags, 25);
            assert!(field.is_static);
        }
        assert!(definition.methods.is_empty());
        for name in [
            "CPU_ABI",
            "CPU_ABI2",
            "SUPPORTED_ABIS",
            "SUPPORTED_32_BIT_ABIS",
            "SUPPORTED_64_BIT_ABIS",
            "DISPLAY",
            "BOOTLOADER",
            "USER",
            "HOST",
            "TIME",
            "SOC_MODEL",
            "SOC_MANUFACTURER",
            "RADIO",
            "SKU",
            "ODM_SKU",
            "SERIAL",
        ] {
            assert!(!definition.fields.iter().any(|field| field.name == name));
        }
    }
}
