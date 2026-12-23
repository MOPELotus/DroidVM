//! Android 16 ART `jni_internal.cc` routes String construction to `StringFactory`.
//! Byte slices use standard Android charsets, not JNI modified UTF-8.
use super::Register;
use crate::java::{
    arrays, boxed, classes, constructors::throwable, fields, string_factories as factory,
    Descriptor,
};
use crate::{strings, Engine, Error};
use Register::{Reference as Ref, Word};

const STRING: &str = "java/lang/String";
const FACTORY: &str = "java/lang/StringFactory";

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaMethod(reason.into())
}

pub(crate) fn call(e: &mut Engine, slot: u32) -> Result<(), Error> {
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext("NewObject with pending exception".into()));
    }
    let class = e.arg(0)?;
    if slot == 27 {
        // Android 16 ART jni_internal.cc AllocObject initializes the class,
        // then allocates without invoking <init>. String has its own layout.
        let descriptor = crate::java::class_queries::descriptor(e, class)?;
        let owner = classes::name(&descriptor)?;
        let object = if owner == STRING {
            classes::initialize_engine(e, STRING, e.current_tid)?;
            strings::create(e, &[])?
        } else {
            crate::java::instances::allocate(e, &owner, &descriptor)?
        };
        return e.set_ret(object);
    }
    let key = super::jni_method(e)?;
    if key.is_static || key.name != "<init>" || e.classes.get(&key.class) != Some(&class) {
        return Err(invalid("JNI constructor class or method ID mismatch"));
    }
    if uses_string_argument(e, &key)? {
        return string_argument_constructor(e, slot - 28, &key, None);
    }
    if throwable::declared(e, &key)? {
        let signature = Descriptor::parse(&key.descriptor)?;
        let args = super::jni_arguments(e, slot - 28, &signature.parameters)?;
        let object = match args.as_slice() {
            [] => throwable::from_reference(e, &key.class, 0)?,
            [Ref(id)] => throwable::from_reference(e, &key.class, *id)?,
            [Word(index), Word(size)] if key.class == throwable::CURSOR_BOUNDS => {
                throwable::cursor_bounds(e, *index as i32, *size as i32)?
            }
            _ => return Err(invalid("unexpected Throwable constructor arguments")),
        };
        return e.set_ret(object);
    }
    if boxed::declared(e, &key.class, &key.name, &key.descriptor, false)? {
        let signature = Descriptor::parse(&key.descriptor)?;
        let args = super::jni_arguments(e, slot - 28, &signature.parameters)?;
        let [Word(value)] = args.as_slice() else {
            return Err(invalid("expected one int constructor argument"));
        };
        let object = boxed::new_integer(e, *value as i32)?;
        return e.set_ret(object);
    }
    if crate::java::constructors::declared(e, &key)? {
        let signature = Descriptor::parse(&key.descriptor)?;
        let args = super::jni_arguments(e, slot - 28, &signature.parameters)?;
        let result = pinned(e, key, &args, None).map(super::Returned::Reference);
        return super::jni_static::publish_managed(e, 114, result);
    }
    if !crate::java::bootstrap::owns(&key.class) {
        return managed(e, slot - 28, key, None);
    }
    if key.class != STRING {
        return Err(Error::JavaLinkingUnavailable(
            "general JNI constructor invocation".into(),
        ));
    }
    let signature = Descriptor::parse(&key.descriptor)?;
    let args = super::jni_arguments(e, slot - 28, &signature.parameters)?;
    let result = construct_string(e, &key.descriptor, &args);
    super::jni_static::publish_managed(e, 114, result.map(super::Returned::Reference))
}

// CallNonvirtualVoidMethod and NewObject share the pinned constructor
// bodies. Only NewObject owns an unpublished allocation on failure.
pub(super) fn initialize_allocated(
    e: &mut Engine,
    slot: u32,
    receiver: u64,
    mirror: u64,
    key: crate::java::Key,
) -> Result<(), Error> {
    if key.is_static || e.classes.get(&key.class) != Some(&mirror) {
        return Err(invalid("constructor class or method ID mismatch"));
    }
    if !crate::java::bootstrap::owns(&key.class) {
        return managed(e, slot - 91, key, Some(receiver));
    }
    if key.name == "<init>" && uses_string_argument(e, &key)? {
        return string_argument_constructor(e, slot - 91, &key, Some(receiver));
    }
    if !crate::java::constructors::declared(e, &key)? {
        return Err(invalid(
            "unsupported nonvirtual constructor or class mismatch",
        ));
    }
    let signature = Descriptor::parse(&key.descriptor)?;
    let args = super::arguments_at(e, slot - 91, &signature.parameters, 4)?;
    let result = pinned(e, key, &args, Some(receiver)).map(|_| super::Returned::Void);
    super::jni_static::publish_managed(e, 141, result)
}

