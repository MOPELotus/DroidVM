// Android 16 libcore Throwable(String) and Throwable(String, Throwable)
// constructors. ART runtime/thread.cc, Thread::CreateInternalStackTrace,
// runtime/class_linker.cc, ClassLinker::AllocPointerArray on AArch64.
pub(in crate::java) mod cause;
mod sqlite;
use crate::java::{
    arrays, bootstrap,
    classes::State,
    fields::{self, Operand},
    instances::{self, Construction},
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
pub(crate) use sqlite::sqlite_exception;

const OBJECT: &str = "java/lang/Object";
const ERROR: &str = "java/lang/Error";
const LINKAGE: &str = "java/lang/LinkageError";
const EXCEPTION: &str = "java/lang/Exception";
const RUNTIME: &str = "java/lang/RuntimeException";
const REFLECTIVE: &str = "java/lang/ReflectiveOperationException";
const INDEX: &str = "java/lang/IndexOutOfBoundsException";
pub(in crate::java) const CURSOR_BOUNDS: &str = "android/database/CursorIndexOutOfBoundsException";
pub(in crate::java) const STALE_DATA: &str = "android/database/StaleDataException";
const SQL: &str = "android/database/SQLException";
pub(in crate::java) const SQLITE: &str = "android/database/sqlite/SQLiteException";
pub(in crate::java) const SQLITE_BIND: &str =
    "android/database/sqlite/SQLiteBindOrColumnIndexOutOfRangeException";
pub(in crate::java) const SQLITE_CANT_OPEN: &str =
    "android/database/sqlite/SQLiteCantOpenDatabaseException";
const IO: &str = "java/io/IOException";
const NOT_FOUND: &str = "java/io/FileNotFoundException";
const ERRNO: &str = "android/system/ErrnoException";
const INITIALIZER_ERROR: &str = "java/lang/ExceptionInInitializerError";
const CHANGE: &str = "java/lang/IncompatibleClassChangeError";
const THROWABLE: &str = "java/lang/Throwable";
const METHOD_ERROR: &str = "java/lang/NoSuchMethodError";
const FIELD_ERROR: &str = "java/lang/NoSuchFieldError";
const FIELD_EXCEPTION: &str = "java/lang/NoSuchFieldException";
pub(in crate::java) const INSTANTIATION: &str = "java/lang/InstantiationException";
pub(in crate::java) const ILLEGAL_ACCESS: &str = "java/lang/IllegalAccessException";
const METHOD_EXCEPTION: &str = "java/lang/NoSuchMethodException";
const INVOCATION_TARGET: &str = "java/lang/reflect/InvocationTargetException";
const CLASS_NOT_FOUND: &str = "java/lang/ClassNotFoundException";
const CLASS_DEF_ERROR: &str = "java/lang/NoClassDefFoundError";

pub(in crate::java) const NAME_NOT_FOUND: &str =
    "android/content/pm/PackageManager$NameNotFoundException";
const STRING_BOUNDS: &str = "java/lang/StringIndexOutOfBoundsException";
const ARRAY_BOUNDS: &str = "java/lang/ArrayIndexOutOfBoundsException";

const RECEIVER_LEAK: &str = "android/app/IntentReceiverLeaked";
const ARITHMETIC: &str = "java/lang/ArithmeticException";
const NULL_POINTER: &str = "java/lang/NullPointerException";
pub(in crate::java) const ILLEGAL_STATE: &str = "java/lang/IllegalStateException";
const UNSATISFIED: &str = "java/lang/UnsatisfiedLinkError";
const NO_ELEMENT: &str = "java/util/NoSuchElementException";
const ARGUMENT: &str = "java/lang/IllegalArgumentException";
pub(in crate::java) const NUMBER_FORMAT: &str = "java/lang/NumberFormatException";
const THREAD_STATE: &str = "java/lang/IllegalThreadStateException";
const INTERRUPTED: &str = "java/lang/InterruptedException";
const MONITOR_STATE: &str = "java/lang/IllegalMonitorStateException";
pub(in crate::java) const RESOURCE_NOT_FOUND: &str =
    "android/content/res/Resources$NotFoundException";
const CLASS_CAST: &str = "java/lang/ClassCastException";
const ARRAY_STORE: &str = "java/lang/ArrayStoreException";

pub(in crate::java) fn raise_array_store(e: &mut Engine, message: &str) -> Result<(), Error> {
    let object = construct(e, ARRAY_STORE, Message::Text(message))?;
    crate::jni::raise(e, object)
}

pub(crate) enum BoundsException {
    String,
    Array,
}

impl BoundsException {
    pub(crate) fn raise(self, e: &mut Engine, message: &str) -> Result<(), Error> {
        let leaf = match self {
            Self::String => STRING_BOUNDS,
            Self::Array => ARRAY_BOUNDS,
        };
        let object = construct(e, leaf, Message::Text(message))?;
        crate::jni::raise(e, object)
    }
}

fn load_shared(e: &mut Engine, owner: &str, name: &str, descriptor: &str) -> Result<u64, Error> {
    let target = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    match fields::read(e, THROWABLE, &target, 2)? {
        Operand::Reference(id) if id != 0 => Ok(id),
        _ => Err(super::invalid("Throwable shared field is not initialized")),
    }
}

fn store(
    e: &mut Engine,
    object: u64,
    name: &str,
    descriptor: &str,
    value: u64,
) -> Result<(), Error> {
    let field = MemberReference {
        owner: format!("L{THROWABLE};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    fields::write_instance(
        e,
        THROWABLE,
        "<init>",
        &field,
        2,
        object,
        Operand::Reference(value),
    )
}

fn initialize(e: &mut Engine, object: u64, message: u64, leaf: &str) -> Result<(), Error> {
    let root = super::declarations()
        .iter()
        .find(|d| d.class == "java/lang/Object" && d.descriptor == "()V")
        .ok_or_else(|| super::invalid("missing Object constructor"))?;
    super::run_owner(e, object, root, None)?;
    store(e, object, "cause", "Ljava/lang/Throwable;", object)?;
    let stack = load_shared(
        e,
        "libcore/util/EmptyArray",
        "STACK_TRACE_ELEMENT",
        "[Ljava/lang/StackTraceElement;",
    )?;
    store(
        e,
        object,
        "stackTrace",
        "[Ljava/lang/StackTraceElement;",
        stack,
    )?;
    let empty = load_shared(e, "java/util/Collections", "EMPTY_LIST", "Ljava/util/List;")?;
    store(e, object, "suppressedExceptions", "Ljava/util/List;", empty)?;

    let trace = trace::capture(e)?;
    store(e, object, "backtrace", "Ljava/lang/Object;", trace)?;
    store(
        e,
        object,
        "stackTrace",
        "[Ljava/lang/StackTraceElement;",
        stack,
    )?;
    store(e, object, "detailMessage", "Ljava/lang/String;", message)?;
    // Both exception types pass an explicit null cause to their superclass.
    if matches!(leaf, CLASS_NOT_FOUND | INVOCATION_TARGET) {
        store(e, object, "cause", "Ljava/lang/Throwable;", 0)?;
    }
    Ok(())
}

// SQLiteCantOpenDatabaseException.java:27–29 delegates to the
// (String, Throwable) constructors of SQLiteException and SQLException.
pub(in crate::java) fn sqlite_cant_open(
    e: &mut Engine,
    message: u64,
    cause: u64,
) -> Result<u64, Error> {
    sqlite_with_cause(e, SQLITE_CANT_OPEN, message, cause)
}

// SQLiteClosable.java:119–127 and SQLiteConnectionPool.java:274 call
// fillInStackTrace again after constructing the diagnostic Exception.
pub(in crate::java) fn closure_trace(e: &mut Engine, message: u64) -> Result<u64, Error> {
    let id = from_reference(e, EXCEPTION, message)?;
    let trace = trace::capture(e)?;
    store(e, id, "backtrace", "Ljava/lang/Object;", trace)?;
    Ok(id)
}

pub(in crate::java) fn sqlite_with_cause(
    e: &mut Engine,
    leaf: &str,
    message: u64,
    cause: u64,
) -> Result<u64, Error> {
    if cause == 0 || !crate::java::is_throwable(e, cause)? {
        return Err(super::invalid("missing SQLite exception cause"));
    }
    let object = from_reference(e, leaf, message)?;
    store(e, object, "cause", "Ljava/lang/Throwable;", cause)?;
    Ok(object)
}

// InvocationTargetException(Throwable). The wrapper carries no detail message
// and its cause is the exception the reflected call threw.
pub(in crate::java) fn invocation_target(e: &mut Engine, cause: u64) -> Result<u64, Error> {
    if cause == 0 || !crate::java::is_throwable(e, cause)? {
        return Err(super::invalid(
            "InvocationTargetException requires a Throwable cause",
        ));
    }
    let object = construct_native(e, INVOCATION_TARGET, Message::Reference(0))?;
    super::assign(
        e,
        object,
        INVOCATION_TARGET,
        "target",
        "Ljava/lang/Throwable;",
        crate::java::values::Value::Reference(cause),
    )?;
    Ok(object)
}

// CursorIndexOutOfBoundsException.java:25–27, (int index, int size).
pub(in crate::java) fn cursor_bounds(e: &mut Engine, index: i32, size: i32) -> Result<u64, Error> {
    construct_native(
        e,
        CURSOR_BOUNDS,
        Message::Text(&format!("Index {index} requested, with a size of {size}")),
    )
}

// ArrayList.java:433–435 delegates bounds checks to Objects.checkIndex.
pub(in crate::java) fn list_bounds(e: &mut Engine, index: i32, size: i32) -> Result<u64, Error> {
    construct(
        e,
        "java/lang/IndexOutOfBoundsException",
        Message::Text(&format!("Index {index} out of bounds for length {size}")),
    )
}

// JSONArray.get catches the ArrayList bounds exception and keeps its cause.
pub(in crate::java) fn json_bounds(e: &mut Engine, index: i32, size: i32) -> Result<u64, Error> {
    let cause = list_bounds(e, index, size)?;
    let object = construct(
        e,
        "org/json/JSONException",
        Message::Text(&format!("Index {index} out of range [0..{size})")),
    )?;
    store(e, object, "cause", "Ljava/lang/Throwable;", cause)?;
    Ok(object)
}

pub(in crate::java) fn incompatible_class_change(
    e: &mut Engine,
    message: &str,
) -> Result<u64, Error> {
    construct(e, CHANGE, Message::Text(message))
}

pub(in crate::java) fn no_such_method(e: &mut Engine, message: &str) -> Result<u64, Error> {
    construct(e, METHOD_ERROR, Message::Text(message))
}

pub(in crate::java) fn no_such_field(e: &mut Engine, message: &str) -> Result<u64, Error> {
    construct(e, FIELD_ERROR, Message::Text(message))
}

// Class.getConstructor0 reports a checked exception on a lookup miss.
// The lookup can run from a DEX class initializer.
pub(in crate::java) fn missing_constructor(e: &mut Engine, message: &str) -> Result<u64, Error> {
    construct_native(e, METHOD_EXCEPTION, Message::Text(message))
}

pub(in crate::java) fn class_not_found(e: &mut Engine, message: &str) -> Result<u64, Error> {
    construct(e, CLASS_NOT_FOUND, Message::Text(message))
}

// ART Class_classForName wraps the original lookup failure.
pub(in crate::java) fn lookup_failure(e: &mut Engine, name: u64, cause: u64) -> Result<u64, Error> {
    if !crate::java::is_throwable(e, cause)? {
        return Err(super::invalid("invalid class lookup cause"));
    }
    let exception = construct(e, CLASS_NOT_FOUND, Message::Reference(name))?;
    store(e, exception, "cause", "Ljava/lang/Throwable;", cause)?;
    Ok(exception)
}

// Android 16 ART class_linker.cc:10216–10223, DoResolveType. The caller
// clears the original pending exception first. ART constructs the linkage
// error using its String constructor, then installs the original cause.
pub(in crate::java) fn no_class_def_found(
    e: &mut Engine,
    message: &str,
    cause: u64,
) -> Result<u64, Error> {
    if !crate::java::is_throwable(e, cause)?
        || !crate::java::assignability::reference(e, cause, "Ljava/lang/ClassNotFoundException;")?
    {
        return Err(super::invalid(
            "type resolution requires ClassNotFoundException",
        ));
    }
    let error = construct(e, CLASS_DEF_ERROR, Message::Text(message))?;
    store(e, error, "cause", "Ljava/lang/Throwable;", cause)?;
    Ok(error)
}

#[derive(Clone, Copy)]
pub(in crate::java) enum Message<'a> {
    Text(&'a str),
    Reference(u64),
}

// Internal constructors also use this chain. declared() excludes leaves
// without the corresponding public ()V and (String)V overloads.
// ClassNotFoundException disables initCause in both constructors.
fn hierarchy(leaf: &str) -> Option<&'static [&'static str]> {
    Some(match leaf {
        THROWABLE => &[OBJECT, THROWABLE],
        EXCEPTION => &[OBJECT, THROWABLE, EXCEPTION],
        ERROR => &[OBJECT, THROWABLE, ERROR],
        RUNTIME => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME],
        SQL => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, SQL],
        SQLITE => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, SQL, SQLITE],
        IO => &[OBJECT, THROWABLE, EXCEPTION, IO],
        CURSOR_BOUNDS => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, INDEX, CURSOR_BOUNDS],
        STALE_DATA => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, STALE_DATA],
        INDEX => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, INDEX],
        "org/json/JSONException" => &[OBJECT, THROWABLE, EXCEPTION, "org/json/JSONException"],
        NOT_FOUND => &[OBJECT, THROWABLE, EXCEPTION, IO, NOT_FOUND],
        ERRNO => &[OBJECT, THROWABLE, EXCEPTION, ERRNO],
        INITIALIZER_ERROR => &[OBJECT, THROWABLE, ERROR, LINKAGE, INITIALIZER_ERROR],
        CLASS_DEF_ERROR => &[OBJECT, THROWABLE, ERROR, LINKAGE, CLASS_DEF_ERROR],
        UNSATISFIED => &[OBJECT, THROWABLE, ERROR, LINKAGE, UNSATISFIED],
        CHANGE => &[OBJECT, THROWABLE, ERROR, LINKAGE, CHANGE],
        FIELD_ERROR => &[OBJECT, THROWABLE, ERROR, LINKAGE, CHANGE, FIELD_ERROR],
        METHOD_ERROR => &[OBJECT, THROWABLE, ERROR, LINKAGE, CHANGE, METHOD_ERROR],
        "java/text/ParseException" => &[OBJECT, THROWABLE, EXCEPTION, "java/text/ParseException"],
        FIELD_EXCEPTION => &[OBJECT, THROWABLE, EXCEPTION, REFLECTIVE, FIELD_EXCEPTION],
        INSTANTIATION => &[OBJECT, THROWABLE, EXCEPTION, REFLECTIVE, INSTANTIATION],
        ILLEGAL_ACCESS => &[OBJECT, THROWABLE, EXCEPTION, REFLECTIVE, ILLEGAL_ACCESS],
        METHOD_EXCEPTION => &[OBJECT, THROWABLE, EXCEPTION, REFLECTIVE, METHOD_EXCEPTION],
        INVOCATION_TARGET => &[OBJECT, THROWABLE, EXCEPTION, REFLECTIVE, INVOCATION_TARGET],
        CLASS_NOT_FOUND => &[OBJECT, THROWABLE, EXCEPTION, REFLECTIVE, CLASS_NOT_FOUND],
        "java/lang/NegativeArraySizeException" => &[
            OBJECT,
            THROWABLE,
            EXCEPTION,
            RUNTIME,
            "java/lang/NegativeArraySizeException",
        ],
        ARITHMETIC => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, ARITHMETIC],
        NULL_POINTER => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, NULL_POINTER],
        NAME_NOT_FOUND => &[
            OBJECT,
            THROWABLE,
            EXCEPTION,
            "android/util/AndroidException",
            NAME_NOT_FOUND,
        ],
        // LoadedApk.java:89–94,1879 and AndroidRuntimeException.java:27–29.
        RECEIVER_LEAK => &[
            OBJECT,
            THROWABLE,
            EXCEPTION,
            RUNTIME,
            "android/util/AndroidRuntimeException",
            RECEIVER_LEAK,
        ],
        ILLEGAL_STATE => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, ILLEGAL_STATE],
        ARGUMENT => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, ARGUMENT],
        NUMBER_FORMAT => &[
            OBJECT,
            THROWABLE,
            EXCEPTION,
            RUNTIME,
            ARGUMENT,
            NUMBER_FORMAT,
        ],
        NO_ELEMENT => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, NO_ELEMENT],
        "java/util/ConcurrentModificationException" => &[
            OBJECT,
            THROWABLE,
            EXCEPTION,
            RUNTIME,
            "java/util/ConcurrentModificationException",
        ],
        THREAD_STATE => &[
            OBJECT,
            THROWABLE,
            EXCEPTION,
            RUNTIME,
            ARGUMENT,
            THREAD_STATE,
        ],
        INTERRUPTED => &[OBJECT, THROWABLE, EXCEPTION, INTERRUPTED],
        MONITOR_STATE => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, MONITOR_STATE],
        RESOURCE_NOT_FOUND => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, RESOURCE_NOT_FOUND],
        CLASS_CAST => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, CLASS_CAST],
        ARRAY_STORE => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, ARRAY_STORE],
        ARRAY_BOUNDS => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, INDEX, ARRAY_BOUNDS],
        STRING_BOUNDS => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, INDEX, STRING_BOUNDS],
        _ => return service_hierarchy(leaf),
    })
}

