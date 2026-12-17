//! JNI string contents are UTF-16; returned character buffers are tracked copies.
use crate::{Engine, Error};
mod android_utf8;
mod hash;
#[cfg(test)]
mod region_tests;
pub(crate) use hash::hash_code;
use std::{collections::HashMap, sync::Arc};

pub(crate) fn encode_art_utf8(units: &[u16]) -> Vec<u8> {
    android_utf8::encode(units)
}

pub(crate) const MAX_UNITS: usize = 8 * 1024 * 1024;
// Strings remain rooted until Engine teardown while GC is not implemented.
const MAX_LIVE_UNITS: usize = 32 * 1024 * 1024;
const MAX_STRINGS: usize = 1024 * 1024;
const MAX_INPUT_BYTES: usize = 16 * 1024 * 1024;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Encoding {
    Utf16,
    AndroidUtf8,
}
#[derive(Clone, Copy, Debug)]
struct Buffer {
    address: u64,
    capacity: usize,
}
#[derive(Debug)]
struct Lease {
    object: u64,
    encoding: Encoding,
    buffer: Buffer,
}
#[derive(Debug, Default)]
pub(crate) struct Store {
    pub(crate) pending_construction: std::collections::HashSet<u64>,
    values: HashMap<u64, Arc<[u16]>>,
    hashes: HashMap<u64, u32>,
    interned: HashMap<Arc<[u16]>, u64>,
    live_units: usize,
    active: HashMap<u64, Lease>,
    free: Vec<Buffer>,
}
impl Store {
    // Only for a freshly created, uninterned name before JNI publication.
    pub(crate) fn discard_unpublished_name(&mut self, id: u64) -> bool {
        let Some(units) = self.values.get(&id) else {
            return false;
        };
        if self.interned.get(units) == Some(&id)
            || self.hashes.contains_key(&id)
            || self.active.values().any(|lease| lease.object == id)
        {
            return false;
        }
        self.live_units -= units.len();
        self.values.remove(&id);
        true
    }
}
fn invalid(message: &str) -> Error {
    Error::InvalidJavaString(message.into())
}

pub(crate) fn is_string(engine: &Engine, object: u64) -> bool {
    engine.strings.values.contains_key(&object)
}

pub(crate) fn contents(engine: &Engine, object: u64) -> Result<Arc<[u16]>, Error> {
    engine
        .strings
        .values
        .get(&object)
        .map(Arc::clone)
        .ok_or_else(|| invalid("not a live String reference"))
}

// Android 16 String.java:3363–3381,2535–2549 and ART java_lang_String.cc:70–81.
// A proper substring is fresh even when all UTF-16 units were removed.
pub(crate) fn trim(e: &mut Engine, receiver: u64, units: &[u16]) -> Result<u64, Error> {
    let mut start = 0;
    let mut end = units.len();
    while start < end && units[start] <= 0x20 {
        start += 1;
    }
    while start < end && units[end - 1] <= 0x20 {
        end -= 1;
    }
    if start == 0 && end == units.len() {
        return Ok(receiver);
    }
    e.new_utf16_string(&units[start..end])
}

pub fn create(engine: &mut Engine, units: &[u16]) -> Result<u64, Error> {
    if units.len() > MAX_UNITS {
        return Err(invalid("string exceeds resource limit"));
    }
    let live_units = engine
        .strings
        .live_units
        .checked_add(units.len())
        .filter(|total| *total <= MAX_LIVE_UNITS)
        .ok_or_else(|| invalid("live string contents exceed resource limit"))?;
    if engine.strings.values.len() >= MAX_STRINGS {
        return Err(invalid("live string count exceeds resource limit"));
    }
    let contents: Arc<[u16]> = units.into();
    let object = engine.new_object(0)?;
    engine.strings.values.insert(object, contents);
    engine.strings.live_units = live_units;
    Ok(object)
}

/// Resolve a literal by exact UTF-16 contents within this VM. Ordinary `NewString`
/// remains distinct; an explicit intern of an existing object can seed the pool.
pub fn intern_units(engine: &mut Engine, units: &[u16]) -> Result<u64, Error> {
    if let Some(object) = engine.strings.interned.get(units) {
        return Ok(*object);
    }
    let object = create(engine, units)?;
    intern_object(engine, object)
}

pub fn intern_object(engine: &mut Engine, object: u64) -> Result<u64, Error> {
    let contents = engine
        .strings
        .values
        .get(&object)
        .ok_or_else(|| invalid("not a live String reference"))?;
    if let Some(canonical) = engine.strings.interned.get(contents) {
        return Ok(*canonical);
    }
    engine.strings.interned.insert(Arc::clone(contents), object);
    Ok(object)
}

