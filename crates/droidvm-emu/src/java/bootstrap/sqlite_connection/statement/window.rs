//! Android 16 SQLiteConnection.java:1023–1076 and
//! `android_database_SQLiteConnection.cpp`:725–817,818–919.
use super::{check, db, log, logged, ptr, throwable, Bindings, Engine, Error};
use crate::java::bootstrap::{cursor_window as window, sqlite_session::WindowRequest};

struct Report {
    actual: i32,
    filled: i32,
    counted: i32,
}
impl Report {
    fn describe(&self, e: &mut Engine, request: WindowRequest) -> Result<Vec<u16>, Error> {
        let label = window::to_string(e, request.id)?;
        let mut units: Vec<_> = "window='".encode_utf16().collect();
        units.extend_from_slice(&crate::strings::contents(e, label)?);
        units.extend(
            format!(
                "', startPos={}, actualPos={}, filledRows={}, countedRows={}",
                request.start, self.actual, self.filled, self.counted
            )
            .encode_utf16(),
        );
        Ok(units)
    }
}

pub(in crate::java::bootstrap) fn execute_for_cursor_window(
    e: &mut Engine,
    conn: u64,
    sql: u64,
    bind_args: u64,
    request: WindowRequest,
) -> Result<i32, Error> {
    window::acquire_reference(e, request.id)?;
    let result = logged(
        e,
        conn,
        sql,
        "executeForCursorWindow",
        Bindings::Array(bind_args),
        |e, stmt, _| {
            check(e, conn, stmt, Bindings::Array(bind_args))?;
            let mut report = fill(e, db(e, conn)?, ptr(e, stmt)?, request)?;
            report.filled = window::num_rows(e, request.id)?;
            window::set_start_position(e, request.id, report.actual)?;
            Ok(report)
        },
        |e, conn, cookie, result| {
            log::end_deferred(e, conn, cookie, |e| {
                let failed = Report {
                    actual: -1,
                    filled: -1,
                    counted: -1,
                };
                result.as_ref().unwrap_or(&failed).describe(e, request)
            })
        },
    );
    if matches!(result, Ok(_) | Err(Error::UncaughtJavaException { .. })) {
        window::release_reference(e, request.id)?;
    }
    result.map(|report| report.counted)
}

fn configure(e: &mut Engine, id: u64, columns: i32) -> Result<(), Error> {
    if !window::set_num_columns(e, id, columns)? {
        return Err(Error::JavaLinkingUnavailable(
            "CursorWindow.setNumColumns failed without a native status".into(),
        ));
    }
    Ok(())
}

fn copy_row(
    e: &mut Engine,
    db: u64,
    ptr: u64,
    id: u64,
    row: i32,
    columns: i32,
) -> Result<bool, Error> {
    if !window::alloc_row(e, id)? {
        return Ok(false);
    }
    let result = (|| {
        for index in 0..columns {
            let column = e.sqlite_column(db, ptr, index)?;
            if !window::put(e, id, row, index, column)? {
                return Ok(false);
            }
        }
        Ok(true)
    })();
    if !matches!(result, Ok(true)) {
        window::free_last_row(e, id)?;
    }
    result
}

fn fill(e: &mut Engine, db: u64, ptr: u64, request: WindowRequest) -> Result<Report, Error> {
    window::native_clear(e, request.id)?;
    let columns = e.sqlite_column_count(db, ptr)?;
    configure(e, request.id, columns)?;
    let result = step(e, db, ptr, columns, request);
    if matches!(result, Ok(_) | Err(Error::UncaughtJavaException { .. })) {
        e.sqlite_reset_cursor(db, ptr)?;
    }
    let report = result?;
    if report.actual > report.counted {
        let message = format!(
            "startPos {} > actual rows {}",
            report.actual, report.counted
        );
        e.main_log
            .write(6, Some(b"SQLiteConnection"), message.as_bytes())?;
    }
    if report.counted > 0 && report.filled == 0 {
        // SQLITE_TOOBIG is raised with a null sqlite3Message, so the
        // application sees the supplied diagnostic without a code suffix.
        let text = format!(
            "Row too big to fit into CursorWindow requiredPos={}, totalRows={}",
            request.required, report.counted
        );
        let object = throwable::construct_native(
            e,
            "android/database/sqlite/SQLiteBlobTooBigException",
            throwable::Message::Text(&text),
        )?;
        return Err(Error::UncaughtJavaException { object });
    }
    Ok(report)
}

fn step(
    e: &mut Engine,
    db: u64,
    ptr: u64,
    columns: i32,
    request: WindowRequest,
) -> Result<Report, Error> {
    let WindowRequest {
        id,
        start,
        required,
        count_all,
    } = request;
    let mut report = Report {
        actual: start,
        filled: 0,
        counted: 0,
    };
    let mut full = false;
    while (!full || count_all) && e.sqlite_step(db, ptr)? {
        report.counted = report.counted.wrapping_add(1);
        if report.actual >= report.counted || full {
            continue;
        }
        let mut copied = copy_row(e, db, ptr, id, report.filled, columns)?;
        let next = report.actual.wrapping_add(report.filled);
        if !copied && report.filled > 0 && next <= required {
            // Retain the current SQLite row. Restart the window here when
            // its previous contents did not reach the requested position.
            window::native_clear(e, id)?;
            configure(e, id, columns)?;
            report.actual = next;
            report.filled = 0;
            copied = copy_row(e, db, ptr, id, 0, columns)?;
        }
        if copied {
            report.filled += 1;
        } else {
            full = true;
        }
    }
    Ok(report)
}