const SECURITY: &str = "java/lang/SecurityException";
const SERVICE_TRACE: &str = "android/app/StackTrace";
const BACKGROUND_DENIED: &str = "android/app/BackgroundServiceStartNotAllowedException";
const FOREGROUND_DENIED: &str = "android/app/ForegroundServiceStartNotAllowedException";

fn service_hierarchy(leaf: &str) -> Option<&'static [&'static str]> {
    const OBJECT: &str = "java/lang/Object";
    const EXCEPTION: &str = "java/lang/Exception";
    const RUNTIME: &str = "java/lang/RuntimeException";
    const DENIED: &str = "android/app/ServiceStartNotAllowedException";
    Some(match leaf {
        SERVICE_TRACE => &[OBJECT, THROWABLE, EXCEPTION, SERVICE_TRACE],
        SECURITY => &[OBJECT, THROWABLE, EXCEPTION, RUNTIME, SECURITY],
        BACKGROUND_DENIED => &[
            OBJECT,
            THROWABLE,
            EXCEPTION,
            RUNTIME,
            ILLEGAL_STATE,
            DENIED,
            BACKGROUND_DENIED,
        ],
        FOREGROUND_DENIED => &[
            OBJECT,
            THROWABLE,
            EXCEPTION,
            RUNTIME,
            ILLEGAL_STATE,
            DENIED,
            FOREGROUND_DENIED,
        ],
        _ => return sqlite::hierarchy(leaf),
    })
}

