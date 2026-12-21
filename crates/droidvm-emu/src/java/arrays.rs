//! VM array identity and zero-initialized contents; not ART physical heap layout.
pub(super) mod arraycopy;
pub(super) mod clone;
pub(super) mod copy_of;
mod elements;
mod objects;
pub(crate) use objects::call as object_array;
#[cfg(test)]
mod object_tests;
mod region;
use crate::{Engine, Error};
pub(crate) use elements::call as elements_call;
pub(crate) use region::copy as copy_region;
use std::collections::HashMap;
const MAX_BYTES: usize = 64 * 1024 * 1024;
const MAX_LIVE_BYTES: usize = 128 * 1024 * 1024;
const MAX_ARRAYS: usize = 1024 * 1024;
#[derive(Debug)]
enum Contents {
    References(Vec<u64>),
    Primitive { width: usize, bytes: Vec<u8> },
}
#[derive(Debug)]
struct Array {
    descriptor: String,
    contents: Contents,
}
impl Array {
    fn length(&self) -> usize {
        match &self.contents {
            Contents::References(values) => values.len(),
            Contents::Primitive { width, bytes } => bytes.len() / width,
        }
    }
}
#[derive(Debug, Default)]
pub(crate) struct Store {
    values: HashMap<u64, Array>,
    live_bytes: usize,
    // Each outstanding guest pointer owns a separate snapshot. The VM
    // object's descriptor and length remain fixed throughout its lifetime.
    element_copies: HashMap<u64, u64>,
}
impl Store {
    pub(super) fn discard_unpublished_members(&mut self, id: u64) -> bool {
        let Some(array) = self.values.get(&id) else {
            return false;
        };
        if array.descriptor != "[Ljava/lang/Thread;" {
            return false;
        }
        self.live_bytes -= array.length() * 8;
        self.values.remove(&id);
        true
    }

    pub(crate) fn owns_elements(&self, pointer: u64) -> bool {
        self.element_copies.contains_key(&pointer)
    }
}
fn invalid(message: &str) -> Error {
    Error::InvalidJavaArray(message.into())
}

fn exception(e: &mut Engine, class: &str, message: &str) -> Result<Error, Error> {
    use super::constructors::throwable;
    Ok(Error::UncaughtJavaException {
        object: throwable::construct_native(e, class, throwable::Message::Text(message))?,
    })
}

impl Engine {
    /// Allocate a fresh Java byte array initialized with a copy of `bytes`.
    pub fn new_byte_array(&mut self, bytes: &[u8]) -> Result<u64, Error> {
        let length =
            i32::try_from(bytes.len()).map_err(|_| invalid("byte array length overflow"))?;
        let array = allocate(self, "", "[B", length)?;
        byte_slice_mut(self, array)?.copy_from_slice(bytes);
        Ok(array)
    }
}

pub(super) fn allocate(
    engine: &mut Engine,
    caller: &str,
    descriptor: &str,
    length: i32,
) -> Result<u64, Error> {
    allocate_initialized(engine, descriptor, length, Init::Managed(caller, None))
}
pub(super) fn from_chars(engine: &mut Engine, caller: &str, units: &[u16]) -> Result<u64, Error> {
    let length =
        i32::try_from(units.len()).map_err(|_| invalid("char contents length overflow"))?;
    allocate_initialized(engine, "[C", length, Init::Managed(caller, Some(units)))
}
#[derive(Clone, Copy)]
enum Init<'a> {
    Managed(&'a str, Option<&'a [u16]>),
    // The caller already holds a resolved class mirror. JNI does not
    // repeat the access check performed for DEX new-array.
    JniReference(u64),
    // Arrays.copyOf has a resolved runtime type and a checked prefix.
    CopyReferences(u64),
    CopyPrimitive(u64),
}

