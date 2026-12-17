//! Android 16 ContextImpl.java:2052–2059, StackTrace.java:23–26,
//! Service.java:1095–1104. Only record a completed, same-package start.
use super::{array_map, class_value::store};
use crate::java::{
    constructors::throwable,
    fields::{self, Operand},
    monitor,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "android/app/Service";
const KEY: &str = "sStartForegroundServiceStackTraces";
const MAP: &str = "Landroid/util/ArrayMap;";
const MESSAGE: &str = "Last startServiceCommon() call for this service was made here";

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let id = array_map::create(e, 0)?;
    store(e, OWNER, KEY, MAP, Operand::Reference(id))
}

fn traces(e: &mut Engine) -> Result<u64, Error> {
    let field = MemberReference {
        owner: format!("L{OWNER};"),
        name: KEY.into(),
        descriptor: MAP.into(),
    };
    match fields::read(e, OWNER, &field, 2)? {
        Operand::Reference(map) if map != 0 => Ok(map),
        _ => Err(Error::InvalidJavaField(KEY.into())),
    }
}

pub(in crate::java) fn record_start(e: &mut Engine, class: u64) -> Result<(), Error> {
    // ContextImpl constructs the argument before invoking the static setter.
    let text = e.intern_utf16_string(&MESSAGE.encode_utf16().collect::<Vec<_>>())?;
    let trace = throwable::construct_native(
        e,
        "android/app/StackTrace",
        throwable::Message::Reference(text),
    )?;
    let map = traces(e)?;
    monitor::synchronized(e, map, |e| array_map::put_string(e, map, class, trace))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, values::Value};

    #[test]
    fn captured_start_keeps_the_callers_pc_and_uses_the_shared_message() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let class = e.new_string("org.example.UploadService").unwrap();
        e.java_methods.frames.push((
            crate::java::Key {
                class: "android/app/Application".into(),
                name: "onCreate".into(),
                descriptor: "()V".into(),
                is_static: false,
            },
            23,
        ));
        e.java_methods.execution_depth = 1;
        record_start(&mut e, class).unwrap();
        let map = traces(&mut e).unwrap();
        let trace = array_map::lookup_string(&mut e, map, class).unwrap();
        let instance = &e.java_instances.values[&trace];
        assert_eq!(instance.class, "android/app/StackTrace");
        let Value::Reference(stack) = instance.fields[&(
            "java/lang/Throwable".into(),
            "backtrace".into(),
            "Ljava/lang/Object;".into(),
        )] else {
            panic!()
        };
        assert_eq!(arrays::length(&e, stack).unwrap(), 2);
        let data = arrays::get_reference(&e, stack, 0).unwrap();
        assert_eq!(arrays::element(&e, data, 1).unwrap().1, 23u64.to_le_bytes());
        assert_eq!(
            throwable::message(&mut e, trace).unwrap(),
            e.intern_utf16_string(&MESSAGE.encode_utf16().collect::<Vec<_>>())
                .unwrap()
        );
        assert_eq!(crate::jni::pending(&e), None);
    }

    #[test]
    fn replaces_only_the_equal_service_name_and_preserves_collisions() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let map = traces(&mut e).unwrap();
        let names = ["Aa", "BB", "zzzzzz", "A"].map(|s| e.new_string(s).unwrap());
        for class in names {
            record_start(&mut e, class).unwrap();
        }
        let old = names.map(|key| array_map::lookup_string(&mut e, map, key).unwrap());
        let equal = e.new_string("Aa").unwrap();
        record_start(&mut e, equal).unwrap();
        let fresh = names.map(|key| array_map::lookup_string(&mut e, map, key).unwrap());
        assert_ne!(fresh[0], old[0]);
        assert_eq!(&fresh[1..], &old[1..]);
        assert_eq!(array_map::size(&e, map).unwrap(), 4);
        let other = e.new_string("additional").unwrap();
        record_start(&mut e, other).unwrap();
        assert_eq!(array_map::size(&e, map).unwrap(), 5);
        assert_ne!(array_map::lookup_string(&mut e, map, other).unwrap(), 0);
        assert_eq!(
            names.map(|key| array_map::lookup_string(&mut e, map, key).unwrap()),
            fresh
        );
    }
}