pub(in crate::java) fn declared(e: &Engine, key: &crate::java::Key) -> Result<bool, Error> {
    if matches!(
        key.class.as_str(),
        INITIALIZER_ERROR | ERRNO | RECEIVER_LEAK | "org/json/JSONException"
    ) || key.is_static
        || key.name != "<init>"
        || !(matches!(key.descriptor.as_str(), "()V" | "(Ljava/lang/String;)V")
            || (key.class == CURSOR_BOUNDS && key.descriptor == "(II)V"))
    {
        return Ok(false);
    }
    if key.class == INVOCATION_TARGET && key.descriptor != "()V" {
        return Ok(false);
    }
    if key.descriptor == "()V"
        && matches!(
            key.class.as_str(),
            SERVICE_TRACE | FOREGROUND_DENIED | BACKGROUND_DENIED | CURSOR_BOUNDS
        )
    {
        return Ok(false);
    }
    let Some(chain) = hierarchy(&key.class) else {
        return Ok(false);
    };
    validate_chain(e, chain)?;
    Ok(true)
}

pub(in crate::java) fn from_reference(
    e: &mut Engine,
    leaf: &str,
    message: u64,
) -> Result<u64, Error> {
    if message != 0 && !crate::strings::is_string(e, message) {
        return Err(super::invalid("Throwable message must be a String"));
    }
    construct(e, leaf, Message::Reference(message))
}