fn allocate_initialized(
    engine: &mut Engine,
    descriptor: &str,
    length: i32,
    init: Init<'_>,
) -> Result<u64, Error> {
    let (caller, chars, initial) = match init {
        Init::Managed(caller, chars) => (Some(caller), chars, 0),
        Init::JniReference(value) => (None, None, value),
        Init::CopyReferences(_) | Init::CopyPrimitive(_) => (None, None, 0),
    };
    if chars.is_some_and(|units| {
        descriptor != "[C" || usize::try_from(length).ok() != Some(units.len())
    }) {
        return Err(invalid("char initializer differs from array shape"));
    }
    let parsed = super::Descriptor::parse(&format!("(){descriptor}"))?;
    let Some(super::Type::Array(dimensions, leaf)) = parsed.result else {
        return Err(invalid("array descriptor required"));
    };
    if length < 0 {
        return Err(invalid("negative array length"));
    }
    // Resolving the component does not initialize it or its superclasses.
    if let super::Type::Object(name) = leaf.as_ref() {
        super::archive::ensure_loaded(engine, name)?;
        if engine.java_methods.classes[name].definition.access_flags & 1 == 0
            && caller.is_some_and(|who| !super::classes::same_package(who, name))
        {
            return Err(invalid("inaccessible array component class"));
        }
    }
    let reference_elements = dimensions > 1 || matches!(leaf.as_ref(), super::Type::Object(_));
    let width = if reference_elements {
        8
    } else {
        match leaf.as_ref() {
            super::Type::Primitive(b'Z' | b'B') => 1,
            super::Type::Primitive(b'C' | b'S') => 2,
            super::Type::Primitive(b'I' | b'F') => 4,
            super::Type::Primitive(b'J' | b'D') => 8,
            _ => return Err(invalid("unsupported primitive component")),
        }
    };
    let size = (length as usize)
        .checked_mul(width)
        .filter(|size| *size <= MAX_BYTES)
        .ok_or_else(|| invalid("array storage exceeds resource limit"))?;
    let total = engine
        .java_arrays
        .live_bytes
        .checked_add(size)
        .filter(|total| *total <= MAX_LIVE_BYTES)
        .ok_or_else(|| invalid("live array storage exceeds resource limit"))?;
    if engine.java_arrays.values.len() >= MAX_ARRAYS {
        return Err(invalid("live array count exceeds resource limit"));
    }
    let contents = if reference_elements {
        let mut values = Vec::new();
        values
            .try_reserve_exact(length as usize)
            .map_err(|_| invalid("host array allocation failed"))?;
        if let Init::CopyReferences(source) = init {
            let Contents::References(original) = &engine.java_arrays.values[&source].contents
            else {
                return Err(invalid("copyOf requires a reference array"));
            };
            values.extend_from_slice(&original[..original.len().min(length as usize)]);
        }
        values.resize(length as usize, initial);
        Contents::References(values)
    } else {
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(size)
            .map_err(|_| invalid("host array allocation failed"))?;
        bytes.resize(size, 0);
        if let Init::CopyPrimitive(source) = init {
            bytes.copy_from_slice(primitive_bytes(engine, source)?);
        }
        if let Some(units) = chars {
            for (destination, unit) in bytes.chunks_exact_mut(2).zip(units) {
                destination.copy_from_slice(&unit.to_le_bytes());
            }
        }
        Contents::Primitive { width, bytes }
    };
    let mut owned_descriptor = String::new();
    owned_descriptor
        .try_reserve_exact(descriptor.len())
        .map_err(|_| invalid("host array descriptor allocation failed"))?;
    owned_descriptor.push_str(descriptor);
    engine
        .java_arrays
        .values
        .try_reserve(1)
        .map_err(|_| invalid("host array registry allocation failed"))?;
    let object = engine.new_object(0)?;
    engine.java_arrays.values.insert(
        object,
        Array {
            descriptor: owned_descriptor,
            contents,
        },
    );
    engine.java_arrays.live_bytes = total;
    Ok(object)
}

