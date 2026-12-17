//! Android 16 FilterInputStream.java:45–63 and BufferedInputStream.java:175–197.
//! FilterOutputStream.java:44–71 and BufferedOutputStream.java:37–76.
//! PrintStream.java:111–117,138–157 defers character writers without an explicit encoding.
use super::{assign, declarations, invalid, run_owner, throwable, Construction, Value};
use crate::java::{arrays, assignability, classes::State};
use crate::{Engine, Error};
const INPUT: &str = "Ljava/io/InputStream;";
const OUTPUT: &str = "Ljava/io/OutputStream;";

pub(in crate::java) const PRINT: &str = "java/io/PrintStream";

#[derive(Clone, Copy)]
pub(in crate::java) enum Options {
    Buffer(Option<i32>),
    Print(bool),
}

pub(in crate::java) struct Spec {
    pub stream: &'static str,
    pub wrapped: &'static str,
    pub default: &'static str,
    pub extended: &'static str,
    filter: &'static str,
    access: u32,
}

pub(in crate::java) fn spec(owner: &str) -> Option<Spec> {
    match owner {
        "java/io/BufferedInputStream" => Some(Spec {
            stream: "java/io/BufferedInputStream",
            wrapped: INPUT,
            default: "(Ljava/io/InputStream;)V",
            extended: "(Ljava/io/InputStream;I)V",
            filter: "java/io/FilterInputStream",
            access: 4,
        }),
        "java/io/BufferedOutputStream" => Some(Spec {
            stream: "java/io/BufferedOutputStream",
            wrapped: OUTPUT,
            default: "(Ljava/io/OutputStream;)V",
            extended: "(Ljava/io/OutputStream;I)V",
            filter: "java/io/FilterOutputStream",
            access: 1,
        }),
        PRINT => Some(Spec {
            stream: PRINT,
            wrapped: OUTPUT,
            default: "(Ljava/io/OutputStream;)V",
            extended: "(Ljava/io/OutputStream;Z)V",
            filter: "java/io/FilterOutputStream",
            access: 1,
        }),
        _ => None,
    }
}

pub(super) fn wrap(e: &mut Engine, id: u64, owner: &str, arg: Option<&Value>) -> Result<(), Error> {
    let Some(Value::Reference(stream)) = arg else {
        return Err(invalid("expected stream"));
    };
    let (field, ty) = match owner {
        "java/io/FilterInputStream" => ("in", INPUT),
        "java/io/FilterOutputStream" => ("out", OUTPUT),
        _ => return Err(invalid("unknown filter stream")),
    };
    if !assignability::reference(e, *stream, ty)? {
        return Err(invalid("invalid wrapped stream"));
    }
    if ty == OUTPUT {
        let obj = "Ljava/lang/Object;";
        let lock = crate::java::bootstrap::new_default(e, owner, obj)?;
        assign(e, id, owner, "closeLock", obj, Value::Reference(lock))?;
    }
    assign(e, id, owner, field, ty, Value::Reference(*stream))
}

pub(in crate::java) fn initialize(
    e: &mut Engine,
    id: u64,
    spec: &Spec,
    wrapped: u64,
    options: Options,
) -> Result<(), Error> {
    let class = &e.java_methods.classes[spec.stream];
    if class.state != State::Initialized
        || class.source.is_some()
        || class.bootstrap_shape.is_none()
        || class.definition.parent.as_deref() != Some(format!("L{};", spec.filter).as_str())
        || !e
            .java_instances
            .values
            .get(&id)
            .is_some_and(|v| v.class == spec.stream && v.construction == Construction::Allocated)
    {
        return Err(invalid("invalid filter stream constructor receiver"));
    }
    let parent = declarations()
        .iter()
        .find(|d| {
            d.class == spec.filter && d.descriptor == spec.default && d.access_flags == spec.access
        })
        .ok_or_else(|| invalid("missing filter stream constructor"))?;
    e.java_instances.values.get_mut(&id).unwrap().construction =
        Construction::Running(e.current_tid);
    let result = (|| {
        if spec.stream == PRINT && wrapped == 0 {
            return Err(Error::UncaughtJavaException {
                object: throwable::null_with_message(e, "Null output stream")?,
            });
        }
        run_owner(e, id, parent, Some(Value::Reference(wrapped)))?;
        let size = match options {
            Options::Print(flush) if spec.stream == PRINT => {
                return assign(e, id, PRINT, "autoFlush", "Z", Value::Boolean(flush));
            }
            Options::Buffer(size) if spec.stream != PRINT => size,
            _ => return Err(invalid("filter constructor arguments differ from class")),
        };
        let size = match size {
            Some(n) => n,
            None if spec.wrapped == OUTPUT => 8192,
            None => match e.java_methods.classes[spec.stream]
                .fields
                .get(&("DEFAULT_BUFFER_SIZE".into(), "I".into()))
            {
                Some(Value::Int(n)) => *n,
                _ => return Err(invalid("missing default input buffer size")),
            },
        };
        if spec.wrapped == INPUT {
            assign(e, id, spec.stream, "markpos", "I", Value::Int(-1))?;
        }
        if size <= 0 {
            let message = e.new_string("Buffer size <= 0")?;
            let object =
                throwable::from_reference(e, "java/lang/IllegalArgumentException", message)?;
            return Err(Error::UncaughtJavaException { object });
        }
        let bytes = arrays::allocate(e, spec.stream, "[B", size)?;
        assign(e, id, spec.stream, "buf", "[B", Value::Reference(bytes))
    })();
    let instance = e.java_instances.values.get_mut(&id).unwrap();
    instance.construction = match &result {
        Ok(()) => {
            instance.constructed_owners.insert(spec.stream.into());
            Construction::Complete
        }
        Err(Error::UncaughtJavaException { .. }) => Construction::Failed,
        Err(_) => Construction::Allocated,
    };
    result
}