pub(crate) fn c_bytes(engine: &Engine, pointer: u64) -> Result<Vec<u8>, Error> {
    let mut bytes = Vec::new();
    while bytes.len() < MAX_INPUT_BYTES {
        let address = pointer
            .checked_add(bytes.len() as u64)
            .ok_or_else(|| invalid("address overflow"))?;
        let size = (4096 - (address as usize & 4095)).min(MAX_INPUT_BYTES - bytes.len());
        let page = engine.read(address, size)?;
        if let Some(end) = page.iter().position(|byte| *byte == 0) {
            bytes.extend_from_slice(&page[..end]);
            return Ok(bytes);
        }
        bytes.extend_from_slice(&page);
    }
    Err(invalid("unterminated string or resource limit exceeded"))
}

// Android 16 ART jni_internal.cc, GetStringRegion and GetStringUTFRegion.
// Slice in UTF-16 units before converting, including when a boundary
// splits a surrogate pair. Only the Android UTF-8 routine writes a NUL.
pub(crate) fn new_string_utf(engine: &mut Engine, pointer: u64) -> Result<u64, Error> {
    let bytes = c_bytes(engine, pointer)?;
    let units = android_utf8::decode(&bytes, MAX_UNITS)?;
    create(engine, &units)
}

fn region(engine: &mut Engine, utf8: bool) -> Result<(), Error> {
    if crate::jni::pending(engine).is_some() {
        return Err(Error::JniContext(
            "JNI string region with pending exception".into(),
        ));
    }
    let string = contents(engine, engine.arg(0)?)?;
    let start = engine.arg(1)? as i32;
    let count = engine.arg(2)? as i32;
    if start < 0 || count < 0 || i64::from(start) + i64::from(count) > string.len() as i64 {
        return crate::java::BoundsException::String.raise(
            engine,
            &format!(
                "offset={start} length={count} string.length()={}",
                string.len()
            ),
        );
    }
    let units = &string[start as usize..start as usize + count as usize];
    let out = engine.arg(3)?;
    if out == 0 {
        return if count == 0 {
            Ok(())
        } else {
            Err(Error::GuestAbort("null JNI string region buffer".into()))
        };
    }
    let bytes = if utf8 {
        let mut bytes = android_utf8::encode(units);
        bytes.push(0);
        bytes
    } else {
        units.iter().flat_map(|unit| unit.to_le_bytes()).collect()
    };
    engine.write(out, &bytes)
}

pub fn call(engine: &mut Engine, slot: u32) -> Result<(), Error> {
    if matches!(slot, 220 | 221) {
        return region(engine, slot == 221);
    }
    if matches!(slot, 163..=165 | 167..=169) && crate::jni::pending(engine).is_some() {
        return Err(Error::JniContext(
            "JNI string access with pending exception".into(),
        ));
    }
    if slot == 163 {
        let length = engine.arg(1)? as u32 as i32;
        if length < 0 || length as usize > MAX_UNITS {
            return Err(invalid("invalid NewString length"));
        }
        let bytes = if length == 0 {
            Vec::new()
        } else {
            engine.read(engine.arg(0)?, length as usize * 2)?
        };
        let units: Vec<_> = bytes
            .chunks_exact(2)
            .map(|pair| u16::from_le_bytes(pair.try_into().unwrap()))
            .collect();
        let object = create(engine, &units)?;
        return engine.set_ret(object);
    }
    if slot == 167 {
        let pointer = engine.arg(0)?;
        if pointer == 0 {
            return engine.set_ret(0);
        }
        let object = new_string_utf(engine, pointer)?;
        return engine.set_ret(object);
    }
    let object = engine.arg(0)?;
    if slot == 169 && object == 0 {
        return engine.set_ret(0);
    }
    let units = engine
        .strings
        .values
        .get(&object)
        .ok_or_else(|| invalid("not a live String reference"))?;
    match slot {
        164 => {
            let length = units.len() as u64;
            engine.set_ret(length)
        }
        168 => {
            let length = android_utf8::encode(units).len() as u64;
            engine.set_ret(length)
        }
        165 => borrow(engine, object, Encoding::Utf16),
        169 => borrow(engine, object, Encoding::AndroidUtf8),
        166 => release(engine, object, Encoding::Utf16),
        170 => release(engine, object, Encoding::AndroidUtf8),
        _ => Err(Error::UnsupportedJni(slot)),
    }
}

