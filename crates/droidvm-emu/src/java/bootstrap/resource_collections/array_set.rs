//! Android 16 ArraySet.java:106–140,184–283,455–515. Four and eight
//! element arrays are recycled through the class's synchronized caches.
use super::{assign, Engine, Error, Value, SET};
use crate::java::instances::Construction;
use crate::java::{
    arrays,
    fields::{self, Operand},
    monitor,
};
use droidvm_apk::dex::MemberReference;

const OBJECTS: &str = "[Ljava/lang/Object;";
const OBJ: &str = "Ljava/lang/Object;";

pub(in crate::java) fn invalid() -> Error {
    Error::InvalidJavaObject("invalid ArraySet storage".into())
}

#[derive(Clone, Copy)]
pub(in crate::java) struct Storage {
    hashes: u64,
    pub(in crate::java) values: u64,
}

fn cache<R>(
    e: &mut Engine,
    capacity: i32,
    f: impl FnOnce(&mut Engine, u64, i32) -> Result<(u64, i32, R), Error>,
) -> Result<R, Error> {
    let (lock, head, size) = match capacity {
        4 => ("sBaseCacheLock", "sBaseCache", "sBaseCacheSize"),
        8 => (
            "sTwiceBaseCacheLock",
            "sTwiceBaseCache",
            "sTwiceBaseCacheSize",
        ),
        _ => return Err(invalid()),
    };
    let member = |name: &str, ty: &str| MemberReference {
        owner: "Landroid/util/ArraySet;".into(),
        name: name.into(),
        descriptor: ty.into(),
    };
    let Operand::Reference(lock) = fields::read(e, SET, &member(lock, OBJ), 2)? else {
        return Err(invalid());
    };
    monitor::synchronized(e, lock, |e| {
        let head = member(head, OBJECTS);
        let size = member(size, "I");
        let Operand::Reference(first) = fields::read(e, SET, &head, 2)? else {
            return Err(invalid());
        };
        let Operand::Word(count @ 0..=10) = fields::read(e, SET, &size, 0)? else {
            return Err(invalid());
        };
        if (first == 0) != (count == 0) {
            return Err(invalid());
        }
        let (next, n, result) = f(e, first, count as i32)?;
        if n != count as i32 {
            let method = if n < count as i32 {
                "allocArrays"
            } else {
                "freeArrays"
            };
            fields::write(e, SET, method, &head, 2, Operand::Reference(next))?;
            fields::write(e, SET, method, &size, 0, Operand::Word(n as u32))?;
        }
        Ok(result)
    })
}

impl Storage {
    pub(in crate::java) fn read(e: &Engine, set: u64) -> Result<(Self, i32), Error> {
        let obj = e
            .java_instances
            .values
            .get(&set)
            .filter(|o| o.construction == Construction::Complete && o.class == SET)
            .ok_or_else(invalid)?;
        let field =
            |name: &str, ty: &str| obj.fields.get(&(obj.class.clone(), name.into(), ty.into()));
        let (
            Some(&Value::Reference(hashes)),
            Some(&Value::Reference(values)),
            Some(&Value::Int(size)),
            Some(Value::Boolean(false)),
        ) = (
            field("mHashes", "[I"),
            field("mArray", "[Ljava/lang/Object;"),
            field("mSize", "I"),
            field("mIdentityHashCode", "Z"),
        )
        else {
            return Err(invalid());
        };
        let storage = Self { hashes, values };
        if size < 0 || size > storage.capacity(e)? {
            return Err(invalid());
        }

        Ok((storage, size))
    }

    fn capacity(self, e: &Engine) -> Result<i32, Error> {
        let capacity = arrays::length(e, self.hashes)?;
        if arrays::descriptor(e, self.hashes) != Some("[I")
            || arrays::descriptor(e, self.values) != Some(OBJECTS)
            || arrays::length(e, self.values)? != capacity
        {
            return Err(invalid());
        }
        i32::try_from(capacity).map_err(|_| invalid())
    }
    fn allocate(e: &mut Engine, len: i32) -> Result<Self, Error> {
        if matches!(len, 4 | 8) {
            let reused = cache(e, len, |e, first, count| {
                if first == 0 {
                    return Ok((0, 0, None));
                }
                let next = arrays::get_reference(e, first, 0)?;
                let hashes = arrays::get_reference(e, first, 1)?;
                let storage = Self {
                    hashes,
                    values: first,
                };
                if storage.capacity(e)? != len || (next == 0) != (count == 1) || next == first {
                    return Err(invalid());
                }
                arrays::put_reference(e, first, 0, 0)?;
                arrays::put_reference(e, first, 1, 0)?;
                Ok((next, count - 1, Some(storage)))
            })?;
            if let Some(storage) = reused {
                return Ok(storage);
            }
        }
        Ok(Self {
            hashes: arrays::allocate(e, SET, "[I", len)?,
            values: arrays::allocate(e, SET, OBJECTS, len)?,
        })
    }
    fn recycle(self, e: &mut Engine, size: i32) -> Result<(), Error> {
        if !matches!(size, 4 | 8) {
            return Ok(());
        }
        cache(e, size, |e, first, count| {
            if count == 10 {
                return Ok((first, count, ()));
            }
            arrays::put_reference(e, self.values, 0, first)?;
            arrays::put_reference(e, self.values, 1, self.hashes)?;
            for i in 2..size {
                arrays::put_reference(e, self.values, i, 0)?;
            }
            Ok((self.values, count + 1, ()))
        })
    }
    pub(in crate::java) fn hash(self, e: &Engine, i: i32) -> Result<i32, Error> {
        let (_, bytes) = arrays::element(e, self.hashes, i)?;
        Ok(i32::from_le_bytes(bytes.try_into().map_err(|_| invalid())?))
    }
    fn put(self, e: &mut Engine, i: i32, hash: i32, value: u64) -> Result<(), Error> {
        arrays::put_element(e, self.hashes, i, "[I", &hash.to_le_bytes())?;
        arrays::put_reference(e, self.values, i, value)
    }
    fn copy(self, e: &mut Engine, source: Self, i: i32, dest: i32) -> Result<(), Error> {
        let hash = source.hash(e, i)?;
        let value = arrays::get_reference(e, source.values, i)?;
        self.put(e, dest, hash, value)
    }
    pub(in crate::java) fn insert(
        self,
        e: &mut Engine,
        set: u64,
        size: i32,
        i: i32,
        hash: i32,
        value: u64,
    ) -> Result<(), Error> {
        let storage = if size == self.capacity(e)? {
            let new_size = match size {
                0..=3 => 4,
                4..=7 => 8,
                _ => size.checked_add(size / 2).ok_or_else(invalid)?,
            };
            let new = Self::allocate(e, new_size)?;
            for n in 0..size {
                new.copy(e, self, n, n)?;
            }
            self.recycle(e, size)?;
            assign(e, set, SET, "mHashes", "[I", Value::Reference(new.hashes))?;
            assign(e, set, SET, "mArray", OBJECTS, Value::Reference(new.values))?;
            new
        } else {
            self
        };
        for n in (i..size).rev() {
            storage.copy(e, storage, n, n + 1)?;
        }
        storage.put(e, i, hash, value)?;
        assign(e, set, SET, "mSize", "I", Value::Int(size + 1))
    }
}
