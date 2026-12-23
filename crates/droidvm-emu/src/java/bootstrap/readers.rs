//! Android 16 libcore Reader.java:149–170, InputStreamReader.java:75–79,
//! BufferedReader.java:71–118 and sun/nio/cs/StreamDecoder.java:41,232–256.
mod lines;
use crate::java::{
    arrays,
    constructors::{assign, throwable},
    instances::Construction,
    values::Value,
};
use crate::java::{
    bytecode::{Register, Returned},
    linking::{self, Dispatch},
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

const FILE_READER: &str = "java/io/FileReader";
const READER: &str = "java/io/Reader";
const INPUT: &str = "java/io/InputStreamReader";
const BUFFERED: &str = "java/io/BufferedReader";
const FILE: &str = "java/io/FileInputStream";
const CAPACITY: i32 = 8192;

// The private StreamDecoder implementation is VM state. Never expose an
// invented sd field or pretend a CharsetDecoder Java object was allocated.
#[derive(Clone, Debug)]
pub(in crate::java) struct Decoder {
    stream: u64,
    bytes: u64,
    carried: usize,
    pending: std::collections::VecDeque<u16>,
    closed: bool,
}

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaObject(reason.into())
}

fn require(e: &Engine, id: u64, class: &str) -> Result<(), Error> {
    let instance = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.construction == Construction::Complete)
        .ok_or_else(|| invalid("reader requires a constructed object"))?;
    if instance.class != class && !(class == INPUT && instance.class == FILE_READER) {
        return Err(Error::JavaLinkingUnavailable(format!(
            "unsupported reader dependency {} (expected {class})",
            instance.class
        )));
    }
    Ok(())
}

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match e
        .java_instances
        .values
        .get(&id)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), ty.into())))
    {
        Some(Value::Reference(value)) => Ok(*value),
        _ => Err(Error::InvalidJavaField(format!("{owner}.{name}:{ty}"))),
    }
}

// BufferedReader.java:89–90. Both fields are mutable static integers.
pub(super) fn initialize_buffer_sizes(e: &mut Engine) -> Result<(), Error> {
    use crate::java::fields::Operand;
    for (field, value) in [
        ("defaultCharBufferSize", CAPACITY as u32),
        ("defaultExpectedLineLength", 80),
    ] {
        super::class_value::store(e, BUFFERED, field, "I", Operand::Word(value))?;
    }
    Ok(())
}

// FileReader evaluates new FileInputStream(arg) before entering its superclass.
pub(in crate::java) fn file_reader(
    e: &mut Engine,
    id: u64,
    descriptor: &str,
    arg: Option<&Value>,
) -> Result<(), Error> {
    use crate::java::{constructors, instances};
    let target = MemberReference {
        owner: "Ljava/io/FileInputStream;".into(),
        name: "<init>".into(),
        descriptor: descriptor.into(),
    };
    let stream = instances::allocate(e, FILE_READER, &target.owner)?;
    if !constructors::invoke_argument(e, &target, stream, arg.cloned())? {
        return Err(invalid("missing FileInputStream constructor"));
    }
    let result = constructors::invoke_super(
        e,
        id,
        INPUT,
        "(Ljava/io/InputStream;)V",
        Some(Value::Reference(stream)),
    );
    if result.is_err() {
        super::streams::input::close(e, stream)?;
    }
    result
}

pub(in crate::java) fn initialize(
    e: &mut Engine,
    id: u64,
    owner: &str,
    argument: Option<&Value>,
) -> Result<(), Error> {
    let Some(&Value::Reference(input)) = argument else {
        return Err(invalid("reader constructor requires a reference"));
    };
    if input == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    match owner {
        READER => assign(
            e,
            id,
            READER,
            "lock",
            "Ljava/lang/Object;",
            Value::Reference(input),
        ),
        INPUT => {
            require(e, input, FILE)?;
            // Android 16 Charset.java:673–678 explicitly defaults to UTF-8.
            let charset = super::charset::default_charset(e)?;
            let name = reference(
                e,
                charset,
                "java/nio/charset/Charset",
                "name",
                "Ljava/lang/String;",
            )?;
            if !crate::strings::contents(e, name)?
                .iter()
                .copied()
                .eq("UTF-8".encode_utf16())
            {
                return Err(Error::JavaLinkingUnavailable(
                    "unsupported reader charset".into(),
                ));
            }
            let bytes = arrays::allocate(e, INPUT, "[B", CAPACITY)?;
            e.java_methods.decoders.insert(
                id,
                Decoder {
                    stream: input,
                    bytes,
                    carried: 0,
                    pending: std::collections::VecDeque::new(),
                    closed: false,
                },
            );
            Ok(())
        }
        BUFFERED => {
            require(e, input, INPUT)?;
            if e.java_methods.classes[BUFFERED]
                .fields
                .get(&("defaultCharBufferSize".into(), "I".into()))
                != Some(&Value::Int(CAPACITY))
            {
                return Err(Error::JavaLinkingUnavailable(
                    "nondefault BufferedReader buffer size".into(),
                ));
            }
            let buffer = arrays::allocate(e, BUFFERED, "[C", CAPACITY)?;
            assign(
                e,
                id,
                BUFFERED,
                "in",
                "Ljava/io/Reader;",
                Value::Reference(input),
            )?;
            assign(e, id, BUFFERED, "cb", "[C", Value::Reference(buffer))?;
            assign(e, id, BUFFERED, "markedChar", "I", Value::Int(-1))
        }
        _ => Err(invalid("unknown reader constructor")),
    }
}

