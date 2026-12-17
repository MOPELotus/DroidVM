//! Android 16 SQLiteOpenHelper.java:59–77,92–118,163–195,277–280.
//! Construction is lazy. Opening is requested separately.
pub(in crate::java) mod open;
mod permissions;
use super::{class_value::store, new_default};
use crate::java::{
    assignability,
    bytecode::Register,
    classes::State,
    constructors::{self, assign, class_value::construct, throwable},
    fields::Operand,
    map_lookup,
    values::Value,
    Key,
};
use crate::{Engine, Error};
pub(in crate::java) use permissions::set_file_permissions_for_db;

pub(in crate::java) const OWNER: &str = "android/database/sqlite/SQLiteOpenHelper";
const BUILDER: &str = "android/database/sqlite/SQLiteDatabase$OpenParams$Builder";
const PARAMS: &str = "Landroid/database/sqlite/SQLiteDatabase$OpenParams$Builder;";
const FACTORY: &str = "Landroid/database/sqlite/SQLiteDatabase$CursorFactory;";
const MAP: &str = "Ljava/util/concurrent/ConcurrentHashMap;";
const CONTEXT: &str = "Landroid/content/Context;";
const STRING: &str = "Ljava/lang/String;";
const OBJECT: &str = "Ljava/lang/Object;";
pub(in crate::java) const CTOR: &str = "(Landroid/content/Context;Ljava/lang/String;Landroid/database/sqlite/SQLiteDatabase$CursorFactory;I)V";

impl Engine {
    /// Set the guest's `android.database.sqlite.concurrent_open_helper` flag.
    pub fn configure_concurrent_open_helper(&mut self, enabled: bool) -> Result<(), Error> {
        if self.java_methods.concurrent_open_helper.is_some()
            || self.java_methods.classes[OWNER].state != State::Uninitialized
        {
            return Err(Error::DeviceProfile(
                "SQLite helper flag already bound or class in use".into(),
            ));
        }
        self.java_methods.concurrent_open_helper = Some(enabled);
        Ok(())
    }
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid SQLiteOpenHelper constructor".into())
}

pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    if owner != OWNER {
        return Err(Error::JavaClassInitializationUnavailable(owner.into()));
    }
    let tag = e.new_string(owner.rsplit('/').next().unwrap())?;
    store(e, OWNER, "TAG", STRING, Operand::Reference(tag))?;
    let map = new_default(e, OWNER, MAP)?;
    store(e, OWNER, "sDbLock", MAP, Operand::Reference(map))
}

fn reference(reg: Register) -> Result<u64, Error> {
    match reg {
        Register::Word(0) => Ok(0),
        Register::Reference(id) => Ok(id),
        _ => Err(invalid()),
    }
}

// SQLiteOpenHelper.java:184–190. The get/create/insert sequence runs in a
// single guest instruction with no callback or scheduler handoff.
fn lock(e: &mut Engine, name: u64) -> Result<u64, Error> {
    let concurrent = e
        .java_methods
        .concurrent_open_helper
        .ok_or_else(|| Error::DeviceProfile("missing concurrent_open_helper flag".into()))?;
    if !concurrent || name == 0 {
        return new_default(e, OWNER, OBJECT);
    }
    let Value::Reference(map) =
        e.java_methods.classes[OWNER].fields[&("sDbLock".into(), MAP.into())]
    else {
        return Err(invalid());
    };
    let old = map_lookup::get(e, map, name)?;
    if old != 0 {
        return Ok(old);
    }
    let lock = new_default(e, OWNER, OBJECT)?;
    map_lookup::put(e, map, name, lock)?;
    Ok(lock)
}