// ART jni_internal.cc ThrowNewException, without exporting its temporary
// local references. Only the null-cause overloads are reachable from slot 14.
pub(crate) fn throw_new(e: &mut Engine) -> Result<(), Error> {
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext("ThrowNew with pending exception".into()));
    }
    let class = e.arg(0)?;
    if class == 0 {
        return Err(Error::GuestAbort("null ThrowNew class".into()));
    }
    let leaf = e
        .classes
        .iter()
        .find_map(|(name, &id)| (id == class).then(|| name.clone()))
        .ok_or_else(|| super::invalid("ThrowNew requires a class mirror"))?;
    let pointer = e.arg(1)?;
    let key = crate::java::Key {
        class: leaf,
        name: "<init>".into(),
        descriptor: if pointer == 0 {
            "()V"
        } else {
            "(Ljava/lang/String;)V"
        }
        .into(),
        is_static: false,
    };
    if !declared(e, &key)? {
        return Err(Error::JavaLinkingUnavailable(
            "unsupported ThrowNew constructor".into(),
        ));
    }
    let message = if pointer == 0 {
        0
    } else {
        crate::strings::new_string_utf(e, pointer)?
    };
    crate::java::classes::initialize_engine(e, &key.class, e.current_tid)?;
    crate::java::method_ids::intern(e, &key)?;
    let exception = from_reference(e, &key.class, message)?;
    crate::jni::raise(e, exception)?;
    e.set_ret(0)
}

