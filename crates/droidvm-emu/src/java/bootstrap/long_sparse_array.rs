//! Android 16 LongSparseArray.java:59–90, ART array.h:39,83–88,
//! array-alloc-inl.h:84–105 and heap-inl.h:115–128. Small TLAB allocations.
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct},
    values::Value,
};
use crate::{Engine, Error};
const OWNER: &str = "android/util/LongSparseArray";
#[cfg(test)]
const OBJ: &str = "Ljava/lang/Object;";
const OBJECTS: &str = "[Ljava/lang/Object;";

// ART runtime_globals.h:122–123,173. Heap references are 4 bytes on
// ARM64. The data offset is separately aligned to the component width.
fn capacity(minimum: usize, width: usize) -> usize {
    let header = 12_usize.next_multiple_of(width);
    let usable = (header + width * minimum).next_multiple_of(8);
    (usable - header) / width
}

impl Engine {
    /// Default constructor for a small TLAB-backed Android long sparse array.
    pub fn new_tlab_long_sparse_array(&mut self) -> Result<u64, Error> {
        construct(self, &[OWNER], |e, id, c| {
            for (key, ty, width) in [("mKeys", "[J", 8), ("mValues", OBJECTS, 4)] {
                let array = arrays::allocate(e, c, ty, capacity(10, width) as i32)?;
                assign(e, id, c, key, ty, Value::Reference(array))?;
            }
            Ok(())
        })
    }
}

#[test]
fn unpadded_default_arrays_have_separate_capacities_and_storage() {
    let mut e = Engine::new().unwrap();
    let a = e.new_tlab_long_sparse_array().unwrap();
    let b = e.new_tlab_long_sparse_array().unwrap();
    let read = |id, key: &str, ty: &str| {
        e.java_instances.values[&id].fields[&(OWNER.into(), key.into(), ty.into())].clone()
    };
    for (key, ty, expected) in [("mKeys", "[J", 10), ("mValues", OBJECTS, 11)] {
        let Value::Reference(array) = read(a, key, ty) else {
            panic!()
        };
        assert_eq!(arrays::length(&e, array).unwrap(), expected);
        assert_ne!(read(a, key, ty), read(b, key, ty));
    }
    assert_eq!(read(a, "mSize", "I"), Value::Int(0));
    assert_eq!(read(a, "mGarbage", "Z"), Value::Boolean(false));
    assert_ne!(
        e.java_methods.classes[OWNER].fields[&("DELETED".into(), OBJ.into())],
        Value::Reference(0)
    );
}