fn uses_string_argument(e: &Engine, key: &crate::java::Key) -> Result<bool, Error> {
    if crate::java::file::child_constructor(&key.descriptor) && key.class == "java/io/File" {
        return crate::java::file::declared(e, &key.class, &key.name, &key.descriptor);
    }
    Ok(key.descriptor == "(Ljava/lang/String;)V"
        && (crate::java::file::declared(e, &key.class, &key.name, &key.descriptor)?
            || (matches!(
                key.class.as_str(),
                crate::java::builder::OWNER
                    | crate::java::builder::BUFFER
                    | crate::java::json_array::OWNER
                    | crate::java::bootstrap::intent_filter::OWNER
                    | "java/io/FileReader"
                    | "java/io/FileInputStream"
            ) && crate::java::constructors::declared(e, key)?)))
}
fn string_argument_constructor(
    e: &mut Engine,
    variant: u32,
    key: &crate::java::Key,
    receiver: Option<u64>,
) -> Result<(), Error> {
    let signature = Descriptor::parse(&key.descriptor)?;
    let args = super::arguments_at(
        e,
        variant,
        &signature.parameters,
        if receiver.is_some() { 4 } else { 3 },
    )?;
    let (parent, input) = match (key.descriptor.as_str(), args.as_slice()) {
        ("(Ljava/lang/String;)V", [Ref(input)]) => (None, *input),
        (
            crate::java::file::CHILD_CTOR | crate::java::file::STRING_CHILD_CTOR,
            [Ref(parent), Ref(child)],
        ) => (Some(*parent), *child),
        _ => return Err(invalid("invalid String constructor arguments")),
    };
    let id = match receiver {
        Some(id) => id,
        None => crate::java::instances::allocate(e, &key.class, &format!("L{};", key.class))?,
    };
    let result = match parent {
        None => crate::java::constructors::string_argument(e, &key.class, id, input),
        Some(parent) => crate::java::file::initialize_pair(e, id, &key.descriptor, parent, input),
    };
    if receiver.is_some() {
        super::jni_static::publish_managed(e, 141, result.map(|()| super::Returned::Void))
    } else {
        if result.is_err() {
            e.java_instances.discard_unpublished(id);
        }
        super::jni_static::publish_managed(e, 114, result.map(|()| super::Returned::Reference(id)))
    }
}

fn managed(
    e: &mut Engine,
    variant: u32,
    key: crate::java::Key,
    receiver: Option<u64>,
) -> Result<(), Error> {
    let signature = Descriptor::parse(&key.descriptor)?;
    let args = super::arguments_at(
        e,
        variant,
        &signature.parameters,
        if receiver.is_some() { 4 } else { 3 },
    )?;
    let target = droidvm_apk::dex::MemberReference {
        owner: format!("L{};", key.class),
        name: key.name,
        descriptor: key.descriptor,
    };
    let object = match receiver {
        Some(id) => id,
        None => crate::java::instances::allocate(e, &key.class, &target.owner)?,
    };
    let frame = prepare_managed(e, object, &target, args, receiver.is_none())?;
    let result = super::execute_entry(frame, Some(e));
    if receiver.is_some() {
        super::jni_static::publish_managed(e, 141, result)
    } else {
        super::jni_static::publish_managed(
            e,
            114,
            result.map(|_| super::Returned::Reference(object)),
        )
    }
}

fn prepare_managed(
    e: &mut Engine,
    object: u64,
    target: &droidvm_apk::dex::MemberReference,
    args: Vec<Register>,
    fresh: bool,
) -> Result<super::Frame<'static>, Error> {
    let mut words = Vec::with_capacity(args.len() + 1);
    words.push(Ref(object));
    words.extend(args);
    let frame = super::managed_constructor::prepare(e, None, target, &words)
        .and_then(|frame| frame.ok_or_else(|| invalid("missing managed constructor frame")))
        .inspect_err(|_| {
            // The constructor has not started, so this allocation cannot have escaped.
            if fresh {
                e.java_instances.discard_unpublished(object);
            }
        })?;
    Ok(frame)
}

