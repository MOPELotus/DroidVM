//! Android 16 SQLiteOpenHelper.java:334–338,364–394,452–457.
use super::{context, Dispatch, Frame, Register};
use crate::java::{
    bootstrap::sqlite_open_helper::{build, open, OWNER},
    bytecode::Returned,
    constructors::{assign, throwable},
    linking::virtual_method,
    monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const DB: &str = "Landroid/database/sqlite/SQLiteDatabase;";
const STRING: &str = "Ljava/lang/String;";
const CONTEXT: &str = "Landroid/content/Context;";
const BUILDER: &str = "Landroid/database/sqlite/SQLiteDatabase$OpenParams$Builder;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid SQLiteOpenHelper state".into())
}

pub(super) fn invoke(
    frame: &mut Frame<'_>,
    e: &mut Engine,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    dispatch: Dispatch,
) -> Result<Option<Frame<'static>>, Error> {
    if id == 0 {
        super::check_null_virtual(e, target)?;
    }
    if args.len() != 1 {
        return Err(Error::InvalidJavaMethod(
            "unexpected getWritableDatabase arguments".into(),
        ));
    }
    let (owner, index) = virtual_method(e, &frame.class, target, id, dispatch)?;
    if owner != OWNER {
        return super::resolved_frame(e, owner, index, args).map(Some);
    }
    let class = &e.java_methods.classes[OWNER];
    let method = &class.definition.methods[index];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(invalid());
    }
    let db = monitor::synchronized(e, id, |e| locked(e, id))?;
    frame.pending_result = Some(Returned::Reference(db));
    Ok(None)
}

fn field(e: &Engine, id: u64, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .and_then(|obj| obj.fields.get(&(OWNER.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(invalid)
}

fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> Result<u64, Error> {
    match field(e, id, name, ty)? {
        Value::Reference(value) => Ok(value),
        _ => Err(invalid()),
    }
}

fn initializing(e: &mut Engine, id: u64, state: bool) -> Result<(), Error> {
    assign(e, id, OWNER, "mIsInitializing", "Z", Value::Boolean(state))
}

fn locked(e: &mut Engine, id: u64) -> Result<u64, Error> {
    if reference(e, id, "mDatabase", DB)? != 0 {
        return Err(Error::JavaLinkingUnavailable(
            "SQLiteDatabase.isOpen()".into(),
        ));
    }
    match field(e, id, "mIsInitializing", "Z")? {
        Value::Boolean(true) => {
            return Err(Error::UncaughtJavaException {
                object: throwable::construct(
                    e,
                    throwable::ILLEGAL_STATE,
                    throwable::Message::Text("getDatabase called recursively"),
                )?,
            });
        }
        Value::Boolean(false) => {}
        _ => return Err(invalid()),
    }
    let lock = reference(e, id, "mLock", "Ljava/lang/Object;")?;
    let result = monitor::synchronized(e, lock, |e| {
        initializing(e, id, true)?;
        let name = reference(e, id, "mName", STRING)?;
        let file = if name == 0 {
            None
        } else {
            let receiver = reference(e, id, "mContext", CONTEXT)?;
            Some(database_path(e, receiver, name)?)
        };
        let builder = reference(e, id, "mOpenParamsBuilder", BUILDER)?;
        let params = build(e, builder)?;
        open::database(e, file, params)?;
        // SQLiteOpenHelper.java:394–410. No callback or version check
        // precedes a real connection, or permission reset for a disk file.
        let next = if file.is_some() {
            "SQLiteOpenHelper.setFilePermissionsForDb"
        } else {
            "SQLiteOpenHelper.onConfigure"
        };
        Err(Error::JavaLinkingUnavailable(next.into()))
    });
    initializing(e, id, false)?;
    result
}

fn database_path(e: &mut Engine, receiver: u64, name: u64) -> Result<u64, Error> {
    let target = MemberReference {
        owner: CONTEXT.into(),
        name: "getDatabasePath".into(),
        descriptor: "(Ljava/lang/String;)Ljava/io/File;".into(),
    };
    let mut result = None;
    if let Some(frame) = context::resolve_query(
        OWNER,
        &mut result,
        e,
        &target,
        receiver,
        &[Register::Reference(name)],
        Dispatch::Virtual,
    )? {
        result = Some(super::super::execute_entry(frame, Some(e))?);
    }
    match result {
        Some(Returned::Reference(file)) => Ok(file),
        _ => Err(invalid()),
    }
}
