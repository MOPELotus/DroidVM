//! SQLiteCursor.java:117–166,206–212, AbstractCursor.java:178–190,245–277
//! and AbstractWindowedCursor.java:186–215. Only a direct cursor without
//! external observers or a content resolver registration is created here.
use super::{assign, query, Engine, Error, Value, BASE, CURSOR, QUERY, STRING, WINDOWED};
use crate::java::{
    bootstrap::{cursor_window as window, sqlite_session::WindowRequest, streams::close_guard},
    monitor,
};

const WINDOW: &str = "Landroid/database/CursorWindow;";

fn field(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(|| Error::InvalidJavaField(name.into()))
}

pub(super) fn reference(
    e: &Engine,
    id: u64,
    owner: &str,
    name: &str,
    ty: &str,
) -> Result<u64, Error> {
    if let Value::Reference(v) = field(e, id, owner, name, ty)? {
        Ok(v)
    } else {
        Err(Error::InvalidJavaField(name.into()))
    }
}

fn integer(e: &Engine, id: u64, owner: &str, name: &str) -> Result<i32, Error> {
    if let Value::Int(v) = field(e, id, owner, name, "I")? {
        Ok(v)
    } else {
        Err(Error::InvalidJavaField(name.into()))
    }
}

pub(super) fn position(e: &Engine, id: u64) -> Result<i32, Error> {
    integer(e, id, BASE, "mPos")
}

pub(super) fn window(e: &Engine, id: u64) -> Result<u64, Error> {
    reference(e, id, WINDOWED, "mWindow", WINDOW)
}

fn close_window(e: &mut Engine, id: u64) -> Result<(), Error> {
    let w = window(e, id)?;
    if w != 0 {
        window::close(e, w)?;
        assign(e, id, WINDOWED, "mWindow", WINDOW, Value::Reference(0))?;
    }
    Ok(())
}

pub(super) fn closed(e: &Engine, id: u64) -> Result<bool, Error> {
    Ok(field(e, id, BASE, "mClosed", "Z")? == Value::Boolean(true))
}

pub(super) fn close(e: &mut Engine, id: u64) -> Result<(), Error> {
    assign(e, id, BASE, "mClosed", "Z", Value::Boolean(true))?;
    close_window(e, id)?;
    let guard = reference(e, id, BASE, "mCloseGuard", "Ldalvik/system/CloseGuard;")?;
    if guard != 0 {
        close_guard::close(e, guard)?;
    }
    monitor::synchronized(e, id, |e| {
        let q = reference(e, id, CURSOR, "mQuery", QUERY)?;
        query::close(e, q)
    })
}

fn path(e: &mut Engine, q: u64) -> Result<u64, Error> {
    let db = query::database(e, q)?;
    let owner = "android/database/sqlite/SQLiteDatabase";
    let lock = reference(e, db, owner, "mLock", "Ljava/lang/Object;")?;
    monitor::synchronized(e, lock, |e| {
        let config = reference(
            e,
            db,
            owner,
            "mConfigurationLocked",
            "Landroid/database/sqlite/SQLiteDatabaseConfiguration;",
        )?;
        reference(
            e,
            config,
            "android/database/sqlite/SQLiteDatabaseConfiguration",
            "path",
            STRING,
        )
    })
}

fn fill(e: &mut Engine, id: u64, required: i32, initial: bool) -> Result<(), Error> {
    let q = reference(e, id, CURSOR, "mQuery", QUERY)?;
    let mut w = window(e, id)?;
    if w == 0 {
        let name = path(e, q)?;
        w = window::new_default(e, name)?;
        assign(e, id, WINDOWED, "mWindow", WINDOW, Value::Reference(w))?;
    } else {
        window::clear(e, w)?;
    }
    let start = if initial
        || field(e, id, CURSOR, "mFillWindowForwardOnly", "Z")? == Value::Boolean(true)
    {
        required
    } else {
        (required - integer(e, id, CURSOR, "mCursorWindowCapacity")? / 3).max(0)
    };
    let result = query::fill(
        e,
        q,
        WindowRequest {
            id: w,
            start,
            required,
            count_all: initial,
        },
    );
    let rows = match result {
        Ok(n) => n,
        Err(err) => {
            close_window(e, id)?;
            return Err(err);
        }
    };
    if initial {
        assign(e, id, CURSOR, "mCount", "I", Value::Int(rows))?;
        let n = window::num_rows(e, w)?;
        assign(e, id, CURSOR, "mCursorWindowCapacity", "I", Value::Int(n))?;
        super::super::super::sqlite_debug::log_cursor_count(e, rows)?;
    }
    Ok(())
}

pub(super) fn count(e: &mut Engine, id: u64) -> Result<i32, Error> {
    let n = integer(e, id, CURSOR, "mCount")?;
    if n != -1 {
        return Ok(n);
    }
    fill(e, id, 0, true)?;
    integer(e, id, CURSOR, "mCount")
}

pub(super) fn move_to(e: &mut Engine, id: u64, pos: i32) -> Result<bool, Error> {
    let n = count(e, id)?;
    let next = pos.clamp(-1, n);
    if next != position(e, id)? {
        if (0..n).contains(&next) {
            let w = window(e, id)?;
            let start = if w == 0 {
                0
            } else {
                window::start_position(e, w)?
            };
            if w == 0 || next < start || next >= start.wrapping_add(window::num_rows(e, w)?) {
                fill(e, id, next, false)?;
            }
        }
        assign(e, id, BASE, "mPos", "I", Value::Int(next))?;
    }
    Ok((0..n).contains(&next))
}
