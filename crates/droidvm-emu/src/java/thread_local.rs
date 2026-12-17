//! Android 16 ThreadLocal.java:161–265, 329–393, 440–535, 623–745.
//! Plain keys and known framework suppliers. No inherited values or GC.
mod lookup;
pub(super) use lookup::with_initial;
#[cfg(test)]
mod tests;
use super::{
    arrays, assignability,
    bootstrap::charset,
    constructors::{assign, class_value::construct},
    instances::Construction,
    thread_current,
    values::Value,
};
use crate::{Engine, Error};

const THREAD: &str = "java/lang/Thread";
const LOCAL: &str = "java/lang/ThreadLocal";
const MAP: &str = "java/lang/ThreadLocal$ThreadLocalMap";
const MAP_T: &str = "Ljava/lang/ThreadLocal$ThreadLocalMap;";
const TABLE: &str = "[Ljava/lang/ThreadLocal$ThreadLocalMap$Entry;";
const ENTRY: &str = "java/lang/ThreadLocal$ThreadLocalMap$Entry";
const OBJECT: &str = "Ljava/lang/Object;";
const REF: &str = "java/lang/ref/Reference";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid ThreadLocal key or map".into())
}
fn field<'a>(
    e: &'a Engine,
    obj: u64,
    owner: &str,
    name: &str,
    ty: &str,
) -> Result<&'a Value, Error> {
    e.java_instances
        .values
        .get(&obj)
        .filter(|v| v.construction == Construction::Complete)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), ty.into())))
        .ok_or_else(invalid)
}
fn reference(e: &Engine, obj: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match field(e, obj, owner, name, ty)? {
        Value::Reference(v) => Ok(*v),
        _ => Err(invalid()),
    }
}
fn number(e: &Engine, obj: u64, owner: &str, name: &str) -> Result<i32, Error> {
    match field(e, obj, owner, name, "I")? {
        Value::Int(v) => Ok(*v),
        _ => Err(invalid()),
    }
}
fn hash(e: &Engine, key: u64) -> Result<i32, Error> {
    number(e, key, LOCAL, "threadLocalHashCode")
}
pub(super) fn initialize_key(e: &mut Engine, id: u64) -> Result<(), Error> {
    let hash = charset::next_thread_local_hash(e)?;
    assign(e, id, LOCAL, "threadLocalHashCode", "I", Value::Int(hash))
}

fn threshold(len: i32) -> i32 {
    (i64::from(len) * 2 / 3) as i32
}
struct Map {
    id: u64,
    table: u64,
    len: i32,
    size: i32,
}
impl Map {
    fn open(e: &Engine, peer: u64) -> Result<Option<Self>, Error> {
        let id = reference(e, peer, THREAD, "threadLocals", MAP_T)?;
        if id == 0 {
            return Ok(None);
        }
        let table = reference(e, id, MAP, "table", TABLE)?;
        let len = i32::try_from(arrays::length(e, table)?).map_err(|_| invalid())?;
        let size = number(e, id, MAP, "size")?;
        if arrays::descriptor(e, table) != Some(TABLE)
            || len < 16
            || len.count_ones() != 1
            || !(0..len).contains(&size)
            || number(e, id, MAP, "threshold")? != threshold(len)
        {
            return Err(invalid());
        }
        Ok(Some(Self {
            id,
            table,
            len,
            size,
        }))
    }
    fn find(&self, e: &Engine, key: u64) -> Result<(i32, u64), Error> {
        let start = hash(e, key)?;
        for n in 0..self.len {
            let slot = start.wrapping_add(n) & (self.len - 1);
            let entry = arrays::get_reference(e, self.table, slot)?;
            if entry == 0 {
                return Ok((slot, 0));
            }
            let k = reference(e, entry, REF, "referent", OBJECT)?;
            if k == key {
                return Ok((slot, entry));
            }
            if k == 0 {
                return Err(Error::JavaLinkingUnavailable(
                    "ThreadLocal GC stale entry".into(),
                ));
            }
        }
        Err(invalid())
    }
    fn publish(&self, e: &mut Engine) -> Result<(), Error> {
        assign(
            e,
            self.id,
            MAP,
            "table",
            TABLE,
            Value::Reference(self.table),
        )?;
        assign(
            e,
            self.id,
            MAP,
            "threshold",
            "I",
            Value::Int(threshold(self.len)),
        )?;
        assign(e, self.id, MAP, "size", "I", Value::Int(self.size))
    }
    fn grow(&self, e: &mut Engine, slot: i32, new_entry: u64) -> Result<(), Error> {
        let len = self
            .len
            .checked_mul(2)
            .filter(|n| *n <= i32::MAX / 2)
            .ok_or_else(invalid)?;
        let next = Self {
            id: self.id,
            len,
            size: self.size + 1,
            table: arrays::allocate(e, MAP, TABLE, len)?,
        };
        for i in 0..self.len {
            let entry = if i == slot {
                new_entry
            } else {
                arrays::get_reference(e, self.table, i)?
            };
            if entry != 0 {
                let key = reference(e, entry, REF, "referent", OBJECT)?;
                let (index, _) = next.find(e, key)?;
                arrays::put_reference(e, next.table, index, entry)?;
            }
        }
        next.publish(e)
    }
    fn insert(&mut self, e: &mut Engine, slot: i32, key: u64, value: u64) -> Result<(), Error> {
        let entry = new_entry(e, key, value)?;
        if self.size + 1 >= number(e, self.id, MAP, "threshold")? {
            return self.grow(e, slot, entry);
        }
        arrays::put_reference(e, self.table, slot, entry)?;
        self.size += 1;
        assign(e, self.id, MAP, "size", "I", Value::Int(self.size))
    }
    fn remove(&self, e: &mut Engine, slot: i32, entry: u64) -> Result<(), Error> {
        // Validate the entire following probe run before clearing any references.
        let mut run = Vec::new();
        for offset in 1..self.len {
            let i = (slot + offset) & (self.len - 1);
            let current = arrays::get_reference(e, self.table, i)?;
            if current == 0 {
                break;
            }
            let key = reference(e, current, REF, "referent", OBJECT)?;
            hash(e, key)?;
            run.push((i, current, key));
        }
        if run.len() >= self.size as usize {
            return Err(invalid());
        }
        assign(e, entry, REF, "referent", OBJECT, Value::Reference(0))?;
        assign(e, entry, ENTRY, "value", OBJECT, Value::Reference(0))?;
        arrays::put_reference(e, self.table, slot, 0)?;
        for (i, obj, key) in run {
            arrays::put_reference(e, self.table, i, 0)?;
            let (dest, _) = self.find(e, key)?;
            arrays::put_reference(e, self.table, dest, obj)?;
        }
        assign(e, self.id, MAP, "size", "I", Value::Int(self.size - 1))
    }
}

