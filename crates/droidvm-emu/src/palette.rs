//! Android 16 libartpalette priority conversion, `palette_android.cc`:47–58,81–99.
use crate::{clocks, libc_memory, pthread, Engine, Error};

pub(crate) const GET_PRIORITY: &str = "PaletteSchedGetPriority";
const OK: u64 = 0;
const CHECK_ERRNO: u64 = 1;
const NORMAL: i32 = 5;
pub(crate) const NICE: [i8; 10] = [19, 16, 13, 10, 0, -2, -4, -5, -6, -8];

// Android chooses the first matching threshold, saturating at MAX_PRIORITY.
// In particular -1 is a valid nice value, independent of the previous errno.
fn managed_priority(nice: i8) -> i32 {
    NICE.iter()
        .position(|&threshold| nice >= threshold)
        .map_or(10, |index| index as i32 + 1)
}

pub(crate) fn get_priority(e: &mut Engine) -> Result<(), Error> {
    let who = e.reg(0)? as u32;
    let output = e.reg(1)?;
    let tid = if who == 0 { e.current_tid } else { who };
    let (status, priority) = query(e, tid)?;
    libc_memory::write(e, output, &priority.to_le_bytes())?;
    e.set_ret(status)
}

pub(crate) fn query(e: &mut Engine, tid: u32) -> Result<(u64, i32), Error> {
    clocks::set_errno(e, 0)?;
    Ok(if let Some(nice) = pthread::nice(e, tid) {
        (OK, managed_priority(nice))
    } else {
        clocks::set_errno(e, 3)?; // ESRCH
        (CHECK_ERRNO, NORMAL)
    })
}