fn borrow(engine: &mut Engine, object: u64, encoding: Encoding) -> Result<(), Error> {
    let units = &engine.strings.values[&object];
    let mut bytes = match encoding {
        Encoding::Utf16 => units
            .iter()
            .flat_map(|unit| unit.to_le_bytes())
            .collect::<Vec<_>>(),
        Encoding::AndroidUtf8 => android_utf8::encode(units),
    };
    bytes.extend_from_slice(if encoding == Encoding::Utf16 {
        &[0, 0]
    } else {
        &[0]
    });
    let buffer = if let Some(index) = engine
        .strings
        .free
        .iter()
        .position(|buffer| buffer.capacity >= bytes.len())
    {
        engine.strings.free.swap_remove(index)
    } else {
        let capacity = bytes
            .len()
            .checked_add(7)
            .ok_or_else(|| invalid("buffer size overflow"))?
            & !7;
        Buffer {
            address: engine.alloc_data(capacity as u64, 8)?,
            capacity,
        }
    };
    let result = (|| {
        engine.write(buffer.address, &bytes)?;
        let is_copy = engine.arg(1)?;
        if is_copy != 0 {
            engine.write(is_copy, &[1])?;
        } // jboolean is one byte, at x2.
        Ok::<(), Error>(())
    })();
    if let Err(error) = result {
        engine.strings.free.push(buffer);
        return Err(error);
    }
    engine.strings.active.insert(
        buffer.address,
        Lease {
            object,
            encoding,
            buffer,
        },
    );
    engine.set_ret(buffer.address)
}