const CLOSEABLE: &str = "java/io/Closeable";
const AUTO: &str = "java/lang/AutoCloseable";

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    [
        (BUFFERED, "readLine", "()Ljava/lang/String;", 1),
        (BUFFERED, "close", "()V", 1),
        (INPUT, "close", "()V", 1),
        (READER, "read", "([C)I", 1),
        (READER, "close", "()V", 0x401),
        (CLOSEABLE, "close", "()V", 0x401),
        (AUTO, "close", "()V", 0x401),
    ]
    .into_iter()
    .filter(move |m| m.0 == owner)
    .map(|(_, name, descriptor, access_flags)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags,
        code: None,
    })
}

fn declared(e: &Engine, class: &str, target: &MemberReference) -> bool {
    e.java_methods.classes.get(class).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && definitions(class).any(|expected| {
                expected.name == target.name
                    && expected.descriptor == target.descriptor
                    && c.definition.methods.iter().any(|m| {
                        m.name == target.name
                            && m.descriptor == target.descriptor
                            && m.access_flags == expected.access_flags
                            && m.code.is_none()
                    })
            })
    })
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    opcode: u8,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if !matches!(target.name.as_str(), "readLine" | "close" | "read") {
        return Ok(None);
    }
    let owner = crate::java::classes::name(&target.owner)?;
    let declaration = match (owner.as_str(), target.name.as_str()) {
        (FILE_READER, "close") => INPUT,
        (FILE_READER | INPUT, "read") => READER,
        _ => &owner,
    };
    if !definitions(declaration).any(|m| m.name == target.name && m.descriptor == target.descriptor)
    {
        return Ok(None);
    }
    let interface = matches!(owner.as_str(), CLOSEABLE | AUTO);
    if id != 0
        && !e
            .java_instances
            .values
            .get(&id)
            .is_some_and(|v| matches!(v.class.as_str(), INPUT | BUFFERED | FILE_READER))
    {
        return Ok(None);
    }
    if args.len() != usize::from(target.name == "read")
        || !matches!(
            (interface, opcode),
            (true, 0x72 | 0x78) | (false, 0x6e | 0x74)
        )
        || !declared(e, declaration, target)
    {
        return Err(Error::InvalidJavaMethod("invalid reader invocation".into()));
    }
    if id == 0 {
        let method = crate::java::types::pretty_method(target)?;
        let kind = if interface { "interface" } else { "virtual" };
        let msg = format!("Attempt to invoke {kind} method '{method}' on a null object reference");
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, &msg)?,
        });
    }
    let dispatch = if interface {
        Dispatch::Interface
    } else {
        Dispatch::Virtual
    };
    let (class, _) = linking::virtual_method(e, caller, target, id, dispatch)?;
    require(e, id, if class == READER { INPUT } else { &class })?;
    if !declared(e, &class, target) {
        return Err(Error::InvalidJavaMethod(
            "invalid reader implementation".into(),
        ));
    }
    if target.name == "read" {
        let buffer = match args[0] {
            Register::Reference(id) => id,
            Register::Word(0) => 0,
            _ => return Err(invalid("expected char array")),
        };
        return Ok(Some(Returned::Word(lines::read(e, id, buffer)? as u32)));
    }
    if target.name == "readLine" {
        Ok(Some(Returned::Reference(lines::read_line(e, id)?)))
    } else {
        lines::close(e, id, &class)?;
        Ok(Some(Returned::Void))
    }
}

#[cfg(test)]
mod tests;
