//! ResourcesImpl.java:985–991,1619–1641. Only the known framework supplier
//! can initialize a stack. Other supplied keys still require Java dispatch.
use super::{
    arrays, assign, construct, invalid, number, reference, Construction, Engine, Error, Value,
    LOCAL,
};
const STACK: &str = "android/content/res/ResourcesImpl$LookupStack";
const SUPPLIER: &str = "android/content/res/ResourcesImpl$$VmLookupSupplier";
const SUPPLIED: &str = "java/lang/ThreadLocal$SuppliedThreadLocal";
const TYPE: &str = "Ljava/util/function/Supplier;";

pub(super) enum Initial {
    Plain,
    Stack,
    WorkSource,
    Session(u64),
    ReadHold,
    Choreographer,
}
pub(super) fn classify(e: &Engine, key: u64) -> Result<Initial, Error> {
    let class = |id| {
        e.java_instances
            .values
            .get(&id)
            .filter(|v| v.construction == Construction::Complete)
            .map(|v| v.class.as_str())
    };
    match class(key) {
        Some(LOCAL) => Ok(Initial::Plain),
        Some(
            crate::java::bootstrap::choreographer::APP_KEY
            | crate::java::bootstrap::choreographer::SF_KEY,
        ) => Ok(Initial::Choreographer),
        Some(crate::java::bootstrap::read_write_lock::KEY) => Ok(Initial::ReadHold),
        Some(SUPPLIED) => {
            let supplier = reference(e, key, SUPPLIED, "supplier", TYPE)?;
            match class(supplier) {
                Some(SUPPLIER) => return Ok(Initial::Stack),
                Some(crate::java::bootstrap::work_source::SUPPLIER) => {
                    return Ok(Initial::WorkSource)
                }
                _ => {}
            }
            let owner = "android/database/sqlite/SQLiteDatabase$$VmSessionSupplier";
            if class(supplier) != Some(owner) {
                return Err(invalid());
            }
            let database = reference(
                e,
                supplier,
                owner,
                "database",
                "Landroid/database/sqlite/SQLiteDatabase;",
            )?;
            Ok(Initial::Session(database))
        }
        _ => Err(invalid()),
    }
}

pub(super) fn create(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[STACK], |e, id, _| {
        let ids = arrays::allocate(e, STACK, "[I", 4)?;
        assign(e, id, STACK, "mIds", "[I", Value::Reference(ids))
    })
}

// ThreadLocal.java:87–107,142–150,295–305. The superclass allocates a
// hash before requireNonNull. The supplier runs only on an unbound get.
pub(in crate::java) fn with_initial(e: &mut Engine, supplier: u64) -> Result<u64, Error> {
    if !crate::java::assignability::reference(e, supplier, TYPE)? {
        return Err(invalid());
    }
    construct(e, &[LOCAL, SUPPLIED], |e, id, owner| {
        if owner == LOCAL {
            return super::initialize_key(e, id);
        }
        if supplier == 0 {
            return Err(Error::UncaughtJavaException {
                object: crate::java::constructors::throwable::throw_null(e)?,
            });
        }
        assign(
            e,
            id,
            SUPPLIED,
            "supplier",
            TYPE,
            Value::Reference(supplier),
        )
    })
}

impl Engine {
    pub fn new_resource_lookup_local(&mut self) -> Result<u64, Error> {
        let supplier = construct(self, &[SUPPLIER], |_, _, _| Ok(()))?;
        with_initial(self, supplier)
    }

    /// Run one synchronous drawable lookup and unwind its ID on either Result path.
    pub fn with_drawable_lookup<T>(
        &mut self,
        key: u64,
        id: i32,
        body: impl FnOnce(&mut Engine) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if !matches!(classify(self, key)?, Initial::Stack) {
            return Err(invalid());
        }
        let stack = self.thread_local_get(key)?;
        let size = number(self, stack, STACK, "mSize")?;
        let mut ids = reference(self, stack, STACK, "mIds", "[I")?;
        let capacity = i32::try_from(arrays::length(self, ids)?).map_err(|_| invalid())?;
        if !(0..=capacity).contains(&size) {
            return Err(invalid());
        }
        for i in 0..size {
            if arrays::element(self, ids, i)?.1 == id.to_le_bytes() {
                return Err(Error::InvalidJavaObject(
                    "Recursive reference in drawable".into(),
                ));
            }
        }
        if size == capacity {
            let next = if size <= 4 {
                8
            } else {
                size.checked_mul(2).ok_or_else(invalid)?
            };
            let grown = arrays::allocate(self, STACK, "[I", next)?;
            for i in 0..size {
                let bytes: [u8; 4] = arrays::element(self, ids, i)?
                    .1
                    .try_into()
                    .map_err(|_| invalid())?;
                arrays::put_element(self, grown, i, "[I", &bytes)?;
            }
            assign(self, stack, STACK, "mIds", "[I", Value::Reference(grown))?;
            ids = grown;
        }
        arrays::put_element(self, ids, size, "[I", &id.to_le_bytes())?;
        assign(self, stack, STACK, "mSize", "I", Value::Int(size + 1))?;
        let result = body(self);
        assign(self, stack, STACK, "mSize", "I", Value::Int(size))?;
        result
    }
}

#[test]
fn nested_ids_grow_unwind_and_reset() {
    fn nested(e: &mut Engine, key: u64, n: i32) -> Result<(), Error> {
        e.with_drawable_lookup(key, n, |e| {
            if n < 9 {
                nested(e, key, n + 1)
            } else {
                assert!(e.with_drawable_lookup(key, 1, |_| Ok(())).is_err());
                Err(Error::InvalidJavaObject("fixture".into()))
            }
        })
    }
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let key = e.new_resource_lookup_local().unwrap();
    let first = e.thread_local_get(key).unwrap();
    assert!(matches!(nested(&mut e,key,1),Err(Error::InvalidJavaObject(s)) if s=="fixture"));
    assert_eq!(number(&e, first, STACK, "mSize").unwrap(), 0);
    let ids = reference(&e, first, STACK, "mIds", "[I").unwrap();
    assert_eq!(arrays::length(&e, ids).unwrap(), 16);
    e.with_drawable_lookup(key, 1, |_| Ok(())).unwrap();
    e.thread_local_set(key, 0).unwrap();
    assert_eq!(e.thread_local_get(key).unwrap(), 0);
    e.thread_local_remove(key).unwrap();
    let fresh = e.thread_local_get(key).unwrap();
    assert_ne!(fresh, first);
    assert_ne!(fresh, 0);
}

#[test]
fn null_supplier_throws_after_consuming_the_superclass_hash() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let before = e.new_thread_local().unwrap();
    let Err(Error::UncaughtJavaException { object }) = with_initial(&mut e, 0) else {
        panic!()
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    assert!(with_initial(&mut e, before).is_err());
    let after = e.new_thread_local().unwrap();
    assert_eq!(
        super::hash(&e, after).unwrap(),
        super::hash(&e, before)
            .unwrap()
            .wrapping_add(0x61c8_8647_i32.wrapping_mul(2))
    );
}
