//! Android 16 AbstractCursor.java:41–92,227–238 and Observable.java:30–35.
mod position;
use super::{new_default, streams::close_guard};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
pub(in crate::java) use position::check_position;

const BASE: &str = "android/database/AbstractCursor";
const OBSERVABLE: &str = "android/database/Observable";
const BUNDLE: &str = "Landroid/os/Bundle;";
const LIST: &str = "Ljava/util/ArrayList;";
const OBJECT: &str = "Ljava/lang/Object;";
const GUARD: &str = "Ldalvik/system/CloseGuard;";

fn observable(e: &mut Engine, class: &str) -> Result<u64, Error> {
    construct(e, &[OBSERVABLE, class], |e, id, owner| {
        if owner == OBSERVABLE {
            let list = new_default(e, owner, LIST)?;
            assign(e, id, owner, "mObservers", LIST, Value::Reference(list))?;
        }
        Ok(())
    })
}

// Called from the constructor chain after Object.<init>. The next owner,
// AbstractWindowedCursor, leaves mWindow at its default null value.
pub(in crate::java) fn initialize_abstract(e: &mut Engine, id: u64) -> Result<(), Error> {
    let lock = new_default(e, BASE, OBJECT)?;
    assign(
        e,
        id,
        BASE,
        "mSelfObserverLock",
        OBJECT,
        Value::Reference(lock),
    )?;
    for (field, class) in [
        ("mDataSetObservable", "android/database/DataSetObservable"),
        ("mContentObservable", "android/database/ContentObservable"),
    ] {
        let value = observable(e, class)?;
        assign(
            e,
            id,
            BASE,
            field,
            &format!("L{class};"),
            Value::Reference(value),
        )?;
    }
    let empty = MemberReference {
        owner: BUNDLE.into(),
        name: "EMPTY".into(),
        descriptor: BUNDLE.into(),
    };
    let Operand::Reference(extras) = fields::read(e, BASE, &empty, 2)? else {
        return Err(Error::InvalidJavaField("expected Bundle.EMPTY".into()));
    };
    assign(e, id, BASE, "mExtras", BUNDLE, Value::Reference(extras))?;
    assign(e, id, BASE, "mPos", "I", Value::Int(-1))?;
    let guard = close_guard::get(e)?;
    assign(e, id, BASE, "mCloseGuard", GUARD, Value::Reference(guard))?;
    let closer =
        e.intern_utf16_string(&"AbstractCursor.close".encode_utf16().collect::<Vec<_>>())?;
    close_guard::open(e, guard, closer)
}

#[cfg(test)]
mod tests;

pub(in crate::java) mod sqlite;