pub(crate) fn length(engine: &Engine, object: u64) -> Result<usize, Error> {
    engine
        .java_arrays
        .values
        .get(&object)
        .map(Array::length)
        .ok_or_else(|| invalid("reference is not a VM array"))
}
pub(super) fn descriptor(engine: &Engine, object: u64) -> Option<&str> {
    engine
        .java_arrays
        .values
        .get(&object)
        .map(|array| array.descriptor.as_str())
}
pub(super) fn byte_slice_mut(engine: &mut Engine, object: u64) -> Result<&mut [u8], Error> {
    let array = engine
        .java_arrays
        .values
        .get_mut(&object)
        .filter(|a| a.descriptor == "[B")
        .ok_or_else(|| invalid("expected byte array"))?;
    let Contents::Primitive { width: 1, bytes } = &mut array.contents else {
        return Err(invalid("invalid byte array storage"));
    };
    Ok(bytes)
}
pub(super) fn primitive_bytes(engine: &Engine, object: u64) -> Result<&[u8], Error> {
    match engine
        .java_arrays
        .values
        .get(&object)
        .map(|array| &array.contents)
    {
        Some(Contents::Primitive { bytes, .. }) => Ok(bytes),
        _ => Err(invalid("not a primitive array")),
    }
}

// ART copies exactly size * element_width bytes. Keep noncanonical boolean
// bytes and floating point bit patterns intact. Ignore odd-byte DEX padding.
pub(super) fn fill(
    engine: &mut Engine,
    object: u64,
    width: usize,
    count: usize,
    data: &[u16],
) -> Result<(), Error> {
    if object == 0 {
        return Err(invalid("fill-array-data: NullPointerException"));
    }
    let array = engine
        .java_arrays
        .values
        .get_mut(&object)
        .ok_or_else(|| invalid("fill-array-data requires a live array"))?;
    let Contents::Primitive {
        width: actual,
        bytes,
    } = &mut array.contents
    else {
        return Err(invalid(
            "fill-array-data requires a one-dimensional primitive array",
        ));
    };
    if width != *actual {
        return Err(invalid("fill-array-data component width mismatch"));
    }
    let length = width
        .checked_mul(count)
        .ok_or_else(|| invalid("fill-array-data length overflow"))?;
    if data.len() != length.div_ceil(2) {
        return Err(invalid("fill-array-data payload size mismatch"));
    }
    let destination = bytes
        .get_mut(..length)
        .ok_or_else(|| invalid("fill-array-data: ArrayIndexOutOfBoundsException"))?;
    for (pair, word) in destination.chunks_mut(2).zip(data) {
        pair.copy_from_slice(&word.to_le_bytes()[..pair.len()]);
    }
    Ok(())
}

fn indexed_array(engine: &Engine, object: u64, index: i32) -> Result<(&Array, usize), Error> {
    if object == 0 {
        return Err(invalid("null array: NullPointerException"));
    }
    let array = engine
        .java_arrays
        .values
        .get(&object)
        .ok_or_else(|| invalid("not a live array"))?;
    let index = usize::try_from(index)
        .ok()
        .filter(|i| *i < array.length())
        .ok_or_else(|| invalid("array index: ArrayIndexOutOfBoundsException"))?;
    Ok((array, index))
}

pub(super) fn get_reference(engine: &Engine, object: u64, index: i32) -> Result<u64, Error> {
    let (array, index) = indexed_array(engine, object, index)?;
    let Contents::References(values) = &array.contents else {
        return Err(invalid("aget-object requires a reference array"));
    };
    Ok(values[index])
}

fn can_store(engine: &mut Engine, value: u64, component: &str) -> Result<bool, Error> {
    if engine
        .java_instances
        .values
        .get(&value)
        .is_some_and(|instance| {
            instance.construction != super::instances::Construction::Complete
                && instance.construction
                    != super::instances::Construction::Running(engine.current_tid)
        })
    {
        return Err(invalid("array store of unconstructed object"));
    }
    super::assignability::reference(engine, value, component)
}

