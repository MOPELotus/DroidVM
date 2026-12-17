//! Android 16 System.java:1785–1792,1809–1817.
use super::{class_value::store, properties};
use crate::java::{
    constructors::{
        self,
        filter_streams::{self, Options, PRINT},
    },
    fields::{self, Operand},
    instances,
    system_clock::SYSTEM,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

fn file(e: &mut Engine, owner: &str, name: &str) -> Result<u64, Error> {
    let stream = instances::allocate(e, SYSTEM, &format!("L{owner};"))?;
    let descriptor = MemberReference {
        owner: "Ljava/io/FileDescriptor;".into(),
        name: name.into(),
        descriptor: "Ljava/io/FileDescriptor;".into(),
    };
    let Operand::Reference(fd) = fields::read(e, SYSTEM, &descriptor, 2)? else {
        return Err(Error::InvalidJavaField(
            "expected standard descriptor".into(),
        ));
    };
    let ctor = MemberReference {
        owner: format!("L{owner};"),
        name: "<init>".into(),
        descriptor: "(Ljava/io/FileDescriptor;)V".into(),
    };
    if !constructors::invoke_argument(e, &ctor, stream, Some(Value::Reference(fd)))? {
        return Err(Error::InvalidJavaMethod(
            "missing standard file stream constructor".into(),
        ));
    }
    Ok(stream)
}

fn filter(e: &mut Engine, owner: &str, wrapped: u64, options: Options) -> Result<u64, Error> {
    let spec = filter_streams::spec(owner)
        .ok_or_else(|| Error::InvalidJavaMethod("unknown standard stream".into()))?;
    let id = instances::allocate(e, SYSTEM, &format!("L{owner};"))?;
    filter_streams::initialize(e, id, &spec, wrapped, options)?;
    Ok(id)
}

pub(super) fn publish(e: &mut Engine, props: u64) -> Result<(), Error> {
    let raw = file(e, "java/io/FileInputStream", "in")?;
    let out = file(e, "java/io/FileOutputStream", "out")?;
    let err = file(e, "java/io/FileOutputStream", "err")?;
    let input = filter(
        e,
        "java/io/BufferedInputStream",
        raw,
        Options::Buffer(Some(128)),
    )?;
    store(
        e,
        SYSTEM,
        "in",
        "Ljava/io/InputStream;",
        Operand::Reference(input),
    )?;
    for (name, key, fd) in [
        ("out", "sun.stdout.encoding", out),
        ("err", "sun.stderr.encoding", err),
    ] {
        if properties::get(e, props, key)? != 0 {
            // An unavailable encoder does not prove UnsupportedEncodingException.
            return Err(Error::JavaLinkingUnavailable(format!(
                "explicit {key} requires PrintStream charset construction"
            )));
        }
        let buffer = filter(
            e,
            "java/io/BufferedOutputStream",
            fd,
            Options::Buffer(Some(128)),
        )?;
        let print = filter(e, PRINT, buffer, Options::Print(true))?;
        store(
            e,
            SYSTEM,
            name,
            "Ljava/io/PrintStream;",
            Operand::Reference(print),
        )?;
    }
    Ok(())
}