/// Invoke only a public no-argument constructor declared by a concrete APK class.
/// The caller handles manifest resolution and any framework fallback policy.
pub(in crate::java) fn new_public_instance(e: &mut Engine, owner: &str) -> Result<u64, Error> {
    crate::java::archive::ensure_loaded(e, owner)?;
    let class = &e.java_methods.classes[owner];
    let mut matches = class
        .definition
        .methods
        .iter()
        .filter(|m| m.name == "<init>" && m.descriptor == "()V");
    if class.source.is_none()
        || class.definition.access_flags & 0x601 != 1
        || !matches
            .next()
            .is_some_and(|m| m.access_flags & 0x1050f == 0x10001 && m.code.is_some())
        || matches.next().is_some()
    {
        return Err(invalid(
            "expected public concrete DEX class with public ()V constructor",
        ));
    }
    let target = droidvm_apk::dex::MemberReference {
        owner: format!("L{owner};"),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    new_managed_instance(e, owner, &target, vec![])
}

pub(in crate::java) fn new_managed_instance(
    e: &mut Engine,
    owner: &str,
    target: &droidvm_apk::dex::MemberReference,
    args: Vec<Register>,
) -> Result<u64, Error> {
    let object = crate::java::instances::allocate(e, owner, &target.owner)?;
    let frame = prepare_managed(e, object, target, args, true)?;
    match super::execute_entry(frame, Some(e))? {
        super::Returned::Void => Ok(object),
        _ => Err(invalid("constructor did not return void")),
    }
}

pub(super) fn bootstrap_arguments(
    e: &mut Engine,
    descriptor: &str,
    args: &[Register],
) -> Result<crate::java::constructors::Arguments, Error> {
    use crate::java::{assignability, bootstrap::handler, constructors::Arguments, values::Value};
    if descriptor != handler::PAIR {
        return bootstrap_argument(descriptor, args).map(Into::into);
    }
    let [looper, callback] = args else {
        return Err(invalid("Handler requires Looper and Callback arguments"));
    };
    let mut reference = |reg: &Register, ty: &str| match *reg {
        Word(0) => Ok(0),
        Ref(id) if assignability::reference(e, id, ty)? => Ok(id),
        _ => Err(invalid("incompatible Handler constructor argument")),
    };
    Ok(Arguments {
        first: Some(Value::Reference(reference(looper, "Landroid/os/Looper;")?)),
        second_reference: Some(reference(callback, handler::CALLBACK)?),
    })
}

fn bootstrap_argument(
    descriptor: &str,
    args: &[Register],
) -> Result<Option<crate::java::values::Value>, Error> {
    use crate::java::values::Value;
    match (descriptor, args) {
        ("()V", []) => Ok(None),
        (
            "(Landroid/content/Context;)V"
            | "(Ljava/lang/Object;)V"
            | "(Ljava/lang/Runnable;)V"
            | "(Ljava/io/File;)V"
            | "(Ljava/io/FileDescriptor;)V"
            | "(Ljava/io/InputStream;)V"
            | "(Ljava/io/Reader;)V"
            | "(Ljava/io/OutputStream;)V"
            | "(Landroid/os/Looper;)V"
            | "(Landroid/os/Handler$Callback;)V"
            | "(Ljava/util/Collection;)V"
            | "(Ljava/util/Properties;)V",
            [Ref(id)],
        ) => Ok(Some(Value::Reference(*id))),
        (
            "(Landroid/content/Context;)V"
            | "(Ljava/lang/Object;)V"
            | "(Ljava/lang/Runnable;)V"
            | "(Ljava/io/File;)V"
            | "(Ljava/io/FileDescriptor;)V"
            | "(Ljava/io/InputStream;)V"
            | "(Ljava/io/Reader;)V"
            | "(Ljava/io/OutputStream;)V"
            | "(Landroid/os/Looper;)V"
            | "(Landroid/os/Handler$Callback;)V"
            | "(Ljava/util/Collection;)V"
            | "(Ljava/util/Properties;)V",
            [Word(0)],
        ) => Ok(Some(Value::Reference(0))),
        ("(Z)V", [Word(value @ 0..=1)]) => Ok(Some(Value::Boolean(*value != 0))),
        ("(I)V", [Word(value)]) => Ok(Some(Value::Int(*value as i32))),
        _ => Err(invalid("invalid bootstrap constructor arguments")),
    }
}

pub(super) fn filter_arguments(
    e: &mut Engine,
    spec: &crate::java::constructors::filter_streams::Spec,
    signature: &str,
    args: &[Register],
) -> Result<(u64, crate::java::constructors::filter_streams::Options), Error> {
    use crate::java::constructors::filter_streams::{Options, PRINT};
    let (arg, options) = match (signature, args, spec.stream) {
        (sig, [arg], PRINT) if sig == spec.default => (arg, Options::Print(false)),
        (sig, [arg, Word(flush @ 0..=1)], PRINT) if sig == spec.extended => {
            (arg, Options::Print(*flush != 0))
        }
        (sig, [arg], _) if sig == spec.default => (arg, Options::Buffer(None)),
        (sig, [arg, Word(size)], owner) if owner != PRINT && sig == spec.extended => {
            (arg, Options::Buffer(Some(*size as i32)))
        }
        _ => return Err(invalid("invalid filter stream arguments")),
    };
    let input = match arg {
        Ref(id) => *id,
        Word(0) => 0,
        _ => return Err(invalid("expected stream reference")),
    };
    if !crate::java::assignability::reference(e, input, spec.wrapped)? {
        return Err(invalid("incompatible wrapped stream"));
    }
    Ok((input, options))
}

pub(super) fn path_element(
    sig: &str,
    e: &mut Engine,
    receiver: Option<u64>,
    args: &[Register],
) -> Result<u64, Error> {
    use crate::java::constructors::path_element::{resource, zip, DEX_CTOR, PAIR_CTOR, ZIP_CTOR};
    let reference = |arg: &Register| match arg {
        Ref(id) => Ok(*id),
        Word(0) => Ok(0),
        _ => Err(invalid("expected a reference argument")),
    };
    match (sig, args) {
        (ZIP_CTOR, [path, dir]) => zip(e, receiver, reference(path)?, reference(dir)?),
        (DEX_CTOR, [dex]) => resource(e, receiver, reference(dex)?, 0),
        (PAIR_CTOR, [dex, path]) => resource(e, receiver, reference(dex)?, reference(path)?),
        _ => Err(invalid("invalid path element arguments")),
    }
}

fn pinned(
    e: &mut Engine,
    key: crate::java::Key,
    args: &[Register],
    receiver: Option<u64>,
) -> Result<u64, Error> {
    use crate::java::constructors::{filter_streams, path_element};
    if crate::java::bootstrap::providers::resolve(e, &key.class, &key.name, &key.descriptor, false)?
        .is_some()
    {
        return crate::java::bootstrap::providers::construct(e, &key.class, receiver, args);
    }
    if key.class == crate::java::bootstrap::reentrant_lock::LOCK {
        return crate::java::bootstrap::reentrant_lock::constructor(e, receiver, args);
    }
    if crate::java::bootstrap::date_format::declared(e, &key.class, &key.name, &key.descriptor)? {
        return crate::java::bootstrap::date_format::constructor(
            e,
            receiver,
            &key.class,
            &key.descriptor,
            args,
        );
    }
    if key.class == crate::java::bootstrap::random::OWNER {
        return crate::java::bootstrap::random::constructor(e, receiver, &key.descriptor, args);
    }
    if key.class == crate::java::bootstrap::uuid::OWNER {
        return crate::java::bootstrap::uuid::constructor(e, receiver, args);
    }
    if path_element::specialized(&key.class, &key.descriptor) {
        return path_element(&key.descriptor, e, receiver, args);
    }
    if let Some(spec) = filter_streams::spec(&key.class) {
        let (input, options) = filter_arguments(e, &spec, &key.descriptor, args)?;
        let object = match receiver {
            Some(id) => id,
            None => {
                crate::java::instances::allocate(e, spec.stream, &format!("L{};", spec.stream))?
            }
        };
        return filter_streams::initialize(e, object, &spec, input, options)
            .map(|()| object)
            .inspect_err(|_| {
                if receiver.is_none() {
                    e.java_instances.discard_unpublished(object);
                }
            });
    }
    let argument = bootstrap_arguments(e, &key.descriptor, args)?;
    // Reject a mistyped JNI reference before reserving a receiver handle.
    if let (Some(crate::java::values::Value::Reference(id)), None) =
        (&argument.first, argument.second_reference)
    {
        let descriptor = key
            .descriptor
            .strip_prefix('(')
            .and_then(|d| d.strip_suffix(")V"))
            .ok_or_else(|| invalid("invalid reference constructor"))?;
        if !crate::java::assignability::reference(e, *id, descriptor)? {
            return Err(invalid("incompatible reference constructor argument"));
        }
    }
    let target = droidvm_apk::dex::MemberReference {
        owner: format!("L{};", key.class),
        name: key.name,
        descriptor: key.descriptor,
    };
    let object = match receiver {
        Some(id) => id,
        None => crate::java::instances::allocate(e, &key.class, &target.owner)?,
    };
    match crate::java::constructors::invoke_argument(e, &target, object, argument) {
        Ok(true) => Ok(object),
        result => {
            if receiver.is_none() {
                e.java_instances.discard_unpublished(object);
            }
            result?;
            Err(invalid("bootstrap constructor body unavailable"))
        }
    }
}

fn slice<'a>(
    e: &'a mut Engine,
    id: u64,
    ty: &str,
    region: Option<(u32, u32)>,
) -> Result<&'a [u8], Error> {
    if id == 0 {
        return Err(java_error(e, "java/lang/NullPointerException")?);
    }
    if arrays::descriptor(e, id) != Some(ty) {
        return Err(invalid("String constructor array type mismatch"));
    }
    let Some((offset, count)) = region else {
        return arrays::primitive_bytes(e, id);
    };
    let length = arrays::length(e, id)?;
    if (offset as i32) < 0
        || (count as i32) < 0
        || offset as usize > length
        || count as usize > length - offset as usize
    {
        return Err(java_error(e, "java/lang/StringIndexOutOfBoundsException")?);
    }
    let width = match ty {
        "[B" => 1,
        "[C" => 2,
        "[I" => 4,
        _ => return Err(invalid("unexpected String array component")),
    };
    let bytes = arrays::primitive_bytes(e, id)?;
    Ok(&bytes[offset as usize * width..(offset as usize + count as usize) * width])
}