pub(in crate::java) fn construct(
    e: &mut Engine,
    leaf: &str,
    message: Message<'_>,
) -> Result<u64, Error> {
    if e.java_methods.initialization_depth != 0 {
        return Err(Error::JavaLinkingUnavailable(
            "managed stack trace capture unavailable".into(),
        ));
    }
    construct_native(e, leaf, message)
}

// ART ThrowArithmeticExceptionDivideByZero, shared by div and rem.
pub(in crate::java) fn divide_by_zero(e: &mut Engine) -> Result<u64, Error> {
    construct_native(e, ARITHMETIC, Message::Text("divide by zero"))
}

pub(in crate::java) fn argument_without_message(e: &mut Engine) -> Result<u64, Error> {
    construct_native(e, ARGUMENT, Message::Reference(0))
}

pub(in crate::java) fn argument_with_message(e: &mut Engine, text: &str) -> Result<u64, Error> {
    construct_native(e, ARGUMENT, Message::Text(text))
}

pub(in crate::java) fn null_with_message(e: &mut Engine, text: &str) -> Result<u64, Error> {
    construct_native(e, NULL_POINTER, Message::Text(text))
}

// ART's THROW handler calls the no-message overload, including in <clinit>.
// The interpreter delivers the object to Java handlers before any JNI boundary.
pub(in crate::java) fn throw_null(e: &mut Engine) -> Result<u64, Error> {
    construct_native(e, NULL_POINTER, Message::Reference(0))
}

