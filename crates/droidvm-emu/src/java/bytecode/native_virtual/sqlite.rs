//! Android 16 SQLiteOpenHelper.java:334–338,364–410,452–457,494.
use super::{context, Dispatch, Frame, Register};
use crate::java::{
    bootstrap::sqlite_database::version,
    bootstrap::sqlite_open_helper::{build, open, CALLBACK, OWNER, WRITABLE},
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

pub(super) fn matches(target: &MemberReference) -> bool {
    matches!(
        (target.name.as_str(), target.descriptor.as_str()),
        ("getWritableDatabase", WRITABLE) | ("onConfigure", CALLBACK)
    ) || target.owner == DB
        && matches!(
            (target.name.as_str(), target.descriptor.as_str()),
            ("getVersion", "()I") | ("setVersion", "(I)V")
        )
}

fn callback(e: &mut Engine, id: u64, db: u64) -> Result<(), Error> {
    let target = MemberReference {
        owner: format!("L{OWNER};"),
        name: "onConfigure".into(),
        descriptor: CALLBACK.into(),
    };
    let (owner, index) = virtual_method(e, OWNER, &target, id, Dispatch::Virtual)?;
    if owner == OWNER {
        return framework_method(e, &owner, index);
    }
    let frame = super::resolved_frame(
        e,
        owner,
        index,
        &[Register::Reference(id), Register::Reference(db)],
    )?;
    match super::super::execute_entry(frame, Some(e))? {
        Returned::Void => Ok(()),
        _ => Err(invalid()),
    }
}

fn framework_method(e: &Engine, owner: &str, index: usize) -> Result<(), Error> {
    let class = &e.java_methods.classes[owner];
    let method = &class.definition.methods[index];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(invalid());
    }
    Ok(())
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
    if target.owner == DB {
        let (owner, index) = virtual_method(e, &frame.class, target, id, dispatch)?;
        if owner != "android/database/sqlite/SQLiteDatabase" {
            return super::resolved_frame(e, owner, index, args).map(Some);
        }
        framework_method(e, &owner, index)?;
        frame.pending_result = Some(match (target.name.as_str(), args) {
            ("getVersion", [_]) => Returned::Word(version::get(e, id)? as u32),
            ("setVersion", [_, Register::Word(v)]) => {
                version::set(e, id, *v as i32)?;
                Returned::Void
            }
            _ => return Err(invalid()),
        });
        return Ok(None);
    }
    let configure = target.descriptor == CALLBACK;
    if args.len() != 1 + usize::from(configure) {
        return Err(Error::InvalidJavaMethod(
            "unexpected SQLiteOpenHelper arguments".into(),
        ));
    }
    let (owner, index) = virtual_method(e, &frame.class, target, id, dispatch)?;
    if owner != OWNER {
        return super::resolved_frame(e, owner, index, args).map(Some);
    }
    framework_method(e, &owner, index)?;
    if configure {
        match args[1] {
            Register::Reference(id) if crate::java::assignability::reference(e, id, DB)? => {}
            Register::Word(0) => {}
            _ => return Err(invalid()),
        }
        frame.pending_result = Some(Returned::Void);
        return Ok(None);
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
    let mut opened = 0;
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
        let db = open::database(e, file, params)?;
        opened = db;
        if let Some(file) = file {
            crate::java::bootstrap::sqlite_open_helper::set_file_permissions_for_db(e, file)?;
        }
        callback(e, id, db)?;
        Err(Error::JavaLinkingUnavailable(
            "SQLiteDatabase.getVersion".into(),
        ))
    });
    initializing(e, id, false)?;
    if opened != 0 && opened != reference(e, id, "mDatabase", DB)? {
        crate::java::bootstrap::sqlite_database::close(e, opened)?;
    }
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
