//! Android 16 ART `jni_internal.cc` primitive array regions, JNI slots 199..214.
//! These void calls exchange data with guest memory, never host pointers.
use super::Contents;
use crate::{Engine, Error};

const COMPONENTS: [(&str, &str); 8] = [
    ("[Z", "boolean"),
    ("[B", "byte"),
    ("[C", "char"),
    ("[S", "short"),
    ("[I", "int"),
    ("[J", "long"),
    ("[F", "float"),
    ("[D", "double"),
];

fn abort(reason: &str) -> Error {
    Error::JniContext(format!("JNI abort: {reason}"))
}

pub(crate) fn copy(engine: &mut Engine, slot: u32) -> Result<(), Error> {
    let (kind, set) = match slot {
        199..=206 => ((slot - 199) as usize, false),
        207..=214 => ((slot - 207) as usize, true),
        _ => return Err(Error::UnsupportedJni(slot)),
    };
    let object = engine.arg(0)?;
    if crate::jni::pending(engine).is_some() {
        return Err(Error::JniContext(
            "JNI array region with pending exception".into(),
        ));
    }
    let start = engine.arg(1)? as i32;
    let len = engine.arg(2)? as i32;
    let (descriptor, name) = COMPONENTS[kind];
    let array = engine
        .java_arrays
        .values
        .get(&object)
        .ok_or_else(|| abort("null or invalid primitive array"))?;
    if array.descriptor != descriptor {
        return Err(abort("primitive array class mismatch"));
    }
    let Contents::Primitive { width, .. } = &array.contents else {
        return Err(abort("primitive array storage required"));
    };
    let count = array.length();
    // jsize is signed 32-bit. Never add start+length before checking
    // both operands against the actual element count.
    if start < 0 || len < 0 || start as usize > count || len as usize > count - start as usize {
        let which = if set { "dst" } else { "src" };
        return crate::java::BoundsException::Array.raise(
            engine,
            &format!("{name}[] offset={start} length={len} {which}.length={count}"),
        );
    }
    let begin = start as usize * width;
    let range = begin..begin + len as usize * width;
    if range.is_empty() {
        return Ok(());
    }
    let buffer = engine.arg(3)?;
    if buffer == 0 {
        return Err(abort("null native buffer for nonempty array region"));
    }
    if set {
        // Read the entire region before changing any element. No pointer
        // into the VM array survives a guest access failure.
        let data = engine.read(buffer, range.len())?;
        let array = engine.java_arrays.values.get_mut(&object).unwrap();
        let Contents::Primitive { bytes, .. } = &mut array.contents else {
            unreachable!()
        };
        bytes[range].copy_from_slice(&data);
    } else {
        let Contents::Primitive { bytes, .. } = &engine.java_arrays.values[&object].contents else {
            unreachable!()
        };
        // Preflight the entire destination before copying. No extra array
        // clone is necessary even for a large output region.
        crate::libc_memory::access(engine, buffer, range.len() as u64, true)?;
        engine.uc.mem_write(buffer, &bytes[range])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