// ART ClassLinker::WrapExceptionInInitializer and ThrowEarlierClassFailure.
// The failing <clinit> frame has already unwound. Native class-linker depth
// does not contribute managed frames, but any remaining DEX caller does.
pub(in crate::java) fn initialization_error(
    e: &mut Engine,
    cause: u64,
    retry: Option<&str>,
) -> Result<u64, Error> {
    if !crate::java::is_throwable(e, cause)? {
        return Err(super::invalid("invalid class initialization cause"));
    }
    let object = if let Some(class) = retry {
        if e.java_instances.values[&cause].class == "java/lang/VerifyError" {
            return Ok(cause);
        }
        construct_native(e, CLASS_DEF_ERROR, Message::Text(&class.replace('/', ".")))?
    } else {
        if crate::java::assignability::reference(e, cause, "Ljava/lang/Error;")? {
            return Ok(cause);
        }
        construct_native(e, INITIALIZER_ERROR, Message::Reference(0))?
    };
    store(e, object, "cause", "Ljava/lang/Throwable;", cause)?;
    Ok(object)
}

pub(in crate::java) fn construct_native(
    e: &mut Engine,
    leaf: &str,
    message: Message<'_>,
) -> Result<u64, Error> {
    let chain = hierarchy(leaf).ok_or_else(|| super::invalid("unsupported Throwable class"))?;
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext(
            "cannot replace a pending JNI exception".into(),
        ));
    }
    if e.java_methods.execution_depth != e.java_methods.frames.len() {
        return Err(Error::JavaLinkingUnavailable(
            "managed stack trace capture unavailable".into(),
        ));
    }
    validate_chain(e, chain)?;
    let object = instances::allocate(e, leaf, &format!("L{leaf};"))?;
    if chain
        .iter()
        .any(|name| e.java_methods.classes[*name].state != State::Initialized)
    {
        return Err(super::invalid("Throwable class initialization incomplete"));
    }
    let text = match message {
        Message::Text(text) => e.new_string(text)?,
        Message::Reference(0) if leaf == sqlite::CANCELED => e.intern_utf16_string(
            &"The operation has been canceled."
                .encode_utf16()
                .collect::<Vec<_>>(),
        )?,
        Message::Reference(id) => id,
    };
    finish(e, object, leaf, text, chain)?;
    Ok(object)
}

