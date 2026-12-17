//! Android 16 DexPathList.java:672–690 and 821–826.
use super::{assign, invalid, throwable, Value};
use crate::{
    java::{assignability, bootstrap::boolean, classes, file},
    Engine, Error,
};

pub(in crate::java) const RESOURCE: &str = "dalvik/system/DexPathList$Element";
pub(in crate::java) const NATIVE: &str = "dalvik/system/DexPathList$NativeLibraryElement";
const FILE: &str = "Ljava/io/File;";

pub(super) fn initialize(
    e: &mut Engine,
    id: u64,
    owner: &str,
    arg: Option<&Value>,
) -> Result<(), Error> {
    let Some(&Value::Reference(path)) = arg else {
        return Err(invalid("missing path element argument"));
    };
    if !assignability::reference(e, path, FILE)? {
        return Err(invalid("path element requires a File"));
    }
    if owner == NATIVE {
        // This overload accepts null and does no I/O, even for an unknown path.
        assign(e, id, owner, "path", FILE, Value::Reference(path))?;
        return assign(
            e,
            id,
            owner,
            "zipDir",
            "Ljava/lang/String;",
            Value::Reference(0),
        );
    }
    resource_fields(e, id, 0, path)
}

fn resource_fields(e: &mut Engine, id: u64, dex: u64, path: u64) -> Result<(), Error> {
    let owner = RESOURCE;
    if dex == 0 && path == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, "Either dexFile or path must be non-null")?,
        });
    }
    assign(e, id, owner, "dexFile", DEX, Value::Reference(dex))?;
    assign(e, id, owner, "path", FILE, Value::Reference(path))?;
    let cached = if path == 0 {
        0
    } else {
        let is_dir = file::access::check(e, path, "isDirectory")?;
        classes::initialize_engine(e, crate::java::boxed::BOOLEAN, e.current_tid)?;
        boolean::value_of(e, is_dir)?
    };
    assign(
        e,
        id,
        owner,
        "pathIsDirectory",
        "Ljava/lang/Boolean;",
        Value::Reference(cached),
    )
}

pub(in crate::java) const ZIP_CTOR: &str = "(Ljava/io/File;Ljava/lang/String;)V";

// DexPathList.java:828–836. This constructor never probes the archive.
// A null directory is rejected only after both final fields are written.
pub(in crate::java) fn zip(
    e: &mut Engine,
    receiver: Option<u64>,
    path: u64,
    dir: u64,
) -> Result<u64, Error> {
    if !assignability::reference(e, path, FILE)?
        || !assignability::reference(e, dir, "Ljava/lang/String;")?
    {
        return Err(invalid("invalid native archive arguments"));
    }
    construct(e, receiver, NATIVE, |e, id| {
        assign(e, id, NATIVE, "path", FILE, Value::Reference(path))?;
        assign(
            e,
            id,
            NATIVE,
            "zipDir",
            "Ljava/lang/String;",
            Value::Reference(dir),
        )?;
        if dir == 0 {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_without_message(e)?,
            });
        }
        Ok(())
    })
}

const DEX: &str = "Ldalvik/system/DexFile;";
pub(in crate::java) const DEX_CTOR: &str = "(Ldalvik/system/DexFile;)V";
pub(in crate::java) const PAIR_CTOR: &str = "(Ldalvik/system/DexFile;Ljava/io/File;)V";

pub(in crate::java) fn specialized(owner: &str, sig: &str) -> bool {
    matches!(
        (owner, sig),
        (RESOURCE, DEX_CTOR | PAIR_CTOR) | (NATIVE, ZIP_CTOR)
    )
}

pub(in crate::java) fn resource(
    e: &mut Engine,
    receiver: Option<u64>,
    dex: u64,
    path: u64,
) -> Result<u64, Error> {
    if !assignability::reference(e, dex, DEX)? || !assignability::reference(e, path, FILE)? {
        return Err(invalid("invalid resource element arguments"));
    }
    construct(e, receiver, RESOURCE, |e, id| {
        resource_fields(e, id, dex, path)
    })
}

fn construct(
    e: &mut Engine,
    receiver: Option<u64>,
    owner: &str,
    body: impl FnOnce(&mut Engine, u64) -> Result<(), Error>,
) -> Result<u64, Error> {
    use super::Construction;
    let class = &e.java_methods.classes[owner];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || class.definition.parent.as_deref() != Some("Ljava/lang/Object;")
        || class.state != classes::State::Initialized
    {
        return Err(invalid("invalid path element owner"));
    }
    let parent = super::declarations()
        .iter()
        .find(|d| d.class == "java/lang/Object" && d.descriptor == "()V")
        .ok_or_else(|| invalid("missing Object constructor"))?;
    let id = match receiver {
        Some(id)
            if e.java_instances
                .values
                .get(&id)
                .is_some_and(|o| o.class == owner && o.construction == Construction::Allocated) =>
        {
            id
        }
        Some(_) => return Err(invalid("invalid path element receiver")),
        None => crate::java::instances::allocate(e, owner, &format!("L{owner};"))?,
    };
    let instance = e.java_instances.values.get_mut(&id).unwrap();
    instance.construction = Construction::Running(e.current_tid);
    instance.constructed_owners.clear();
    let result = (|| {
        super::run_owner(e, id, parent, None)?;
        body(e, id)?;
        Ok(id)
    })();
    let instance = e.java_instances.values.get_mut(&id).unwrap();
    instance.construction = match &result {
        Ok(_) => {
            instance.constructed_owners.insert(owner.into());
            Construction::Complete
        }
        Err(Error::UncaughtJavaException { .. }) => Construction::Failed,
        Err(_) => Construction::Allocated,
    };
    if result.is_err() && receiver.is_none() {
        e.java_instances.discard_unpublished(id);
    }
    result
}
