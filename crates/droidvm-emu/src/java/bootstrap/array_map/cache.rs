//! Android 16 ArrayMap.java:218–320. The first two entries in a cached
//! Object[] are the next cache node and its int[] backing, respectively.
use super::{
    arrays, monitor, reference, store, Engine, Error, Operand, Value, MAP, OBJECT, OBJECTS,
};

const LIMIT: i32 = 10;

#[derive(Clone, Copy)]
struct Cache {
    lock: &'static str,
    head: &'static str,
    count: &'static str,
    capacity: i32,
}

fn corrupt() -> Error {
    Error::JavaLinkingUnavailable("corrupt ArrayMap cache requires Slog.wtf".into())
}

impl Cache {
    fn for_size(capacity: i32) -> Option<Self> {
        let (lock, head, count) = match capacity {
            4 => ("sBaseCacheLock", "mBaseCache", "mBaseCacheSize"),
            8 => (
                "sTwiceBaseCacheLock",
                "mTwiceBaseCache",
                "mTwiceBaseCacheSize",
            ),
            _ => return None,
        };
        Some(Self {
            lock,
            head,
            count,
            capacity,
        })
    }

    fn read(self, e: &Engine) -> Result<(u64, i32), Error> {
        let fields = &e.java_methods.classes[MAP].fields;
        let (Some(&Value::Reference(head)), Some(&Value::Int(count))) = (
            fields.get(&(self.head.into(), OBJECTS.into())),
            fields.get(&(self.count.into(), "I".into())),
        ) else {
            return Err(corrupt());
        };
        if !(0..=LIMIT).contains(&count) || (head == 0) != (count == 0) {
            return Err(corrupt());
        }
        if head != 0
            && (arrays::descriptor(e, head) != Some(OBJECTS)
                || arrays::length(e, head)? != self.capacity as usize * 2)
        {
            return Err(corrupt());
        }
        Ok((head, count))
    }

    fn publish(self, e: &mut Engine, head: u64, count: i32) -> Result<(), Error> {
        store(e, MAP, self.head, OBJECTS, Operand::Reference(head))?;
        store(e, MAP, self.count, "I", Operand::Word(count as u32))
    }
}

pub(super) fn take(e: &mut Engine, capacity: i32) -> Result<Option<(u64, u64)>, Error> {
    let Some(cache) = Cache::for_size(capacity) else {
        return Ok(None);
    };
    let lock = reference(e, MAP, cache.lock, OBJECT)?;
    monitor::synchronized(e, lock, |e| {
        let (head, count) = cache.read(e)?;
        if head == 0 {
            return Ok(None);
        }
        let next = arrays::get_reference(e, head, 0)?;
        let hashes = arrays::get_reference(e, head, 1)?;
        if arrays::descriptor(e, hashes) != Some("[I")
            || arrays::length(e, hashes)? != capacity as usize
            || next == head
            || (next == 0) != (count == 1)
            || (next != 0 && arrays::descriptor(e, next) != Some(OBJECTS))
        {
            return Err(corrupt());
        }
        arrays::put_reference(e, head, 0, 0)?;
        arrays::put_reference(e, head, 1, 0)?;
        cache.publish(e, next, count - 1)?;
        Ok(Some((hashes, head)))
    })
}

// Growth only recycles full arrays. Clear all old user references first.
pub(super) fn recycle_full(
    e: &mut Engine,
    capacity: i32,
    hashes: u64,
    entries: u64,
) -> Result<(), Error> {
    let Some(cache) = Cache::for_size(capacity) else {
        return Ok(());
    };
    let lock = reference(e, MAP, cache.lock, OBJECT)?;
    monitor::synchronized(e, lock, |e| {
        let (head, count) = cache.read(e)?;
        if count == LIMIT {
            return Ok(());
        }
        if entries == head {
            return Err(corrupt());
        }
        arrays::put_reference(e, entries, 0, head)?;
        arrays::put_reference(e, entries, 1, hashes)?;
        for i in (2..(capacity * 2)).rev() {
            arrays::put_reference(e, entries, i, 0)?;
        }
        cache.publish(e, entries, count + 1)
    })
}