pub(in crate::java) fn dex_message_constructor(owner: &str, desc: &str) -> bool {
    matches!(owner, ILLEGAL_STATE | METHOD_EXCEPTION | FIELD_EXCEPTION)
        && matches!(desc, "()V" | "(Ljava/lang/String;)V")
}

pub(in crate::java) fn initialize_exception(
    e: &mut Engine,
    leaf: &str,
    object: u64,
    message: u64,
) -> Result<(), Error> {
    let chain = hierarchy(leaf).ok_or_else(|| super::invalid("unknown exception constructor"))?;
    validate_chain(e, chain)?;
    if !e
        .java_instances
        .values
        .get(&object)
        .is_some_and(|v| v.class == leaf && v.construction == Construction::Allocated)
        || chain
            .iter()
            .any(|name| e.java_methods.classes[*name].state != State::Initialized)
        || (message != 0 && !crate::strings::is_string(e, message))
        || e.java_methods.execution_depth != e.java_methods.frames.len()
        || crate::jni::pending(e).is_some()
    {
        return Err(super::invalid("invalid exception construction"));
    }
    finish(e, object, leaf, message, chain)
}

fn finish(e: &mut Engine, object: u64, leaf: &str, text: u64, chain: &[&str]) -> Result<(), Error> {
    e.java_instances
        .values
        .get_mut(&object)
        .unwrap()
        .construction = Construction::Running(e.current_tid);
    let result = initialize(e, object, text, leaf);
    let instance = e.java_instances.values.get_mut(&object).unwrap();
    if let Err(err) = result {
        instance.construction = Construction::Allocated;
        return Err(err);
    }
    instance
        .constructed_owners
        .extend(chain[1..].iter().map(|s| (*s).to_owned()));
    instance.construction = Construction::Complete;
    Ok(())
}

fn validate_chain(e: &Engine, chain: &[&str]) -> Result<(), Error> {
    // Object is the only bootstrap class here without a shape record.
    // Verify every parent edge before allocating the exception.
    let mut parent = None;
    for &owner in chain {
        let c = e
            .java_methods
            .classes
            .get(owner)
            .ok_or_else(|| Error::JavaClassInitializationUnavailable(owner.into()))?;
        if c.source.is_some()
            || c.bootstrap_shape.is_some() != parent.is_some()
            || !bootstrap::owns(owner)
            || c.definition.name != format!("L{owner};")
            || c.definition.parent.as_deref() != parent
        {
            return Err(super::invalid("Throwable constructor hierarchy mismatch"));
        }
        parent = Some(c.definition.name.as_str());
    }
    Ok(())
}

mod describe;
pub(in crate::java) use describe::current_thread_trace;
pub(in crate::java) use describe::{message, render};

pub(in crate::java) fn string_method(owner: &str, name: &str) -> Option<droidvm_apk::dex::Method> {
    (owner == THROWABLE).then(|| droidvm_apk::dex::Method {
        name: name.into(),
        descriptor: "()Ljava/lang/String;".into(),
        access_flags: 1,
        code: None,
    })
}