pub(in crate::java) fn invoke(e: &mut Engine, id: u64, args: &[Register]) -> Result<(), Error> {
    let [context, name, factory, Register::Word(version)] = *args else {
        return Err(invalid());
    };
    let (context, name, factory, version) = (
        reference(context)?,
        reference(name)?,
        reference(factory)?,
        version as i32,
    );
    let key = Key {
        class: OWNER.into(),
        name: "<init>".into(),
        descriptor: CTOR.into(),
        is_static: false,
    };
    if !constructors::declared(e, &key)?
        || e.java_methods.classes[OWNER].state != State::Initialized
        || !assignability::reference(e, id, "Landroid/database/sqlite/SQLiteOpenHelper;")?
        || !assignability::reference(e, context, CONTEXT)?
        || !assignability::reference(e, factory, FACTORY)?
        || (name != 0 && !crate::strings::is_string(e, name))
    {
        return Err(invalid());
    }
    // SQLiteDatabase.java:3092–3104. The public constructor creates this
    // builder before delegating to the version check.
    let builder = construct(e, &[BUILDER], |e, obj, owner| {
        for field in ["mLookasideSlotSize", "mLookasideSlotCount"] {
            assign(e, obj, owner, field, "I", Value::Int(-1))?;
        }
        assign(
            e,
            obj,
            owner,
            "mIdleConnectionTimeout",
            "J",
            Value::Long(-1),
        )
    })?;
    constructors::invoke_super(e, id, "java/lang/Object", "()V", None)?;
    if version < 1 {
        return Err(Error::UncaughtJavaException {
            object: throwable::construct(
                e,
                "java/lang/IllegalArgumentException",
                throwable::Message::Text(&format!("Version must be >= 1, was {version}")),
            )?,
        });
    }
    for (field, ty, value) in [
        ("mContext", CONTEXT, Value::Reference(context)),
        ("mName", STRING, Value::Reference(name)),
        ("mNewVersion", "I", Value::Int(version)),
        ("mMinimumSupportedVersion", "I", Value::Int(0)),
        ("mOpenParamsBuilder", PARAMS, Value::Reference(builder)),
    ] {
        assign(e, id, OWNER, field, ty, value)?;
    }
    // SQLiteDatabase.java:286,3175–3178,3213–3226. The fresh builder
    // starts with no flags, and this overload has no error handler.
    assign(
        e,
        builder,
        BUILDER,
        "mOpenFlags",
        "I",
        Value::Int(0x1000_0000),
    )?;
    let lock = lock(e, name)?;
    assign(e, id, OWNER, "mLock", OBJECT, Value::Reference(lock))?;
    assign(
        e,
        builder,
        BUILDER,
        "mCursorFactory",
        FACTORY,
        Value::Reference(factory),
    )?;
    e.java_instances
        .values
        .get_mut(&id)
        .unwrap()
        .constructed_owners
        .insert(OWNER.into());
    Ok(())
}

// SQLiteOpenHelper.java:334–338. The monitor is entered by the body.
pub(in crate::java) const WRITABLE: &str = "()Landroid/database/sqlite/SQLiteDatabase;";
// SQLiteOpenHelper.java:494,516,551,569–572,587.
pub(in crate::java) const CALLBACK: &str = "(Landroid/database/sqlite/SQLiteDatabase;)V";
pub(in crate::java) const MIGRATE: &str = "(Landroid/database/sqlite/SQLiteDatabase;II)V";
pub(in crate::java) fn definition(
    class: &str,
) -> impl Iterator<Item = droidvm_apk::dex::Method> + '_ {
    [
        ("getWritableDatabase", WRITABLE, 1),
        ("onConfigure", CALLBACK, 1),
        ("onCreate", CALLBACK, 0x401),
        ("onUpgrade", MIGRATE, 0x401),
        ("onDowngrade", MIGRATE, 1),
        ("onOpen", CALLBACK, 1),
    ]
    .into_iter()
    .filter(move |_| class == OWNER)
    .map(
        |(name, descriptor, access_flags)| droidvm_apk::dex::Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        },
    )
}

const OPEN: &str = "android/database/sqlite/SQLiteDatabase$OpenParams";
const MEMBERS: [(&str, &str); 8] = [
    ("mOpenFlags", "I"),
    ("mCursorFactory", FACTORY),
    ("mErrorHandler", "Landroid/database/DatabaseErrorHandler;"),
    ("mLookasideSlotSize", "I"),
    ("mLookasideSlotCount", "I"),
    ("mIdleConnectionTimeout", "J"),
    ("mJournalMode", STRING),
    ("mSyncMode", STRING),
];

// SQLiteDatabase.java:2974–2995,3293–3296. The immutable copy contains
// the builder's eight fields, including the original reference identities.
pub(in crate::java) fn build(e: &mut Engine, builder: u64) -> Result<u64, Error> {
    use crate::java::instances::Construction;
    if !e
        .java_instances
        .values
        .get(&builder)
        .is_some_and(|v| v.class == BUILDER && v.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    construct(e, &[OPEN], |e, id, owner| {
        for (field, ty) in MEMBERS {
            let value = e.java_instances.values[&builder]
                .fields
                .get(&(BUILDER.into(), field.into(), ty.into()))
                .cloned()
                .ok_or_else(invalid)?;
            assign(e, id, owner, field, ty, value)?;
        }
        Ok(())
    })
}