pub(super) fn chars(e: &mut Engine, id: u64, range: Option<(u32, u32)>) -> Result<Vec<u16>, Error> {
    let bytes = slice(e, id, "[C", range)?;
    if bytes.len() / 2 > strings::MAX_UNITS {
        return Err(Error::InvalidJavaString(
            "char array exceeds VM string limit".into(),
        ));
    }
    Ok(bytes
        .chunks_exact(2)
        .map(|p| u16::from_le_bytes([p[0], p[1]]))
        .collect())
}

fn empty(e: &mut Engine) -> Result<Vec<u16>, Error> {
    let fields::Operand::Reference(array) = fields::read(
        e,
        FACTORY,
        &droidvm_apk::dex::MemberReference {
            owner: "Llibcore/util/EmptyArray;".into(),
            name: "CHAR".into(),
            descriptor: "[C".into(),
        },
        2,
    )?
    else {
        return Err(invalid("EmptyArray.CHAR must be an array"));
    };
    chars(e, array, Some((0, 0)))
}

fn java_error(e: &mut Engine, class: &str) -> Result<Error, Error> {
    Ok(Error::UncaughtJavaException {
        object: crate::java::constructors::throwable::construct(
            e,
            class,
            crate::java::constructors::throwable::Message::Text("String constructor"),
        )?,
    })
}

