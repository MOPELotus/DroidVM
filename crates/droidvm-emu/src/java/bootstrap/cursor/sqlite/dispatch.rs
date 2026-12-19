//! Public Cursor calls on the direct SQLite implementation.
mod columns;
use super::{movement as mv, Engine, Error, BASE, CURSOR, STRINGS, WINDOWED};
use crate::java::{
    arrays,
    bootstrap::cursor_window,
    bytecode::{Register, Returned},
    constructors::throwable,
    linking::{self, Dispatch},
};
use droidvm_apk::dex::{MemberReference, Method};
const INTERFACE: &str = "android/database/Cursor";
const CALLS: &[(&str, &str, u32, &str)] = &[
    ("getCount", "()I", 0x401, CURSOR),
    ("getColumnIndex", "(Ljava/lang/String;)I", 1, CURSOR),
    ("getColumnIndexOrThrow", "(Ljava/lang/String;)I", 1, BASE),
    ("getColumnName", "(I)Ljava/lang/String;", 1, BASE),
    ("getColumnNames", "()[Ljava/lang/String;", 0x401, CURSOR),
    ("getColumnCount", "()I", 1, BASE),
    ("getPosition", "()I", 0x11, BASE),
    ("moveToFirst", "()Z", 0x11, BASE),
    ("moveToLast", "()Z", 0x11, BASE),
    ("moveToPrevious", "()Z", 0x11, BASE),
    ("moveToNext", "()Z", 0x11, BASE),
    ("moveToPosition", "(I)Z", 0x11, BASE),
    ("getType", "(I)I", 1, WINDOWED),
    ("isNull", "(I)Z", 0x401, WINDOWED),
    ("getLong", "(I)J", 0x401, WINDOWED),
    ("getString", "(I)Ljava/lang/String;", 0x401, WINDOWED),
    ("getBlob", "(I)[B", 1, WINDOWED),
    ("isClosed", "()Z", 1, BASE),
    ("close", "()V", 1, CURSOR),
];

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    CALLS
        .iter()
        .filter_map(move |&(name, descriptor, base, owner)| {
            let access_flags = match class {
                INTERFACE => 0x401,
                BASE => base,
                _ if class == owner => 1,
                _ => return None,
            };
            Some(Method {
                name: name.into(),
                descriptor: descriptor.into(),
                access_flags,
                code: None,
            })
        })
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    opcode: u8,
) -> Result<Option<Returned>, Error> {
    let interface = match target.owner.as_str() {
        "Landroid/database/Cursor;" | "Landroid/database/CrossProcessCursor;" => true,
        "Ljava/io/Closeable;" | "Ljava/lang/AutoCloseable;"
            if target.name == "close" && id != 0 =>
        {
            true
        }
        "Landroid/database/sqlite/SQLiteCursor;"
        | "Landroid/database/AbstractCursor;"
        | "Landroid/database/AbstractWindowedCursor;" => false,
        _ => return Ok(None),
    };
    let Some(&(_, _, _, owner)) = CALLS
        .iter()
        .find(|&&(name, desc, _, _)| name == target.name && desc == target.descriptor)
    else {
        return Ok(None);
    };
    if id != 0
        && e.java_instances
            .values
            .get(&id)
            .is_none_or(|v| v.class != CURSOR)
    {
        return Ok(None);
    }
    let (dispatch, kind) = match (interface, opcode) {
        (true, 0x72 | 0x78) => (Dispatch::Interface, "interface"),
        (false, 0x6e | 0x74) => (Dispatch::Virtual, "virtual"),
        _ => return Ok(None),
    };
    if id == 0 {
        let method = crate::java::types::pretty_method(target)?;
        let msg = format!("Attempt to invoke {kind} method '{method}' on a null object reference");
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, &msg)?,
        });
    }
    let (resolved, _) = linking::virtual_method(e, caller, target, id, dispatch)?;
    if resolved != owner || e.java_methods.classes[&resolved].source.is_some() {
        return Err(Error::InvalidJavaMethod(
            "unexpected Cursor implementation".into(),
        ));
    }
    execute(e, id, &target.name, args).map(Some)
}

fn execute(e: &mut Engine, id: u64, name: &str, args: &[Register]) -> Result<Returned, Error> {
    let boolean = |b| Returned::Word(u32::from(b));
    let columns = |e: &Engine| mv::reference(e, id, CURSOR, "mColumns", STRINGS);
    Ok(match (name, args) {
        ("getCount", []) => Returned::Word(mv::count(e, id)? as u32),
        ("getColumnIndex" | "getColumnIndexOrThrow", [arg]) => {
            let key = match arg {
                Register::Reference(v) => *v,
                Register::Word(0) => 0,
                _ => return Err(Error::InvalidJavaMethod("Cursor column name".into())),
            };
            Returned::Word(columns::index(e, id, key, name == "getColumnIndexOrThrow")? as u32)
        }
        ("getColumnName", [Register::Word(col)]) => {
            Returned::Reference(columns::name(e, columns(e)?, *col as i32)?)
        }
        ("getColumnNames", []) => Returned::Reference(columns(e)?),
        ("getColumnCount", []) => Returned::Word(arrays::length(e, columns(e)?)? as u32),
        ("getPosition", []) => Returned::Word(mv::position(e, id)? as u32),
        ("isClosed", []) => boolean(mv::closed(e, id)?),
        ("close", []) => {
            mv::close(e, id)?;
            Returned::Void
        }
        ("moveToFirst", []) => boolean(mv::move_to(e, id, 0)?),
        ("moveToLast", []) => {
            let last = mv::count(e, id)? - 1;
            boolean(mv::move_to(e, id, last)?)
        }
        ("moveToPosition", [Register::Word(pos)]) => boolean(mv::move_to(e, id, *pos as i32)?),
        ("moveToNext" | "moveToPrevious", []) => {
            let delta = if name == "moveToNext" { 1 } else { -1 };
            boolean(mv::move_to(
                e,
                id,
                mv::position(e, id)?.wrapping_add(delta),
            )?)
        }
        (_, [Register::Word(col)]) => read(e, id, name, *col as i32)?,
        _ => return Err(Error::InvalidJavaMethod("invalid Cursor arguments".into())),
    })
}

fn read(e: &mut Engine, id: u64, name: &str, col: i32) -> Result<Returned, Error> {
    let count = mv::count(e, id)?;
    let row = mv::position(e, id)?;
    let w = mv::window(e, id)?;
    crate::java::bootstrap::cursor::check_position(e, row, count, w)?;
    Ok(match name {
        "getLong" => Returned::Wide(cursor_window::get_long(e, w, row, col)? as u64),
        "getString" => Returned::Reference(cursor_window::get_string(e, w, row, col)?),
        "getBlob" => Returned::Reference(cursor_window::get_blob(e, w, row, col)?),
        "getType" => Returned::Word(cursor_window::get_type(e, w, row, col)? as u32),
        "isNull" => Returned::Word(u32::from(cursor_window::get_type(e, w, row, col)? == 0)),
        _ => return Err(Error::InvalidJavaMethod("invalid Cursor getter".into())),
    })
}
