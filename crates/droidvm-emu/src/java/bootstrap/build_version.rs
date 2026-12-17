//! Build.java:335–413. Only fields supplied by the verified device profile.
use super::class_value::store;
use crate::java::fields::Operand;
use crate::{Engine, Error};

const OWNER: &str = "android/os/Build$VERSION";
const STRING: &str = "Ljava/lang/String;";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    // Validate the entire supported snapshot before publishing any field.
    let incremental = e
        .properties
        .required_text("ro.build.version.incremental")?
        .to_owned();
    let release = e
        .properties
        .required_text("ro.build.version.release")?
        .to_owned();
    let sdk = e
        .properties
        .required_text("ro.build.version.sdk")?
        .to_owned();
    let number = sdk
        .parse::<i32>()
        .map_err(|_| Error::DeviceProfile("invalid OS SDK".into()))?;
    for (field, value) in [
        ("INCREMENTAL", incremental),
        ("RELEASE", release),
        ("SDK", sdk),
    ] {
        let text = e.new_string(&value)?;
        store(e, OWNER, field, STRING, Operand::Reference(text))?;
    }
    store(e, OWNER, "SDK_INT", "I", Operand::Word(number as u32))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, values::Value};
    #[test]
    fn build_version_reuses_the_process_snapshot() {
        let mut e = Engine::new().unwrap();
        e.properties = crate::properties::Store::device_fixture();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let fields = e.java_methods.classes[OWNER].fields.clone();
        assert_eq!(fields[&("SDK_INT".into(), "I".into())], Value::Int(36));
        for (name, prop) in [
            ("SDK", "sdk"),
            ("RELEASE", "release"),
            ("INCREMENTAL", "incremental"),
        ] {
            let Value::Reference(id) = fields[&(name.into(), STRING.into())] else {
                panic!()
            };
            let units = crate::strings::contents(&e, id).unwrap();
            assert!(units.iter().copied().eq(e
                .properties
                .required_text(&format!("ro.build.version.{prop}"))
                .unwrap()
                .encode_utf16()));
        }
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(e.java_methods.classes[OWNER].fields, fields);
        assert!(!fields.contains_key(&("SDK_INT_FULL".into(), "I".into())));
    }

    #[test]
    fn build_version_without_device_does_not_publish_constants() {
        let mut e = Engine::new().unwrap();
        let before = e.java_methods.classes[OWNER].fields.clone();
        assert!(matches!(
            classes::initialize_engine(&mut e, OWNER, 1),
            Err(Error::DeviceProfile(_))
        ));
        assert_eq!(e.java_methods.classes[OWNER].fields, before);
    }
}
