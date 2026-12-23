//! Android 16 FileInputStream.java:76–103,230–258 and FileOutputStream.java:94–119,309–337 for shared descriptors.
pub(in crate::java) mod close_guard;
pub(in crate::java) mod input;
use super::{class_value::store, new_default};
use crate::java::{
    assignability, classes,
    constructors::{assign, class_value::construct, throwable},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};
const GUARD: &str = "dalvik/system/CloseGuard";
const REPORTER: &str = "dalvik/system/CloseGuard$DefaultReporter";
const TRACKER: &str = "libcore/io/IoTracker";
const MODE: &str = "libcore/io/IoTracker$Mode";
const MODE_T: &str = "Llibcore/io/IoTracker$Mode;";
const OBJ: &str = "Ljava/lang/Object;";
const FD: &str = "Ljava/io/FileDescriptor;";

// BufferedWriter.java:66–101 assigns this mutable field during <clinit>.
pub(super) fn initialize_writer(e: &mut Engine, name: &str) -> Result<(), Error> {
    store(e, name, "defaultCharBufferSize", "I", Operand::Word(8192))
}

pub(super) fn initialize_guard(e: &mut Engine) -> Result<(), Error> {
    store(e, GUARD, "stackAndTrackingEnabled", "Z", Operand::Word(1))?;
    let reporter = construct(e, &[REPORTER], |_, _, _| Ok(()))?;
    store(
        e,
        GUARD,
        "reporter",
        "Ldalvik/system/CloseGuard$Reporter;",
        Operand::Reference(reporter),
    )?;
    store(
        e,
        GUARD,
        "currentTracker",
        "Ldalvik/system/CloseGuard$Tracker;",
        Operand::Reference(0),
    )
}

fn tracker(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[TRACKER], |e, id, owner| {
        assign(e, id, owner, "isOpen", "Z", Value::Boolean(true))?;
        classes::initialize_engine(e, MODE, e.current_tid)?;
        let mode = e.java_methods.classes[MODE]
            .fields
            .get(&("READ".into(), MODE_T.into()))
            .cloned()
            .ok_or_else(|| Error::InvalidJavaField("missing IoTracker.READ".into()))?;
        assign(e, id, owner, "mode", MODE_T, mode)
    })
}

pub(in crate::java) fn file_stream(
    e: &mut Engine,
    id: u64,
    owner: &str,
    descriptor: &str,
    arg: Option<&Value>,
) -> Result<(), Error> {
    if owner == "java/io/FileInputStream"
        && matches!(descriptor, "(Ljava/lang/String;)V" | "(Ljava/io/File;)V")
    {
        return input::initialize(e, id, descriptor, arg);
    }
    let Some(Value::Reference(fd)) = arg else {
        return Err(Error::InvalidJavaMethod("expected FileDescriptor".into()));
    };
    if !assignability::reference(e, *fd, FD)? {
        return Err(Error::InvalidJavaObject("expected FileDescriptor".into()));
    }
    components(e, id, owner)?;
    if *fd == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, "fdObj == null")?,
        });
    }
    assign(e, id, owner, "fd", FD, Value::Reference(*fd))?;
    assign(e, id, owner, "isFdOwner", "Z", Value::Boolean(false))
}

fn components(e: &mut Engine, id: u64, owner: &str) -> Result<u64, Error> {
    let lock = new_default(e, owner, OBJ)?;
    assign(e, id, owner, "closeLock", OBJ, Value::Reference(lock))?;
    let guard = close_guard::get(e)?;
    assign(
        e,
        id,
        owner,
        "guard",
        "Ldalvik/system/CloseGuard;",
        Value::Reference(guard),
    )?;
    let tracker = tracker(e)?;
    assign(
        e,
        id,
        owner,
        "tracker",
        "Llibcore/io/IoTracker;",
        Value::Reference(tracker),
    )?;
    Ok(guard)
}