pub(super) fn put_reference(
    engine: &mut Engine,
    object: u64,
    index: i32,
    value: u64,
) -> Result<(), Error> {
    if !try_put_reference(engine, object, index, value)? {
        return Err(invalid("incompatible component: ArrayStoreException"));
    }
    Ok(())
}

// Only a proven component mismatch is recoverable as a JNI ArrayStoreException.
fn try_put_reference(
    engine: &mut Engine,
    object: u64,
    index: i32,
    value: u64,
) -> Result<bool, Error> {
    // Check null and bounds first. An Object[] variable may hold a more
    // specific array, so the store check must use its runtime component.
    let (array, index) = indexed_array(engine, object, index)?;
    if !matches!(array.contents, Contents::References(_)) {
        return Err(invalid("aput-object requires a reference array"));
    }
    let component = array.descriptor[1..].to_owned();
    if !can_store(engine, value, &component)? {
        return Ok(false);
    }
    let array = engine.java_arrays.values.get_mut(&object).unwrap();
    let Contents::References(values) = &mut array.contents else {
        unreachable!()
    };
    values[index] = value;
    Ok(true)
}

pub(super) fn element(engine: &Engine, id: u64, index: i32) -> Result<(&str, &[u8]), Error> {
    let (array, index) = indexed_array(engine, id, index)?;
    let Contents::Primitive { width, bytes } = &array.contents else {
        return Err(invalid("primitive load requires a primitive array"));
    };
    let offset = index * width;
    Ok((&array.descriptor, &bytes[offset..offset + width]))
}

pub(super) fn put_element(
    engine: &mut Engine,
    id: u64,
    index: i32,
    descriptor: &str,
    data: &[u8],
) -> Result<(), Error> {
    let (array, index) = indexed_array(engine, id, index)?;
    if array.descriptor != descriptor {
        return Err(invalid("primitive array store type mismatch"));
    }
    let array = engine.java_arrays.values.get_mut(&id).unwrap();
    let Contents::Primitive { width, bytes } = &mut array.contents else {
        return Err(invalid("primitive store requires a primitive array"));
    };
    if *width != data.len() {
        return Err(invalid("primitive array store width mismatch"));
    }
    let offset = index * *width;
    bytes[offset..offset + *width].copy_from_slice(data);
    Ok(())
}

pub(super) fn get_char(engine: &Engine, id: u64, index: i32) -> Result<u16, Error> {
    let ("[C", bytes) = element(engine, id, index)? else {
        return Err(invalid("char access requires char[]"));
    };
    Ok(u16::from_le_bytes(bytes.try_into().unwrap()))
}
pub(super) fn set_char(engine: &mut Engine, id: u64, index: i32, value: u16) -> Result<(), Error> {
    put_element(engine, id, index, "[C", &value.to_le_bytes())
}