// D8 can encode the caught exception's class as the method owner even
// for an inherited method. Keep the declaring class for JNI identity.
pub(in crate::java) fn lookup_owner(
    e: &Engine,
    class: &str,
    name: &str,
    desc: &str,
) -> Result<Option<&'static str>, Error> {
    if !matches!(
        (name, desc),
        ("getCause" | "getTargetException", "()Ljava/lang/Throwable;")
            | (
                "getMessage" | "getLocalizedMessage" | "toString",
                "()Ljava/lang/String;"
            )
    ) {
        return Ok(None);
    }
    let Some(chain) = hierarchy(class) else {
        return Ok(None);
    };
    for &owner in chain.iter().rev() {
        if cause::declared(e, owner, name, desc)? || declares_string_method(e, owner, name, desc)? {
            return Ok(Some(owner));
        }
        let Some(c) = e.java_methods.classes.get(owner) else {
            return Ok(None);
        };
        if c.source.is_some()
            || c.bootstrap_shape.is_none()
            || c.definition
                .methods
                .iter()
                .any(|m| m.name == name && m.descriptor == desc)
        {
            return Ok(None);
        }
    }
    Ok(None)
}

pub(in crate::java) fn declares_string_method(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != THROWABLE
        || !matches!(name, "getMessage" | "getLocalizedMessage" | "toString")
        || desc != "()Ljava/lang/String;"
    {
        return Ok(false);
    }
    if !e.java_methods.classes.get(owner).is_some_and(|class| {
        class.source.is_none()
            && class.bootstrap_shape.is_some()
            && class.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 1 && m.code.is_none()
            })
    }) {
        return Err(super::invalid(
            "missing Throwable string method declaration",
        ));
    }
    Ok(true)
}
// The pinned leaves accepted by message inherit getLocalizedMessage -> getMessage.
pub(in crate::java) fn to_string(e: &mut Engine, object: u64) -> Result<u64, Error> {
    declares_string_method(e, THROWABLE, "toString", "()Ljava/lang/String;")?;
    let detail = message(e, object)?;
    let class = &e.java_instances.values[&object].class;
    let mut units: Vec<_> = class.replace('/', ".").encode_utf16().collect();
    if detail != 0 {
        units.extend(": ".encode_utf16());
        units.extend_from_slice(&crate::strings::contents(e, detail)?);
    }
    e.new_utf16_string(&units)
}
mod trace;
pub(crate) use describe::{describe_exception, describe_uncaught};
#[cfg(test)]
mod tests;

pub(in crate::java) fn missing_field(e: &mut Engine, message: &str) -> Result<u64, Error> {
    construct_native(e, FIELD_EXCEPTION, Message::Text(message))
}

#[cfg(test)]
mod io_tests {
    use super::*;

    #[test]
    fn io_failures_have_checked_exception_parents_and_messages() {
        let mut e = Engine::new().unwrap();
        for leaf in [IO, NOT_FOUND] {
            let id = construct_native(&mut e, leaf, Message::Text("detail")).unwrap();
            assert!(
                crate::java::assignability::reference(&mut e, id, "Ljava/io/IOException;").unwrap()
            );
            assert!(
                crate::java::assignability::reference(&mut e, id, "Ljava/lang/Exception;").unwrap()
            );
            assert!(!crate::java::assignability::reference(
                &mut e,
                id,
                "Ljava/lang/RuntimeException;"
            )
            .unwrap());
            let text = message(&mut e, id).unwrap();
            assert_eq!(
                crate::strings::contents(&e, text).unwrap().as_ref(),
                "detail".encode_utf16().collect::<Vec<_>>()
            );
        }
        let cause = construct_native(&mut e, ERRNO, Message::Reference(0)).unwrap();
        assert!(
            crate::java::assignability::reference(&mut e, cause, "Ljava/lang/Exception;").unwrap()
        );
        let allocation = construct_native(&mut e, THROWABLE, Message::Text("allocation")).unwrap();
        assert_ne!(message(&mut e, allocation).unwrap(), 0);
    }
}