#[derive(Clone, Copy)]
enum Action {
    Get,
    Set(u64),
    Remove,
}
impl Engine {
    /// Allocate a plain key using the same sequence as framework-created keys.
    pub fn new_thread_local(&mut self) -> Result<u64, Error> {
        super::bootstrap::new_default(self, LOCAL, "Ljava/lang/ThreadLocal;")
    }
    /// A first get installs the initial binding, null for plain keys.
    pub fn thread_local_get(&mut self, key: u64) -> Result<u64, Error> {
        self.local_action(key, Action::Get)
    }
    pub fn thread_local_set(&mut self, key: u64, value: u64) -> Result<(), Error> {
        if !assignability::reference(self, value, OBJECT)? {
            return Err(invalid());
        }
        self.local_action(key, Action::Set(value)).map(|_| ())
    }
    pub fn thread_local_remove(&mut self, key: u64) -> Result<(), Error> {
        self.local_action(key, Action::Remove).map(|_| ())
    }
    fn local_action(&mut self, key: u64, action: Action) -> Result<u64, Error> {
        let lookup = lookup::classify(self, key)?;
        let code = hash(self, key)?;
        let peer = thread_current::current(self)?;
        let initial = |e: &mut Engine| match action {
            Action::Get => match lookup {
                lookup::Initial::Plain => Ok(0),
                lookup::Initial::Stack => lookup::create(e),
                lookup::Initial::WorkSource => super::bootstrap::work_source::initial(e),
                lookup::Initial::Session(db) => super::bootstrap::sqlite_session::create(e, db),
                lookup::Initial::Choreographer => {
                    super::bootstrap::choreographer::initial_value(e, key)
                }
                lookup::Initial::ReadHold => {
                    super::bootstrap::read_write_lock::new_counter(e, peer)
                }
            },
            Action::Set(v) => Ok(v),
            Action::Remove => Ok(0),
        };
        if let Some(mut map) = Map::open(self, peer)? {
            let (slot, entry) = map.find(self, key)?;
            if entry != 0 {
                match action {
                    Action::Get => return reference(self, entry, ENTRY, "value", OBJECT),
                    Action::Set(v) => {
                        assign(self, entry, ENTRY, "value", OBJECT, Value::Reference(v))?;
                    }
                    Action::Remove => map.remove(self, slot, entry)?,
                }
            } else if !matches!(action, Action::Remove) {
                let value = initial(self)?;
                map.insert(self, slot, key, value)?;
                return Ok(value);
            }
        } else if !matches!(action, Action::Remove) {
            let value = initial(self)?;
            let id = construct(self, &[MAP], |e, id, _| {
                let map = Map {
                    id,
                    len: 16,
                    size: 1,
                    table: arrays::allocate(e, MAP, TABLE, 16)?,
                };
                map.publish(e)?;
                // The map is still constructing, so install the first entry directly.
                let entry = new_entry(e, key, value)?;
                arrays::put_reference(e, map.table, code & 15, entry)
            })?;
            assign(
                self,
                peer,
                THREAD,
                "threadLocals",
                MAP_T,
                Value::Reference(id),
            )?;
            return Ok(value);
        }
        Ok(0)
    }
}

fn new_entry(e: &mut Engine, key: u64, value: u64) -> Result<u64, Error> {
    construct(
        e,
        &[REF, "java/lang/ref/WeakReference", ENTRY],
        |e, obj, owner| match owner {
            REF => assign(e, obj, REF, "referent", OBJECT, Value::Reference(key)),
            ENTRY => assign(e, obj, ENTRY, "value", OBJECT, Value::Reference(value)),
            _ => Ok(()),
        },
    )
}
