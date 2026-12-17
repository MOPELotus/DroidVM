//! Android 16 Pools.java:81–182. One-argument `SynchronizedPool` constructor.
use super::new_default;
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct},
    monitor,
    values::Value,
};
use crate::{Engine, Error};

const SIMPLE: &str = "android/util/Pools$SimplePool";
const SYNC: &str = "android/util/Pools$SynchronizedPool";
const OBJ: &str = "Ljava/lang/Object;";
const ARRAY: &str = "[Ljava/lang/Object;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid synchronized pool".into())
}

fn locked<T>(
    e: &mut Engine,
    id: u64,
    body: impl FnOnce(&mut Engine, u64, i32) -> Result<T, Error>,
) -> Result<T, Error> {
    let pool = e
        .java_instances
        .values
        .get(&id)
        .filter(|o| o.class == SYNC)
        .ok_or_else(invalid)?;
    let Some(&Value::Reference(lock)) = pool.fields.get(&(SYNC.into(), "mLock".into(), OBJ.into()))
    else {
        return Err(invalid());
    };
    monitor::synchronized(e, lock, |e| {
        let fields = &e.java_instances.values[&id].fields;
        let (Some(&Value::Reference(array)), Some(&Value::Int(size))) = (
            fields.get(&(SIMPLE.into(), "mPool".into(), ARRAY.into())),
            fields.get(&(SIMPLE.into(), "mPoolSize".into(), "I".into())),
        ) else {
            return Err(invalid());
        };
        if size < 0 || size as usize > arrays::length(e, array)? {
            return Err(invalid());
        }
        body(e, array, size)
    })
}

impl Engine {
    /// Construct a synchronized Android pool with its own monitor.
    pub fn new_synchronized_pool(&mut self, capacity: i32) -> Result<u64, Error> {
        if capacity <= 0 {
            return Err(invalid());
        }
        let lock = new_default(self, SYNC, OBJ)?;
        construct(self, &[SIMPLE, SYNC], |e, id, owner| {
            if owner == SIMPLE {
                let array = arrays::allocate(e, SIMPLE, ARRAY, capacity)?;
                assign(e, id, SIMPLE, "mPool", ARRAY, Value::Reference(array))
            } else {
                assign(e, id, SYNC, "mLock", OBJ, Value::Reference(lock))
            }
        })
    }
    /// Acquire the most recently released reference, or null if empty.
    pub fn pool_acquire(&mut self, id: u64) -> Result<u64, Error> {
        locked(self, id, |e, array, size| {
            if size == 0 {
                return Ok(0);
            }
            let item = arrays::get_reference(e, array, size - 1)?;
            arrays::put_reference(e, array, size - 1, 0)?;
            assign(e, id, SIMPLE, "mPoolSize", "I", Value::Int(size - 1))?;
            Ok(item)
        })
    }
    /// Check for duplicate references before rejecting a full pool.
    pub fn pool_release(&mut self, id: u64, item: u64) -> Result<bool, Error> {
        locked(self, id, |e, array, size| {
            for i in 0..size {
                if arrays::get_reference(e, array, i)? == item {
                    return Err(Error::InvalidJavaObject("Already in the pool!".into()));
                }
            }
            if size as usize == arrays::length(e, array)? {
                return Ok(false);
            }
            arrays::put_reference(e, array, size, item)?;
            assign(e, id, SIMPLE, "mPoolSize", "I", Value::Int(size + 1))?;
            Ok(true)
        })
    }
}

#[test]
fn pools_use_reference_identity_and_clear_released_slots() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    assert!(e.new_synchronized_pool(0).is_err());
    let pool = e.new_synchronized_pool(2).unwrap();
    let a = e.new_string("same").unwrap();
    let b = e.new_string("same").unwrap();
    assert_eq!(e.pool_acquire(pool).unwrap(), 0);
    assert!(e.pool_release(pool, a).unwrap());
    assert!(e.pool_release(pool, b).unwrap());
    assert!(!e.pool_release(pool, 0).unwrap());
    assert!(e.pool_release(pool, a).is_err());
    let fields = &e.java_instances.values[&pool].fields;
    let Value::Reference(lock) = fields[&(SYNC.into(), "mLock".into(), OBJ.into())] else {
        panic!()
    };
    let Value::Reference(array) = fields[&(SIMPLE.into(), "mPool".into(), ARRAY.into())] else {
        panic!()
    };
    assert!(monitor::unlocked(&e, lock).unwrap());
    assert_eq!(e.pool_acquire(pool).unwrap(), b);
    assert_eq!(arrays::get_reference(&e, array, 1).unwrap(), 0);
    assert_eq!(e.pool_acquire(pool).unwrap(), a);
    assert!(e.pool_release(pool, 0).unwrap());
    assert!(e.pool_release(pool, 0).is_err());
    assert_eq!(e.pool_acquire(pool).unwrap(), 0);
    assert!(e.pool_release(pool, 0).unwrap());
    assert!(monitor::unlocked(&e, lock).unwrap());
}