pub(super) fn construct_string(
    e: &mut Engine,
    desc: &str,
    args: &[Register],
) -> Result<u64, Error> {
    let method =
        factory::constructor(desc)?.ok_or_else(|| invalid("unknown String constructor"))?;
    if method.constructor_access_flags & 1 == 0
        || matches!(
            desc,
            "([BB)V"
                | "(II[C)V"
                | "([BLjava/nio/charset/Charset;)V"
                | "([BIILjava/nio/charset/Charset;)V"
                | "(Ljava/lang/StringBuffer;)V"
        )
    {
        return Err(Error::JavaLinkingUnavailable(format!(
            "unmodeled or inaccessible String constructor {desc}"
        )));
    }
    let signature = Descriptor::parse(desc)?;
    if signature.parameters.len() != args.len() {
        return Err(invalid("String constructor argument count mismatch"));
    }
    let args = signature
        .parameters
        .iter()
        .zip(args)
        .map(|(ty, arg)| match (ty, arg) {
            (crate::java::Type::Object(_) | crate::java::Type::Array(..), Word(0)) => Ok(Ref(0)),
            (crate::java::Type::Object(_) | crate::java::Type::Array(..), Ref(id)) => Ok(Ref(*id)),
            (crate::java::Type::Primitive(_), Word(value)) => Ok(Word(*value)),
            _ => Err(invalid("String constructor register shape mismatch")),
        })
        .collect::<Result<Vec<_>, _>>()?;
    if args.iter().any(|a| matches!(a, Ref(0))) {
        return Err(java_error(e, "java/lang/NullPointerException")?);
    }
    classes::initialize_engine(e, STRING, e.current_tid)?;
    classes::initialize_engine(e, FACTORY, e.current_tid)?;
    construct(e, method, desc, &args)
}

