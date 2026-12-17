// Android 16 ContentResolver.java:259–260,615–624,774–807.
// The Build timeout is supplied from the same snapshot as native properties.
use super::class_value::store;
use crate::java::{arrays, fields::Operand};
use crate::{Engine, Error};

const OWNER: &str = "android/content/ContentResolver";
const ACTION: &str = "com.android.sync.SYNC_CONN_STATUS_CHANGED";
const INTENT: &str = "Landroid/content/Intent;";
const STRINGS: &str = "[Ljava/lang/String;";
const ERRORS: [&str; 8] = [
    "already-in-progress",
    "authentication-error",
    "io-error",
    "parse-error",
    "conflict",
    "too-many-deletions",
    "too-many-retries",
    "internal-error",
];
const TIMEOUTS: [(&str, i32); 5] = [
    ("SLOW_THRESHOLD_MILLIS", 500),
    ("CONTENT_PROVIDER_PUBLISH_TIMEOUT_MILLIS", 10_000),
    ("CONTENT_PROVIDER_READY_TIMEOUT_MILLIS", 20_000),
    ("CONTENT_PROVIDER_TIMEOUT_MILLIS", 3_000),
    ("REMOTE_CONTENT_PROVIDER_TIMEOUT_MILLIS", 23_000),
];

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let multiplier = e.hardware_timeout_multiplier()?;
    let action = e.intern_utf16_string(&ACTION.encode_utf16().collect::<Vec<_>>())?;
    let intent = e.new_action_intent(action)?;
    store(
        e,
        OWNER,
        "ACTION_SYNC_CONN_STATUS_CHANGED",
        INTENT,
        Operand::Reference(intent),
    )?;
    let names = arrays::allocate(e, OWNER, STRINGS, ERRORS.len() as i32)?;
    for (i, text) in ERRORS.iter().enumerate() {
        let literal = e.intern_utf16_string(&text.encode_utf16().collect::<Vec<_>>())?;
        arrays::put_reference(e, names, i as i32, literal)?;
    }
    store(
        e,
        OWNER,
        "SYNC_ERROR_NAMES",
        STRINGS,
        Operand::Reference(names),
    )?;
    for (field, base) in TIMEOUTS {
        store(
            e,
            OWNER,
            field,
            "I",
            Operand::Word(base.wrapping_mul(multiplier) as u32),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, values::Value};
    #[test]
    fn content_resolver_initializes_action_error_names_and_wrapping_timeouts() {
        for (property, expected) in [
            (None, [500, 10000, 20000, 3000, 23000]),
            (Some(3), [1500, 30000, 60000, 9000, 69000]),
            (Some(i32::MAX), [-500, -10000, -20000, -3000, -23000]),
        ] {
            let mut e = Engine::new().unwrap();
            crate::jni::start_main(&mut e).unwrap();
            e.configure_hardware_timeout(property).unwrap();
            classes::initialize_engine(&mut e, OWNER, 1).unwrap();
            let fields = &e.java_methods.classes[OWNER].fields;
            for ((key, _), value) in TIMEOUTS.into_iter().zip(expected) {
                assert_eq!(fields[&(key.into(), "I".into())], Value::Int(value));
            }
            let Value::Reference(intent) =
                fields[&("ACTION_SYNC_CONN_STATUS_CHANGED".into(), INTENT.into())]
            else {
                panic!()
            };
            let Value::Reference(action) = e.java_instances.values[&intent].fields[&(
                "android/content/Intent".into(),
                "mAction".into(),
                "Ljava/lang/String;".into(),
            )] else {
                panic!()
            };
            assert!(crate::strings::contents(&e, action)
                .unwrap()
                .iter()
                .copied()
                .eq(ACTION.encode_utf16()));
            let Value::Reference(names) = fields[&("SYNC_ERROR_NAMES".into(), STRINGS.into())]
            else {
                panic!()
            };
            assert_eq!(arrays::length(&e, names).unwrap(), 8);
            for (index, text) in ERRORS.iter().enumerate() {
                let id = arrays::get_reference(&e, names, index as i32).unwrap();
                assert!(crate::strings::contents(&e, id)
                    .unwrap()
                    .iter()
                    .copied()
                    .eq(text.encode_utf16()));
            }
            assert_eq!(
                e.java_methods.classes["java/util/Random"].state,
                classes::State::Uninitialized
            );
            assert_eq!(
                fields[&(
                    "sContentService".into(),
                    "Landroid/content/IContentService;".into()
                )],
                Value::Reference(0)
            );
        }
    }

    #[test]
    fn unknown_timeout_never_publishes_an_intent() {
        let mut e = Engine::new().unwrap();
        assert!(matches!(
            classes::initialize_engine(&mut e, OWNER, 1),
            Err(Error::DeviceProfile(_))
        ));
        assert_eq!(
            e.java_methods.classes["android/content/Intent"].state,
            classes::State::Uninitialized
        );
    }
}
