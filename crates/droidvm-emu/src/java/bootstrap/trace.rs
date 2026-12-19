//! Android 16 Trace.java:46–123,181–183,450–535 and `android_os_Trace.cpp` lines 130–131.
use super::class_value::store;
use crate::java::{
    bytecode::{Register, Returned},
    constructors::throwable,
    fields::Operand,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::Method;

pub(in crate::java) const OWNER: &str = "android/os/Trace";
const APP: u32 = 1 << 12;
const ACTIVITY_MANAGER: u32 = 1 << 6;
const DATABASE: u32 = 1 << 20;
const METHODS: [(&str, &str); 7] = [
    ("isEnabled", "()Z"),
    ("isTagEnabled", "(J)Z"),
    ("beginSection", "(Ljava/lang/String;)V"),
    ("endSection", "()V"),
    ("beginAsyncSection", "(Ljava/lang/String;I)V"),
    ("endAsyncSection", "(Ljava/lang/String;I)V"),
    ("setCounter", "(Ljava/lang/String;J)V"),
];

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    // Retained for reflection only. Android 16 checks the native tag state
    // for every query and never reads this compatibility field.
    store(e, OWNER, "sEnabledTags", "J", Operand::Wide(1 << 63))?;
    store(e, OWNER, "sZygoteDebugFlags", "I", Operand::Word(0))
}

pub(super) fn database_enabled(e: &mut Engine) -> Result<bool, Error> {
    crate::java::classes::initialize_engine(e, OWNER, e.current_tid)?;
    e.database_trace_enabled
        .ok_or_else(|| Error::DeviceProfile("missing database trace state".into()))
}

pub(super) fn activity_manager_enabled(e: &mut Engine) -> Result<bool, Error> {
    crate::java::classes::initialize_engine(e, OWNER, e.current_tid)?;
    e.activity_manager_trace_enabled
        .ok_or_else(|| Error::DeviceProfile("missing activity manager trace state".into()))
}

impl Engine {
    /// Bind the guest result of `nativeIsTagEnabled(TRACE_TAG_ACTIVITY_MANAGER)`.
    pub fn configure_activity_manager_trace_enabled(&mut self, enabled: bool) -> Result<(), Error> {
        if self.activity_manager_trace_enabled.is_some() {
            return Err(Error::DeviceProfile(
                "activity manager trace state already bound".into(),
            ));
        }
        self.activity_manager_trace_enabled = Some(enabled);
        Ok(())
    }

    /// Bind the guest result of `nativeIsTagEnabled(TRACE_TAG_DATABASE)`.
    /// This does not change application tracing or install an event recorder.
    pub fn configure_database_trace_enabled(&mut self, enabled: bool) -> Result<(), Error> {
        if self.database_trace_enabled.is_some() {
            return Err(Error::DeviceProfile(
                "database trace state already bound".into(),
            ));
        }
        self.database_trace_enabled = Some(enabled);
        Ok(())
    }

    /// Bind the guest result of `nativeIsTagEnabled(TRACE_TAG_APP)`.
    /// Enabling the tag does not provide a native event recorder.
    pub fn configure_app_trace_enabled(&mut self, enabled: bool) -> Result<(), Error> {
        if self.app_trace_enabled.is_some() {
            return Err(Error::DeviceProfile("app trace state already bound".into()));
        }
        self.app_trace_enabled = Some(enabled);
        Ok(())
    }
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|(name, desc)| Method {
            name: name.into(),
            descriptor: desc.into(),
            access_flags: 9,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("unexpected Trace invocation".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !METHODS.contains(&(name, desc)) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(OWNER).is_some_and(|c| {
        c.source.is_none()
            && matches!(
                c.bootstrap_shape.as_ref().map(|s| s.initializer),
                Some(super::shapes::Initializer::Trace)
            )
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
            })
    }) {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    method: &Method,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::{Reference, Word};
    let name = method.name.as_str();
    if method.code.is_some()
        || method.access_flags != 9
        || !declared(e, OWNER, name, &method.descriptor)?
    {
        return Err(invalid());
    }
    let arg = match (name, args) {
        ("isEnabled" | "endSection", []) | ("isTagEnabled", [Word(APP), Word(0)]) => None,
        ("isTagEnabled", [Word(ACTIVITY_MANAGER), Word(0)]) => {
            return Ok(Returned::Word(u32::from(activity_manager_enabled(e)?)));
        }
        ("isTagEnabled", [Word(DATABASE), Word(0)]) => {
            return Ok(Returned::Word(u32::from(database_enabled(e)?)));
        }
        ("isTagEnabled", [Word(_), Word(_)]) => {
            return Err(Error::JavaLinkingUnavailable("unbound Trace tag".into()))
        }
        ("beginSection", [arg])
        | ("beginAsyncSection" | "endAsyncSection", [arg, Word(_)])
        | ("setCounter", [arg, Word(_), Word(_)]) => Some(match arg {
            Word(0) | Reference(0) => 0,
            Reference(id) if strings::is_string(e, *id) => *id,
            _ => return Err(invalid()),
        }),
        _ => return Err(invalid()),
    };
    let enabled = e
        .app_trace_enabled
        .ok_or_else(|| Error::DeviceProfile("missing application trace state".into()))?;
    if matches!(name, "isEnabled" | "isTagEnabled") {
        return Ok(Returned::Word(u32::from(enabled)));
    }
    if !enabled {
        return Ok(Returned::Void);
    }
    // Trace.java:466–473. Only beginSection checks length, and only after
    // confirming the app tag is enabled. Java String.length counts UTF-16.
    if name == "beginSection" {
        let id = arg.ok_or_else(invalid)?;
        if id == 0 {
            let message = "Attempt to invoke virtual method 'int java.lang.String.length()' on a null object reference";
            return Err(Error::UncaughtJavaException {
                object: throwable::null_with_message(e, message)?,
            });
        }
        if strings::contents(e, id)?.len() > 127 {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_with_message(e, "sectionName is too long")?,
            });
        }
    }
    Err(Error::JavaLinkingUnavailable(format!(
        "Trace.{name} requires native event recording"
    )))
}