fn release(engine: &mut Engine, object: u64, encoding: Encoding) -> Result<(), Error> {
    let pointer = engine.arg(1)?;
    let lease = engine
        .strings
        .active
        .get(&pointer)
        .ok_or_else(|| invalid("unknown or released character buffer"))?;
    if lease.object != object || lease.encoding != encoding {
        return Err(invalid("character buffer owner or encoding mismatch"));
    }
    let lease = engine.strings.active.remove(&pointer).unwrap();
    engine.strings.free.push(lease.buffer);
    engine.set_ret(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jni, Module, RegisterARM64};
    fn invoke(engine: &mut Engine, slot: u32, first: u64, second: u64) -> Result<u64, Error> {
        engine.uc.reg_write(RegisterARM64::X1, first)?;
        engine.uc.reg_write(RegisterARM64::X2, second)?;
        jni::call(engine, slot)?;
        engine.reg(0)
    }
    #[test]
    fn literals_and_explicit_intern_share_identity_but_creation_does_not() {
        let mut engine = Engine::new().unwrap();
        let units = [65, 0, 0xd800];
        let first = engine.new_utf16_string(&units).unwrap();
        let second = engine.new_utf16_string(&units).unwrap();
        assert_ne!(first, second);
        assert!(engine.strings.interned.is_empty());
        assert_eq!(engine.intern_string_object(second).unwrap(), second);
        assert_eq!(engine.intern_utf16_string(&units).unwrap(), second);
        assert_eq!(engine.intern_string_object(first).unwrap(), second);
        let count = engine.strings.values.len();
        let live = engine.strings.live_units;
        let cursor = engine.objects.next;
        for _ in 0..100 {
            assert_eq!(engine.intern_utf16_string(&units).unwrap(), second);
        }
        assert_eq!(engine.strings.values.len(), count);
        assert_eq!(engine.strings.live_units, live);
        assert_eq!(engine.objects.next, cursor);
        // Replacement characters and distinct unpaired surrogates never alias.
        assert_ne!(
            engine.intern_utf16_string(&[65, 0, 0xfffd]).unwrap(),
            second
        );
        assert_ne!(
            engine.intern_utf16_string(&[65, 0, 0xd801]).unwrap(),
            second
        );
        let empty = engine.intern_utf16_string(&[]).unwrap();
        assert_eq!(engine.intern_utf16_string(&[]).unwrap(), empty);
        assert!(engine.intern_string_object(1).is_err());
    }
    #[test]
    fn string_resource_failure_does_not_publish_a_literal_or_move_guest_heap() {
        let mut engine = Engine::new().unwrap();
        let canonical = engine.intern_utf16_string(&[65]).unwrap();
        let cursor = engine.objects.next;
        let count = engine.strings.values.len();
        // Exercise the boundary without consuming the full host memory budget.
        engine.strings.live_units = MAX_LIVE_UNITS;
        assert!(engine.intern_utf16_string(&[66]).is_err());
        assert_eq!(engine.intern_utf16_string(&[65]).unwrap(), canonical);
        assert_eq!(engine.objects.next, cursor);
        assert_eq!(engine.strings.values.len(), count);
        assert_eq!(engine.strings.interned.len(), 1);
        assert_eq!(engine.strings.live_units, MAX_LIVE_UNITS);
    }
    #[test]
    fn pending_exception_blocks_string_access_but_allows_both_buffer_releases() {
        let mut e = Engine::new().unwrap();
        let object = e.new_string("abc").unwrap();
        let chars = invoke(&mut e, 165, object, 0).unwrap();
        let utf = invoke(&mut e, 169, object, 0).unwrap();
        let flag = e.alloc_data(1, 1).unwrap();
        e.write(flag, &[0xcc]).unwrap();

        let class = e.intern_class("java/lang/Object").unwrap();
        let name = e.alloc_data(10, 1).unwrap();
        e.write(name, b"missing\0I\0").unwrap();
        e.uc.reg_write(RegisterARM64::X3, name + 8).unwrap();
        invoke(&mut e, 94, class, name).unwrap();
        let original = jni::pending(&e).unwrap();
        let next = e.objects.next;
        for (slot, first, second) in [
            (163, chars, 3),
            (164, object, 0),
            (165, object, flag),
            (167, utf, 0),
            (168, object, 0),
            (169, object, flag),
            (167, 0, 0),
            (169, 0, flag),
        ] {
            assert!(matches!(
                invoke(&mut e, slot, first, second),
                Err(Error::JniContext(_))
            ));
            assert_eq!(jni::pending(&e), Some(original));
            assert_eq!(e.objects.next, next);
            assert_eq!(e.strings.active.len(), 2);
            assert_eq!(e.read(flag, 1).unwrap(), [0xcc]);
        }
        for (slot, pointer) in [(166, chars), (170, utf)] {
            assert_eq!(jni::pending(&e), Some(original));
            invoke(&mut e, slot, object, pointer).unwrap();
            assert!(!e.strings.active.contains_key(&pointer));
            assert_eq!(jni::pending(&e), Some(original));
        }
        jni::call(&mut e, 17).unwrap();
        assert_eq!(invoke(&mut e, 164, object, 0).unwrap(), 3);
    }

    #[test]
    fn lengths_encodings_and_one_byte_copy_flag_match_android_jni() {
        let mut engine = Engine::new().unwrap();
        let units = [65, 0, 0xd83d, 0xde00, 0xd800];
        let object = engine.new_utf16_string(&units).unwrap();
        assert_eq!(invoke(&mut engine, 164, object, 0).unwrap(), 5);
        assert_eq!(invoke(&mut engine, 168, object, 0).unwrap(), 10);
        let flag = engine.alloc_data(8, 8).unwrap();
        engine.write(flag, &[0xaa; 8]).unwrap();
        let chars = invoke(&mut engine, 165, object, flag + 2).unwrap();
        assert_eq!(
            engine.read(flag, 8).unwrap(),
            [0xaa, 0xaa, 1, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa]
        );
        assert_eq!(
            engine.read(chars, 10).unwrap(),
            units
                .iter()
                .flat_map(|unit| unit.to_le_bytes())
                .collect::<Vec<_>>()
        );
        let utf = invoke(&mut engine, 169, object, 0).unwrap();
        assert_eq!(
            engine.read(utf, 11).unwrap(),
            [65, 0xc0, 0x80, 0xf0, 0x9f, 0x98, 0x80, 0xed, 0xa0, 0x80, 0]
        );
        invoke(&mut engine, 166, object, chars).unwrap();
        invoke(&mut engine, 170, object, utf).unwrap();
    }
    #[test]
    fn creation_preserves_units_and_android_extensions_and_rejects_invalid_lengths() {
        let mut engine = Engine::new().unwrap();
        let pointer = engine.alloc_data(32, 8).unwrap();
        engine.write(pointer, &[65, 0, 0, 0, 0, 0xd8]).unwrap();
        let object = invoke(&mut engine, 163, pointer, 3).unwrap();
        assert_eq!(*engine.strings.values[&object], [65, 0, 0xd800]);
        engine
            .write(pointer, &[0xc0, 0x80, 0xed, 0xa0, 0x80, 0])
            .unwrap();
        let utf = invoke(&mut engine, 167, pointer, 0).unwrap();
        assert_eq!(*engine.strings.values[&utf], [0, 0xd800]);
        let count = engine.strings.values.len();
        engine.write(pointer, &[0xf0, 0x90, 0x80, 0x80, 0]).unwrap();
        let extended = invoke(&mut engine, 167, pointer, 0).unwrap();
        assert_eq!(*engine.strings.values[&extended], [0xd800, 0xdc00]);
        assert!(matches!(
            invoke(&mut engine, 163, pointer, u64::MAX),
            Err(Error::InvalidJavaString(_))
        ));
        assert_eq!(engine.strings.values.len(), count + 1);
        let before = engine.strings.values.len();
        assert_eq!(invoke(&mut engine, 167, 0, 0).unwrap(), 0);
        assert_eq!(invoke(&mut engine, 169, 0, 1).unwrap(), 0);
        assert_eq!(engine.strings.values.len(), before);
        let empty = invoke(&mut engine, 163, 0, 0).unwrap();
        assert_eq!(invoke(&mut engine, 164, empty, 0).unwrap(), 0);
        assert!(matches!(
            invoke(&mut engine, 164, 1, 0),
            Err(Error::InvalidJavaString(_))
        ));
    }
    #[test]
    fn leases_are_independent_and_released_buffers_are_reused() {
        let mut engine = Engine::new().unwrap();
        let object = engine.new_string("hello").unwrap();
        let first = invoke(&mut engine, 169, object, 0).unwrap();
        let second = invoke(&mut engine, 169, object, 0).unwrap();
        assert_ne!(first, second);
        assert!(invoke(&mut engine, 166, object, first).is_err());
        assert_eq!(engine.strings.active.len(), 2);
        invoke(&mut engine, 170, object, first).unwrap();
        assert!(invoke(&mut engine, 170, object, first).is_err());
        let cursor = engine.next_data;
        for _ in 0..100 {
            let pointer = invoke(&mut engine, 169, object, 0).unwrap();
            assert_eq!(engine.read(pointer, 6).unwrap(), b"hello\0");
            invoke(&mut engine, 170, object, pointer).unwrap();
        }
        assert_eq!(engine.next_data, cursor);
        assert_eq!(engine.strings.active.len(), 1);
        let other = engine.new_string("world").unwrap();
        assert!(invoke(&mut engine, 170, other, second).is_err());
        invoke(&mut engine, 170, object, second).unwrap();
    }
    #[test]
    fn failed_copy_flag_write_does_not_leak_a_lease() {
        let mut engine = Engine::new().unwrap();
        let object = engine.new_string("x").unwrap();
        assert!(matches!(
            invoke(&mut engine, 169, object, 1),
            Err(Error::Unicorn(_))
        ));
        assert!(engine.strings.active.is_empty());
        let cursor = engine.next_data;
        let pointer = invoke(&mut engine, 169, object, 0).unwrap();
        assert_eq!(engine.next_data, cursor);
        invoke(&mut engine, 170, object, pointer).unwrap();
    }
    #[test]
    fn guest_get_utf_chars_dispatches_once_and_tracks_release() {
        let mut engine = Engine::new().unwrap();
        let object = engine.new_string("A\0😀").unwrap();
        let flag = engine.alloc_data(8, 8).unwrap();
        engine.write(flag, &[0xaa; 8]).unwrap();
        engine.uc.reg_write(RegisterARM64::X19, object).unwrap();
        engine.uc.reg_write(RegisterARM64::X20, flag).unwrap();
        let words = [
            0xa9be_7bfd,
            0xf940_0008,
            0xf940_1908,
            0x9100_43e1,
            0xd280_00c2,
            0xf2a0_0022,
            0xd63f_0100,
            0xf940_0be0,
            0xf940_0008,
            0xf940_0108 | (169 << 10),
            0xaa13_03e1,
            0xaa14_03e2,
            0xd63f_0100,
            0xaa00_03f5,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c2_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        engine
            .run_onload(&Module {
                name: "string.so".into(),
                base,
                size: words.len() as u64 * 4,
            })
            .unwrap();
        assert_eq!(
            engine.read(flag, 8).unwrap(),
            [1, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa, 0xaa]
        );
        let pointer = engine.uc.reg_read(RegisterARM64::X21).unwrap();
        assert_eq!(
            engine.read(pointer, 8).unwrap(),
            [65, 0xc0, 0x80, 0xf0, 0x9f, 0x98, 0x80, 0]
        );
        assert_eq!(engine.strings.active.len(), 1);
        invoke(&mut engine, 170, object, pointer).unwrap();
        assert!(engine.strings.active.is_empty());
    }
}