fn construct(
    e: &mut Engine,
    method: &factory::Factory,
    desc: &str,
    args: &[Register],
) -> Result<u64, Error> {
    // The constructor descriptor distinguishes equal-width words such as
    // byte coder vs legacy int high-byte. The metadata validates the mapping.
    let utf8 = (*b"UTF-8").map(u16::from); // Charset.defaultCharset() is UTF-8 on Android.
    let units = match (desc, args) {
        ("()V", []) => empty(e)?,
        ("(Ljava/lang/StringBuilder;)V", [Ref(0)]) => {
            return Err(Error::UncaughtJavaException {
                object: crate::java::constructors::throwable::throw_null(e)?,
            })
        }
        ("(Ljava/lang/StringBuilder;)V", [Ref(id)]) => {
            return crate::java::builder::copy_string(e, *id)
        }
        ("(Ljava/lang/String;)V", [Ref(s)]) => {
            let contents = strings::contents(e, *s)?;
            return strings::create(e, &contents);
        }
        ("([C)V", [Ref(c)]) => chars(e, *c, None)?,
        ("([CII)V", [Ref(c), Word(off), Word(n)]) | ("(II[C)V", [Word(off), Word(n), Ref(c)]) => {
            chars(e, *c, Some((*off, *n)))?
        }
        ("([B)V", [Ref(b)]) => factory::decode(slice(e, *b, "[B", None)?, &utf8)?,
        ("([BII)V", [Ref(b), Word(off), Word(n)]) => {
            factory::decode(slice(e, *b, "[B", Some((*off, *n)))?, &utf8)?
        }
        ("([BLjava/lang/String;)V", [Ref(b), Ref(s)]) => {
            let charset = strings::contents(e, *s)?;
            factory::decode(slice(e, *b, "[B", None)?, &charset)?
        }
        ("([BIILjava/lang/String;)V", [Ref(b), Word(off), Word(n), Ref(s)]) => {
            let charset = strings::contents(e, *s)?;
            factory::decode(slice(e, *b, "[B", Some((*off, *n)))?, &charset)?
        }
        ("([BB)V", [Ref(b), Word(coder)]) => {
            factory::coded(slice(e, *b, "[B", None)?, *coder as i8)?
        }
        ("([BI)V", [Ref(b), Word(high)]) => {
            factory::high_bytes(slice(e, *b, "[B", None)?, *high as i32)?
        }
        ("([BIII)V", [Ref(b), Word(high), Word(off), Word(n)]) => {
            factory::high_bytes(slice(e, *b, "[B", Some((*off, *n)))?, *high as i32)?
        }
        ("([III)V", [Ref(data), Word(off), Word(n)]) => {
            let bytes = slice(e, *data, "[I", Some((*off, *n)))?;
            if bytes
                .chunks_exact(4)
                .any(|b| u32::from_le_bytes(b.try_into().unwrap()) > 0x0010_ffff)
            {
                return Err(java_error(e, "java/lang/IllegalArgumentException")?);
            }
            factory::code_points(bytes)?
        }
        _ => {
            return Err(Error::JavaLinkingUnavailable(format!(
                "StringFactory.{}{} invocation",
                method.name, method.descriptor
            )))
        }
    };
    strings::create(e, &units)
}

#[cfg(test)]
mod alloc_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod tests;
