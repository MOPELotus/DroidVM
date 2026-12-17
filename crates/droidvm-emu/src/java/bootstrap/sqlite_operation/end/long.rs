//! Android 16 SQLiteConnection.java:1615–1648,1820–1832,1966–1980.
//! RingBuffer.java:91–97,111–113.
use super::super::{LIMIT, RING};
use super::{
    arrays, assign, field, int, invalid, operation, reference, uptime, wide, write, Engine, Error,
    Value, CONFIG, LOG, OP, OPS, OUTER, STRING,
};

fn snapshot(e: &mut Engine, log: u64, op: u64) -> Result<(), Error> {
    let ring = reference(
        e,
        log,
        "mLongOperations",
        "Lcom/android/internal/util/RingBuffer;",
    )?;
    let cursor = wide(e, ring, "mCursor")?;
    let slots = reference(e, ring, "mBuffer", "[Ljava/lang/Object;")?;
    let size = arrays::length(e, slots)?;
    if size == 0 || arrays::descriptor(e, slots) != Some(OPS) {
        return Err(invalid("mBuffer"));
    }
    let index = (cursor % size as i64).abs() as i32;
    assign(
        e,
        ring,
        RING,
        "mCursor",
        "J",
        Value::Long(cursor.wrapping_add(1)),
    )?;
    let mut dest = arrays::get_reference(e, slots, index)?;
    if dest == 0 {
        let supplier = reference(e, ring, "mNewItem", "Ljava/util/function/Supplier;")?;
        let owner = reference(
            e,
            supplier,
            "f$0",
            "Landroid/database/sqlite/SQLiteConnection$OperationLog;",
        )?;
        let connection = reference(e, owner, "this$0", OUTER)?;
        dest = operation(e, connection)?;
        arrays::put_reference(e, slots, index, dest)?;
    }
    copy_from(e, dest, op)
}

// SQLiteConnection.java:1962–1980. Neither snapshots nor the transaction
// record should keep the source operation's bind arguments alive.
pub(super) fn copy_from(e: &mut Engine, dest: u64, op: u64) -> Result<(), Error> {
    for (name, ty) in [
        ("mStartWallTime", "J"),
        ("mStartTime", "J"),
        ("mEndTime", "J"),
        ("mKind", STRING),
        ("mSql", STRING),
        ("mBindArgs", "Ljava/util/ArrayList;"),
        ("mFinished", "Z"),
        ("mException", "Ljava/lang/Exception;"),
        ("mCookie", "I"),
        ("mResultLong", "J"),
        ("mResultString", STRING),
        ("mTraced", "Z"),
    ] {
        let v = if name == "mBindArgs" {
            Value::Reference(0)
        } else {
            field(e, op, name, ty)?
        };
        assign(e, dest, OP, name, ty, v)?;
    }
    Ok(())
}

fn acquire(e: &mut Engine, id: u64) -> Result<bool, Error> {
    let now = uptime(e)?;
    let elapsed = now.wrapping_sub(wide(e, id, "mCreationUptimeMs")?);
    let cost = wide(e, id, "mMsPerCredit")?;
    if cost <= 0 {
        return Err(invalid("mMsPerCredit"));
    }
    let credits = elapsed / cost;
    let max = i64::from(int(e, id, "mMaxCredits")?);
    let mut spent = wide(e, id, "mSpent")?;
    if credits.wrapping_sub(spent) > max {
        spent = credits.wrapping_sub(max);
    }
    let accepted = credits.wrapping_sub(spent) > 0;
    if accepted {
        spent = spent.wrapping_add(1);
    }
    assign(e, id, LIMIT, "mSpent", "J", Value::Long(spent))?;
    Ok(accepted)
}

pub(super) fn record(e: &mut Engine, log: u64, connection: u64, op: u64) -> Result<(), Error> {
    snapshot(e, log, op)?;
    let count = int(e, log, "mTotalLongOperations")?.wrapping_add(1);
    assign(e, log, LOG, "mTotalLongOperations", "I", Value::Int(count))?;
    let limiter = reference(
        e,
        log,
        "mLongLimiter",
        "Landroid/database/sqlite/SQLiteConnection$RateLimiter;",
    )?;
    if acquire(e, limiter)? {
        let config = reference(e, connection, "mConfiguration", CONFIG)?;
        write(e, "i", "Long db operation: ", config, "label")?;
    }
    Ok(())
}

#[test]
fn limiter_caps_the_initial_burst_and_replenishes_every_five_guest_minutes() {
    use std::time::Duration;
    let mut e = Engine::new().unwrap();
    e.configure_clock(Duration::ZERO, Duration::ZERO).unwrap();
    let id = super::super::limiter(&mut e).unwrap();
    for _ in 0..10 {
        assert!(acquire(&mut e, id).unwrap());
    }
    assert!(!acquire(&mut e, id).unwrap());
    for (now, granted) in [(299_999, false), (300_000, true), (300_000, false)] {
        e.configure_clock(Duration::ZERO, Duration::from_millis(now))
            .unwrap();
        assert_eq!(acquire(&mut e, id).unwrap(), granted);
    }
}
