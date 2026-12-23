//! Android 16 Handler.java:131–133,166,218–237,261–272,314–318.
pub(in crate::java) mod send;
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
const OWNER: &str = "android/os/Handler";
const TY: &str = "Landroid/os/Handler;";
pub(in crate::java) const PAIR: &str = "(Landroid/os/Looper;Landroid/os/Handler$Callback;)V";
const LOOPER: &str = "android/os/Looper";
const LOOP_T: &str = "Landroid/os/Looper;";
pub(in crate::java) const CALLBACK: &str = "Landroid/os/Handler$Callback;";
const QUEUE: &str = "Landroid/os/MessageQueue;";

// Handler.java:95. The base implementation is empty; a DEX subclass
// can override it. This declaration is distinct from dispatchMessage.
pub(in crate::java) const HANDLE: &str = "(Landroid/os/Message;)V";
pub(in crate::java) fn definition(owner: &str) -> Option<droidvm_apk::dex::Method> {
    let (descriptor, access_flags) = match owner {
        OWNER => (HANDLE, 1),
        "android/os/Handler$Callback" => ("(Landroid/os/Message;)Z", 0x401),
        _ => return None,
    };
    Some(droidvm_apk::dex::Method {
        name: "handleMessage".into(),
        descriptor: descriptor.into(),
        access_flags,
        code: None,
    })
}

fn create(e: &mut Engine, looper: u64, asynchronous: bool) -> Result<u64, Error> {
    construct(e, &[OWNER], |e, id, _| {
        init_handler(e, id, looper, asynchronous)
    })
}

pub(super) fn init_handler(
    e: &mut Engine,
    id: u64,
    looper: u64,
    asynchronous: bool,
) -> Result<(), Error> {
    let owner = OWNER;
    let Some(Value::Reference(queue)) = e
        .java_instances
        .values
        .get(&looper)
        .filter(|v| v.class == LOOPER && v.construction == Construction::Complete)
        .and_then(|v| {
            v.fields
                .get(&(LOOPER.into(), "mQueue".into(), QUEUE.into()))
        })
    else {
        return Err(Error::InvalidJavaObject(
            "Handler requires a prepared Looper".into(),
        ));
    };
    let queue = *queue;
    if !e.java_instances.values.get(&queue).is_some_and(|q| {
        q.class == "android/os/MessageQueue" && q.construction == Construction::Complete
    }) {
        return Err(Error::InvalidJavaObject("invalid Looper queue".into()));
    }

    assign(e, id, owner, "mLooper", LOOP_T, Value::Reference(looper))?;
    assign(e, id, owner, "mQueue", QUEUE, Value::Reference(queue))?;
    assign(
        e,
        id,
        owner,
        "mAsynchronous",
        "Z",
        Value::Boolean(asynchronous),
    )
}

// Handler.java:228–232 and Thread.java:1799–1808. current() requires an
// exact, live Thread peer, whose group is not hidden by termination.
// Append the original UTF-16 names without a lossy UTF-8 conversion.
fn missing_looper(e: &mut Engine) -> Result<Error, Error> {
    const THREAD: &str = "java/lang/Thread";
    const GROUP: &str = "java/lang/ThreadGroup";
    let thread = crate::java::thread_current::current(e)?;
    let mut read = |id, owner: &str, name: &str, ty: &str, kind| {
        fields::read_instance(
            e,
            owner,
            &MemberReference {
                owner: format!("L{owner};"),
                name: name.into(),
                descriptor: ty.into(),
            },
            kind,
            id,
        )
    };
    let (Operand::Reference(group), Operand::Reference(name), Operand::Word(priority)) = (
        read(thread, THREAD, "group", "Ljava/lang/ThreadGroup;", 2)?,
        read(thread, THREAD, "name", "Ljava/lang/String;", 2)?,
        read(thread, THREAD, "priority", "I", 0)?,
    ) else {
        return Err(Error::InvalidJavaField("invalid current thread".into()));
    };
    let group_name = if group == 0 {
        None
    } else {
        let Operand::Reference(value) = read(group, GROUP, "name", "Ljava/lang/String;", 2)? else {
            return Err(Error::InvalidJavaField("invalid thread group name".into()));
        };
        Some(value)
    };
    let mut text: Vec<_> = "Can't create handler inside thread Thread["
        .encode_utf16()
        .collect();
    text.extend_from_slice(&crate::strings::contents(e, name)?);
    text.extend(format!(",{},", priority as i32).encode_utf16());
    if let Some(id) = group_name {
        text.extend_from_slice(&crate::strings::contents(e, id)?);
    }
    text.extend("] that has not called Looper.prepare()".encode_utf16());
    let msg = e.new_utf16_string(&text)?;
    let object =
        crate::java::constructors::throwable::from_reference(e, "java/lang/RuntimeException", msg)?;
    Ok(Error::UncaughtJavaException { object })
}

