//! Android 16 Log.java simple String overloads and the default main log buffer.
//! This guest sink never forwards message text to host logging or diagnostics.
use crate::java::{
    constructors,
    fields::{self, Operand},
    instances,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
use std::collections::VecDeque;

pub(in crate::java) const OWNER: &str = "android/util/Log";
mod lines;
pub(in crate::java) const WITH_TRACE: &str =
    "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/Throwable;)I";
const TRACE: &str = "(Ljava/lang/Throwable;)Ljava/lang/String;";
const SIGNATURE: &str = "(Ljava/lang/String;Ljava/lang/String;)I";
const LEVELS: [&str; 5] = ["v", "d", "i", "w", "e"];
const MAX_RECORDS: usize = 256;

#[derive(Default)]
pub(crate) struct MainLog {
    records: VecDeque<Vec<u8>>,
    minimum: Option<u8>,
    default_tag: Option<Vec<u8>>,
}

impl MainLog {
    // Android 16 android_util_Log.cpp:45–46, liblog/properties.cpp:243–255.
    // Without log.tag overrides, Log.isLoggable falls back to INFO.
    pub(super) fn is_loggable(&self, priority: u8) -> bool {
        priority >= self.minimum.unwrap_or(4)
    }

    #[cfg(test)]
    pub(in crate::java) fn records(&self) -> &VecDeque<Vec<u8>> {
        &self.records
    }

    pub(super) fn write(
        &mut self,
        priority: u8,
        tag: Option<&[u8]>,
        message: &[u8],
    ) -> Result<i32, Error> {
        // No log.tag.* properties in the pinned device property store.
        if priority < self.minimum.unwrap_or(2) {
            return Ok(-1);
        }
        let tag = tag.or(self.default_tag.as_deref()).ok_or_else(|| {
            Error::JavaLinkingUnavailable("missing guest program name for null log tag".into())
        })?;
        let mut record = Vec::with_capacity((3 + tag.len() + message.len()).min(4068));
        record.push(priority);
        for data in [tag, message] {
            let take = data.len().min(4068 - record.len());
            record.extend_from_slice(&data[..take]);
            if record.len() < 4068 {
                record.push(0);
            }
        }
        if self.records.len() == MAX_RECORDS {
            self.records.pop_front();
        }
        self.records.push_back(record);
        Ok(1)
    }
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let handler = instances::allocate(e, OWNER, "Landroid/util/Log$1;")?;
    constructors::bootstrap(e, handler, "android/util/Log$1", &[])?;
    fields::write(
        e,
        OWNER,
        "<clinit>",
        &MemberReference {
            owner: "Landroid/util/Log;".into(),
            name: "sWtfHandler".into(),
            descriptor: "Landroid/util/Log$TerribleFailureHandler;".into(),
        },
        2,
        Operand::Reference(handler),
    )
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    LEVELS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .flat_map(|name| {
            [SIGNATURE, WITH_TRACE].map(|descriptor| Method {
                name: name.into(),
                descriptor: descriptor.into(),
                access_flags: 9,
                code: None,
            })
        })
        .chain((owner == OWNER).then(|| Method {
            name: "getStackTraceString".into(),
            descriptor: TRACE.into(),
            access_flags: 9,
            code: None,
        }))
}

pub(in crate::java) fn trace_string(e: &mut Engine, object: u64) -> Result<u64, Error> {
    if object == 0 {
        return e.intern_utf16_string(&[]);
    }
    // Only pinned exception hierarchies are accepted by the renderer.
    let text = constructors::throwable::render(e, object, String::new())?;
    e.new_string(&text)
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    if owner != OWNER
        || !((name == "getStackTraceString" && descriptor == TRACE)
            || (LEVELS.contains(&name) && matches!(descriptor, SIGNATURE | WITH_TRACE)))
    {
        return Ok(false);
    }
    if !e.java_methods.classes.get(OWNER).is_some_and(|class| {
        class.source.is_none()
            && matches!(
                class.bootstrap_shape.as_ref().map(|s| s.initializer),
                Some(super::shapes::Initializer::Log)
            )
            && class.definition.methods.iter().any(|m| {
                m.name == name
                    && m.descriptor == descriptor
                    && m.access_flags == 9
                    && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "unexpected Log declaration".into(),
        ));
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    name: &str,
    tag: u64,
    message: u64,
    exception: Option<u64>,
) -> Result<u32, Error> {
    let priority = LEVELS
        .iter()
        .position(|s| *s == name)
        .ok_or_else(|| Error::InvalidJavaMethod("unknown Log priority".into()))?
        as u8
        + 2;
    if let Some(object) = exception {
        return lines::printlns(e, priority, tag, message, object);
    }
    if message == 0 {
        return Err(Error::UncaughtJavaException {
            object: constructors::throwable::null_with_message(e, "println needs a message")?,
        });
    }
    let bytes = |id| strings::contents(e, id).map(|units| strings::encode_art_utf8(&units));
    let tag = (tag != 0).then(|| bytes(tag)).transpose()?;
    let msg = bytes(message)?;
    Ok(e.main_log.write(priority, tag.as_deref(), &msg)? as u32)
}

// Android 16 Slog.java:141–142 routes w(tag,msg) to LOG_ID_SYSTEM.
// The priority threshold is process-wide, but the records are separate.
pub(in crate::java) fn system_warning(
    e: &mut Engine,
    tag: &[u8],
    message: &[u8],
) -> Result<(), Error> {
    crate::java::classes::initialize_engine(e, OWNER, e.current_tid)?;
    e.system_log.write(5, Some(tag), message).map(|_| ())
}

impl Engine {
    /// Supply the guest's default tag and optional process priority threshold.
    /// No host program name or host logging state is consulted.
    pub fn configure_android_log(&mut self, tag: &str, minimum: Option<u8>) -> Result<(), Error> {
        if tag.contains('\0') || minimum.is_some_and(|p| !(2..=8).contains(&p)) {
            return Err(Error::DeviceProfile(
                "invalid Android log tag or priority".into(),
            ));
        }
        self.main_log.default_tag = Some(tag.as_bytes().to_vec());
        self.main_log.minimum = minimum;
        self.system_log.minimum = minimum;
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{classes, instances::Construction, values::Value};
    #[test]
    fn stack_trace_string_keeps_null_empty_and_does_not_publish_logs() {
        let mut e = Engine::new().unwrap();
        let empty = e.intern_utf16_string(&[]).unwrap();
        assert_eq!(trace_string(&mut e, 0).unwrap(), empty);
        let npe = constructors::throwable::null_with_message(&mut e, "missing context").unwrap();
        let id = trace_string(&mut e, npe).unwrap();
        let second = trace_string(&mut e, npe).unwrap();
        assert_ne!(id, second);
        for text in [id, second] {
            assert_eq!(
                String::from_utf16(&strings::contents(&e, text).unwrap()).unwrap(),
                "java.lang.NullPointerException: missing context\n"
            );
        }
        assert!(e.main_log.records.is_empty());
        assert_eq!(crate::stdio::captured_stderr(&e), b"");
    }

    #[test]
    fn android_log_handler_and_payload_stay_in_the_guest() {
        let mut e = Engine::new().unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let slot = (
            "sWtfHandler".into(),
            "Landroid/util/Log$TerribleFailureHandler;".into(),
        );
        let Value::Reference(handler) = e.java_methods.classes[OWNER].fields[&slot] else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&handler].construction,
            Construction::Complete
        );
        assert_eq!(
            e.java_methods.classes["android/util/Log$TerribleFailureHandler"].state,
            classes::State::Uninitialized
        );
        let tag = e.new_string("T").unwrap();
        let text = e.new_string("a\0b").unwrap();
        assert_eq!(invoke(&mut e, "e", tag, text, None).unwrap(), 1);
        assert_eq!(e.main_log.records[0], b"\x06T\0a\xc0\x80b\0");
        assert!(matches!(
            invoke(&mut e, "d", tag, 0, None),
            Err(Error::UncaughtJavaException { .. })
        ));
        e.configure_android_log("guest", Some(4)).unwrap();
        assert_eq!(invoke(&mut e, "d", tag, text, None).unwrap(), u32::MAX);
        assert_eq!(e.main_log.records.len(), 1);
        assert_eq!(invoke(&mut e, "i", 0, text, None).unwrap(), 1);
        assert_eq!(e.main_log.records[1], b"\x04guest\0a\xc0\x80b\0");
    }
    #[test]
    fn logd_payload_truncates_bytes_without_an_extra_terminator() {
        let mut log = MainLog::default();
        for _ in 0..=MAX_RECORDS {
            log.write(2, Some(b"t"), &[b'x'; 4066]).unwrap();
        }
        assert_eq!(log.records.len(), MAX_RECORDS);
        assert_eq!(log.records[0].len(), 4068);
        assert_eq!(log.records[0][4067], b'x');
        log.write(3, Some(&[b'y'; 4070]), b"z").unwrap();
        assert_eq!(log.records.back().unwrap()[1..], [b'y'; 4067]);
    }
}