pub(crate) fn new_primitive(engine: &mut Engine, slot: u32) -> Result<(), Error> {
    let component = match slot {
        175 => 'Z',
        176 => 'B',
        177 => 'C',
        178 => 'S',
        179 => 'I',
        180 => 'J',
        181 => 'F',
        182 => 'D',
        _ => return Err(Error::UnsupportedJni(slot)),
    };
    if crate::jni::pending(engine).is_some() {
        return Err(Error::JniContext(
            "JNI primitive array creation with pending exception".into(),
        ));
    }
    let length = engine.arg(0)? as u32 as i32;
    let object = allocate(engine, "", &format!("[{component}"), length)?;
    engine.set_ret(object)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn component(engine: &mut Engine, flags: u32) {
        let definition = droidvm_apk::dex::Class {
            name: "Lpkg/Component;".into(),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: flags,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![droidvm_apk::dex::Method {
                name: "<clinit>".into(),
                descriptor: "()V".into(),
                access_flags: 8,
                code: None,
            }],
        };
        engine.java_methods.classes.insert(
            "pkg/Component".into(),
            super::super::classes::RuntimeClass::new(definition).unwrap(),
        );
    }
    #[test]
    fn char_elements_preserve_unsigned_code_units_and_independent_array_contents() {
        let mut engine = Engine::new().unwrap();
        let units = [0, 0x7fff, 0x8000, 0xffff, 0xd800, 65, 0xdfff];
        let first = allocate(&mut engine, "Caller", "[C", units.len() as i32).unwrap();
        let second = allocate(&mut engine, "Caller", "[C", units.len() as i32).unwrap();
        let cursor = engine.objects.next;
        for (index, unit) in units.into_iter().enumerate() {
            assert_eq!(get_char(&engine, first, index as i32).unwrap(), 0);
            set_char(&mut engine, first, index as i32, unit).unwrap();
            assert_eq!(get_char(&engine, first, index as i32).unwrap(), unit);
            assert_eq!(get_char(&engine, second, index as i32).unwrap(), 0);
        }
        assert_eq!(engine.objects.next, cursor);
        assert_eq!(engine.java_arrays.live_bytes, units.len() * 4);
        assert_eq!(length(&engine, first).unwrap(), units.len());
        let Contents::Primitive { bytes, .. } = &engine.java_arrays.values[&first].contents else {
            panic!("primitive storage required")
        };
        let expected: Vec<_> = units.into_iter().flat_map(u16::to_le_bytes).collect();
        assert_eq!(bytes, &expected);
    }
    #[test]
    fn char_access_rejects_wrong_type_null_empty_and_bad_indices_without_mutation() {
        let mut engine = Engine::new().unwrap();
        let chars = allocate(&mut engine, "Caller", "[C", 1).unwrap();
        set_char(&mut engine, chars, 0, 0xabcd).unwrap();
        let empty = allocate(&mut engine, "Caller", "[C", 0).unwrap();
        let short = allocate(&mut engine, "Caller", "[S", 1).unwrap();
        let nested = allocate(&mut engine, "Caller", "[[C", 1).unwrap();
        let object = engine.new_object(0).unwrap();
        let cursor = engine.objects.next;
        for (reference, index) in [
            (0, 0),
            (object, 0),
            (short, 0),
            (nested, 0),
            (empty, 0),
            (chars, -1),
            (chars, 1),
            (chars, i32::MAX),
        ] {
            assert!(get_char(&engine, reference, index).is_err());
            assert!(set_char(&mut engine, reference, index, 0).is_err());
        }
        assert_eq!(get_char(&engine, chars, 0).unwrap(), 0xabcd);
        assert_eq!(engine.objects.next, cursor);
    }
    #[test]
    fn distinct_empty_array_identity_does_not_initialize_component_classes() {
        let mut engine = Engine::new().unwrap();
        component(&mut engine, 1);
        let first = allocate(&mut engine, "pkg/Caller", "[Lpkg/Component;", 0).unwrap();
        let second = allocate(&mut engine, "pkg/Caller", "[Lpkg/Component;", 0).unwrap();
        assert_ne!(first, second);
        assert_eq!(length(&engine, first).unwrap(), 0);
        assert_eq!(
            engine.java_methods.classes["pkg/Component"].state,
            super::super::classes::State::Uninitialized
        );
        assert_eq!(
            engine.java_methods.classes["java/lang/Object"].state,
            super::super::classes::State::Uninitialized
        );
        let class = super::super::object_class(&mut engine, first).unwrap();
        assert_eq!(
            class,
            super::super::object_class(&mut engine, second).unwrap()
        );
        assert_eq!(class, engine.intern_class("[Lpkg/Component;").unwrap());
        assert_eq!(engine.java_arrays.live_bytes, 0);
    }
    #[test]
    fn reference_and_multidimensional_arrays_default_to_null_inner_references() {
        let mut engine = Engine::new().unwrap();
        for descriptor in ["[Ljava/lang/Object;", "[[I", "[[[D"] {
            let object = allocate(&mut engine, "Caller", descriptor, 3).unwrap();
            let Contents::References(values) = &engine.java_arrays.values[&object].contents else {
                panic!("reference array required")
            };
            assert_eq!(values, &[0; 3]);
            assert_eq!(length(&engine, object).unwrap(), 3);
            assert_eq!(super::descriptor(&engine, object), Some(descriptor));
        }
        assert_eq!(engine.java_arrays.live_bytes, 72);
    }
    #[test]
    fn primitive_element_widths_and_jni_slots_match_android_header() {
        let record: serde_json::Value =
            serde_json::from_str(include_str!("../../tests/fixtures/android16-jni.json")).unwrap();
        assert_eq!(record["slots"][171], "GetArrayLength");
        let mut engine = Engine::new().unwrap();
        for (slot, name, descriptor, width) in [
            (175, "NewBooleanArray", "[Z", 1),
            (176, "NewByteArray", "[B", 1),
            (177, "NewCharArray", "[C", 2),
            (178, "NewShortArray", "[S", 2),
            (179, "NewIntArray", "[I", 4),
            (180, "NewLongArray", "[J", 8),
            (181, "NewFloatArray", "[F", 4),
            (182, "NewDoubleArray", "[D", 8),
        ] {
            assert_eq!(record["slots"][slot], name);
            engine.uc.reg_write(crate::RegisterARM64::X1, 3).unwrap();
            crate::jni::call(&mut engine, slot as u32).unwrap();
            let object = engine.reg(0).unwrap();
            let array = &engine.java_arrays.values[&object];
            assert_eq!(array.descriptor, descriptor);
            let Contents::Primitive {
                width: actual,
                bytes,
            } = &array.contents
            else {
                panic!("primitive array required")
            };
            assert_eq!(*actual, width);
            assert_eq!(bytes, &vec![0; 3 * width]);
            engine
                .uc
                .reg_write(crate::RegisterARM64::X1, object)
                .unwrap();
            crate::jni::call(&mut engine, 171).unwrap();
            assert_eq!(engine.reg(0).unwrap(), 3);
            crate::jni::call(&mut engine, 31).unwrap();
            assert_eq!(
                engine.reg(0).unwrap(),
                engine.intern_class(descriptor).unwrap()
            );
        }
    }
    #[test]
    fn invalid_descriptor_access_length_and_nonarray_reference_are_rejected() {
        let mut engine = Engine::new().unwrap();
        component(&mut engine, 0);
        for descriptor in [
            "I",
            "Ljava/lang/Object;",
            "[V",
            "[",
            "[Lmissing/Type;",
            "[Lpkg/Component;",
        ] {
            assert!(allocate(&mut engine, "other/Caller", descriptor, 1).is_err());
        }
        assert!(allocate(&mut engine, "Caller", "[I", -1).is_err());
        let ordinary = engine.new_object(0).unwrap();
        assert!(length(&engine, ordinary).is_err());
        assert!(length(&engine, 0).is_err());
        assert!(engine.java_arrays.values.is_empty());
    }
    #[test]
    fn failed_array_resources_do_not_publish_handles_or_advance_guest_arena() {
        let mut engine = Engine::new().unwrap();
        let cursor = engine.objects.next;
        assert!(allocate(&mut engine, "Caller", "[J", i32::MAX).is_err());
        engine.java_arrays.live_bytes = MAX_LIVE_BYTES;
        assert!(allocate(&mut engine, "Caller", "[B", 1).is_err());
        assert_eq!(engine.java_arrays.live_bytes, MAX_LIVE_BYTES);
        assert_eq!(engine.objects.next, cursor);
        assert!(engine.java_arrays.values.is_empty());
        // Empty arrays require no element storage but still have unique identities.
        let empty = allocate(&mut engine, "Caller", "[B", 0).unwrap();
        assert_eq!(length(&engine, empty).unwrap(), 0);
    }
}