impl Engine {
    // Handler() delegates to Handler(null, false). Handler(Looper) uses
    // the explicit argument even when it is null.
    pub(in crate::java) fn initialize_handler(
        &mut self,
        id: u64,
        descriptor: &str,
        argument: Option<&Value>,
        second: Option<u64>,
    ) -> Result<(), Error> {
        let (explicit, callback) = match (descriptor, argument, second) {
            ("()V", None, None) => (None, 0),
            ("(Landroid/os/Looper;)V", Some(&Value::Reference(id)), None) => (Some(id), 0),
            ("(Landroid/os/Handler$Callback;)V", Some(&Value::Reference(id)), None) => (None, id),
            (PAIR, Some(&Value::Reference(id)), Some(callback)) => (Some(id), callback),
            _ => {
                return Err(Error::InvalidJavaObject(
                    "invalid Handler constructor arguments".into(),
                ))
            }
        };
        if !crate::java::assignability::reference(self, callback, CALLBACK)? {
            return Err(Error::InvalidJavaObject("invalid Handler.Callback".into()));
        }
        let looper = match explicit {
            Some(0) => return Err(Error::UncaughtJavaException {
                object: crate::java::constructors::throwable::null_with_message(self,
                    "Attempt to read from field 'android.os.MessageQueue android.os.Looper.mQueue' on a null object reference")?,
            }),
            Some(id) => id,
            None => self.my_looper()?,
        };
        if looper == 0 {
            return Err(missing_looper(self)?);
        }
        init_handler(self, id, looper, false)?;
        assign(
            self,
            id,
            OWNER,
            "mCallback",
            CALLBACK,
            Value::Reference(callback),
        )
    }

    /// Bind a callback-free handler to the calling thread's prepared loop.
    pub fn new_thread_handler(&mut self, asynchronous: bool) -> Result<u64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let looper = self.my_looper()?;
        create(self, looper, asynchronous)
    }
    /// Return the lazy process-wide handler bound to the main loop.
    pub fn main_handler(&mut self) -> Result<u64, Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let slot = MemberReference {
            owner: TY.into(),
            name: "MAIN_THREAD_HANDLER".into(),
            descriptor: TY.into(),
        };
        let Operand::Reference(cached) = fields::read(self, OWNER, &slot, 2)? else {
            return Err(Error::InvalidJavaField(slot.name));
        };
        if cached != 0 {
            return Ok(cached);
        }
        let main = self.main_looper()?;
        let handler = create(self, main, false)?;
        fields::write(
            self,
            OWNER,
            "getMain",
            &slot,
            2,
            Operand::Reference(handler),
        )?;
        Ok(handler)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jni, QueueBuild};
    #[test]
    fn main_handler_is_lazy_and_local_handlers_reuse_the_loop_queue() {
        let mut e = Engine::new().unwrap();
        jni::start_main(&mut e).unwrap();
        assert!(e.main_handler().is_err());
        assert!(e.new_thread_handler(false).is_err());
        e.configure_queue_mode(
            QueueBuild::Combined {
                force_legacy: Some(true),
                force_concurrent: None,
                robolectric_present: None,
            },
            None,
        )
        .unwrap();
        let looper = e.prepare_main_looper().unwrap();
        let main = e.main_handler().unwrap();
        let local = e.new_thread_handler(true).unwrap();
        assert_ne!(main, local);
        assert_eq!(e.main_handler().unwrap(), main);
        let queue = &e.java_instances.values[&looper].fields
            [&(LOOPER.into(), "mQueue".into(), QUEUE.into())];
        for (id, async_flag) in [(main, false), (local, true)] {
            let fields = &e.java_instances.values[&id].fields;
            let get = |name: &str, ty: &str| &fields[&(OWNER.into(), name.into(), ty.into())];
            assert_eq!(get("mQueue", QUEUE), queue);
            assert_eq!(get("mLooper", LOOP_T), &Value::Reference(looper));
            assert_eq!(get("mAsynchronous", "Z"), &Value::Boolean(async_flag));
            assert_eq!(get("mIsShared", "Z"), &Value::Boolean(false));
            assert_eq!(
                get("mCallback", "Landroid/os/Handler$Callback;"),
                &Value::Reference(0)
            );
        }
    }
}
