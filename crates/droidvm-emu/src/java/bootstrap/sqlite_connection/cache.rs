//! SQLiteConnection.java:195–196,1539–1549. A new cache starts with
//! both sequence numbers at zero and an access-ordered `LruCache` map.
use crate::java::{
    constructors::{assign, class_value::construct, lru_cache},
    values::Value,
};
use crate::{Engine, Error};

pub(super) const CACHE: &str = "android/database/sqlite/SQLiteConnection$PreparedStatementCache";
const OUTER: &str = "Landroid/database/sqlite/SQLiteConnection;";

pub(super) fn new(e: &mut Engine, connection: u64, size: i32) -> Result<u64, Error> {
    construct(e, &[lru_cache::OWNER, CACHE], |e, id, owner| {
        // The synthetic outer reference is stored before super(size).
        if owner == lru_cache::OWNER {
            assign(e, id, CACHE, "this$0", OUTER, Value::Reference(connection))?;
            return lru_cache::initialize(e, id, Some(&Value::Int(size)));
        }
        for name in ["mDatabaseSeqNum", "mLastSeqNum"] {
            assign(e, id, CACHE, name, "J", Value::Long(0))?;
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::instances;

    #[test]
    fn cache_captures_its_own_connection_and_runs_the_lru_constructor() {
        let mut e = Engine::new().unwrap();
        let connection = instances::allocate(&mut e, super::super::OWNER, OUTER).unwrap();
        let id = new(&mut e, connection, 25).unwrap();
        let obj = &e.java_instances.values[&id];
        let get = |owner: &str, name: &str, ty: &str| {
            obj.fields[&(owner.into(), name.into(), ty.into())].clone()
        };
        assert_eq!(get(CACHE, "this$0", OUTER), Value::Reference(connection));
        for name in ["mDatabaseSeqNum", "mLastSeqNum"] {
            assert_eq!(get(CACHE, name, "J"), Value::Long(0));
        }
        assert!(obj.constructed_owners.contains(lru_cache::OWNER));
        assert_eq!(get(lru_cache::OWNER, "maxSize", "I"), Value::Int(25));
        assert!(matches!(
            new(&mut e, connection, 0),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
}
