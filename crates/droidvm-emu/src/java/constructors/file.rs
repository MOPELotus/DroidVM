//! Constructor effects for Android 16 `UnixFileSystem` and its two caches.
use super::{assign, declarations, invalid, run_owner, Construction, Value};
use crate::{
    java::{classes::State, instances},
    Engine, Error,
};

const UNIX: &str = "java/io/UnixFileSystem";
const CACHE: &str = "java/io/ExpiringCache";
const MAP: &str = "java/io/ExpiringCache$1";

fn construct(
    e: &mut Engine,
    owner: &str,
    parent: &str,
    body: impl FnOnce(&mut Engine, u64) -> Result<(), Error>,
) -> Result<u64, Error> {
    let receiver = instances::allocate(e, owner, &format!("L{owner};"))?;
    let class = &e.java_methods.classes[owner];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || class.definition.parent.as_deref() != Some(format!("L{parent};").as_str())
        || e.java_methods.classes[parent].state != State::Initialized
    {
        return Err(invalid("invalid file constructor hierarchy"));
    }
    let declaration = declarations()
        .iter()
        .find(|d| d.class == parent && d.descriptor == "()V")
        .ok_or_else(|| invalid("missing file parent constructor"))?;
    e.java_instances
        .values
        .get_mut(&receiver)
        .unwrap()
        .construction = Construction::Running(e.current_tid);
    let result = run_owner(e, receiver, declaration, None).and_then(|()| body(e, receiver));
    if let Err(error) = result {
        e.java_instances.discard_unpublished(receiver);
        return Err(error);
    }
    let instance = e.java_instances.values.get_mut(&receiver).unwrap();
    instance.constructed_owners.insert(owner.into());
    instance.construction = Construction::Complete;
    Ok(receiver)
}

fn cache(e: &mut Engine) -> Result<u64, Error> {
    construct(e, CACHE, "java/lang/Object", |e, id| {
        assign(e, id, CACHE, "queryOverflow", "I", Value::Int(300))?;
        assign(e, id, CACHE, "MAX_ENTRIES", "I", Value::Int(200))?;
        assign(
            e,
            id,
            CACHE,
            "millisUntilExpiration",
            "J",
            Value::Long(30000),
        )?;
        let map = construct(e, MAP, "java/util/LinkedHashMap", |e, map| {
            assign(
                e,
                map,
                MAP,
                "this$0",
                "Ljava/io/ExpiringCache;",
                Value::Reference(id),
            )
        })?;
        assign(
            e,
            id,
            CACHE,
            "map",
            "Ljava/util/Map;",
            Value::Reference(map),
        )
    })
}

pub(in crate::java) fn unix(e: &mut Engine, home: u64, dir: u64) -> Result<u64, Error> {
    construct(e, UNIX, "java/io/FileSystem", |e, id| {
        for field in ["cache", "javaHomePrefixCache"] {
            let value = cache(e)?;
            assign(
                e,
                id,
                UNIX,
                field,
                "Ljava/io/ExpiringCache;",
                Value::Reference(value),
            )?;
        }
        for (field, value) in [("slash", b'/'), ("colon", b':')] {
            assign(e, id, UNIX, field, "C", Value::Char(u16::from(value)))?;
        }
        for (field, value) in [("javaHome", home), ("userDir", dir)] {
            assign(
                e,
                id,
                UNIX,
                field,
                "Ljava/lang/String;",
                Value::Reference(value),
            )?;
        }
        Ok(())
    })
}
