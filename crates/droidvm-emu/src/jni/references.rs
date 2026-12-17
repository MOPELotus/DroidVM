//! Strong JNI references. Android 16 ART `jni_internal.cc`, lines 829–910,
//! 2861–2907. Handles are opaque VM identities, not ART heap addresses.
use crate::{Engine, Error};
use std::collections::HashMap;

// Host budgets, independent of the Android guest's managed heap. Bound the
// sum of capacity reservations as well as the number of open frames.
const MAX_LOCAL_SLOTS: usize = 1 << 20;
const MAX_GLOBALS: usize = 1 << 17;
const MAX_FRAMES: usize = 4096;
const PREFIX: u64 = 0x001e_0000_0000_0000;

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid, expired or foreign JNI reference".into())
}
fn exhausted() -> Error {
    Error::Allocation("JNI reference table resource limit".into())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Root,
    Native,
    Explicit,
}

struct Frame {
    kind: Kind,
    reserved: usize,
    locals: HashMap<u64, u64>,
}

#[derive(Default)]
pub(super) struct Store {
    serial: u64,
    globals: HashMap<u64, u64>,
    threads: HashMap<u32, Vec<Frame>>,
    reserved: usize,
    frames: usize,
}

impl Store {
    // Never reuse an expired identity, even when its storage is recycled.
    fn fresh(&mut self, kind: u64) -> Result<u64, Error> {
        if self.serial >= (1 << 46) - 1 {
            return Err(exhausted());
        }
        self.serial += 1;
        Ok(PREFIX | (self.serial << 2) | kind)
    }

    fn push(&mut self, tid: u32, kind: Kind, capacity: usize) -> Result<(), Error> {
        if self.frames >= MAX_FRAMES || capacity > MAX_LOCAL_SLOTS - self.reserved {
            return Err(exhausted());
        }
        let mut locals = HashMap::new();
        locals.try_reserve(capacity).map_err(|_| exhausted())?;
        self.threads.try_reserve(1).map_err(|_| exhausted())?;
        let frames = self.threads.entry(tid).or_default();
        frames.try_reserve(1).map_err(|_| exhausted())?;
        frames.push(Frame {
            kind,
            reserved: capacity,
            locals,
        });
        self.reserved += capacity;
        self.frames += 1;
        Ok(())
    }

    fn root(&mut self, tid: u32) -> Result<(), Error> {
        if self.threads.get(&tid).is_none_or(Vec::is_empty) {
            self.push(tid, Kind::Root, 0)?;
        }
        Ok(())
    }

    fn ensure(&mut self, tid: u32, extra: usize) -> Result<(), Error> {
        self.root(tid)?;
        let frame = self.threads.get_mut(&tid).unwrap().last_mut().unwrap();
        let needed = frame
            .locals
            .len()
            .checked_add(extra)
            .ok_or_else(exhausted)?;
        let growth = needed.saturating_sub(frame.reserved);
        if growth > MAX_LOCAL_SLOTS - self.reserved {
            return Err(exhausted());
        }
        frame.locals.try_reserve(extra).map_err(|_| exhausted())?;
        frame.reserved += growth;
        self.reserved += growth;
        Ok(())
    }

    fn local(&mut self, tid: u32, object: u64) -> Result<u64, Error> {
        if object == 0 {
            return Ok(0);
        }
        self.ensure(tid, 1)?;
        let id = self.fresh(1)?;
        self.threads
            .get_mut(&tid)
            .unwrap()
            .last_mut()
            .unwrap()
            .locals
            .insert(id, object);
        Ok(id)
    }

    fn global(&mut self, object: u64) -> Result<u64, Error> {
        if object == 0 {
            return Ok(0);
        }
        if self.globals.len() >= MAX_GLOBALS {
            return Err(exhausted());
        }
        self.globals.try_reserve(1).map_err(|_| exhausted())?;
        let id = self.fresh(2)?;
        self.globals.insert(id, object);
        Ok(id)
    }

    fn top(&self, tid: u32) -> Option<Kind> {
        Some(self.threads.get(&tid)?.last()?.kind)
    }

    fn remove_frame(&mut self, tid: u32) -> Result<(), Error> {
        let frame = self
            .threads
            .get_mut(&tid)
            .and_then(Vec::pop)
            .ok_or_else(|| Error::JniContext("missing JNI reference frame".into()))?;
        self.reserved -= frame.reserved;
        self.frames -= 1;
        Ok(())
    }

    #[cfg(test)]
    fn detach(&mut self, tid: u32, pending: bool) -> Result<(), Error> {
        self.check_detach(tid, pending)?;
        self.release_thread(tid);
        Ok(())
    }
    pub(super) fn check_detach(&self, tid: u32, pending: bool) -> Result<(), Error> {
        // ART Runtime::DetachCurrentThread checks the managed stack before
        // Thread::Destroy dispatches an uncaught exception.
        if self
            .threads
            .get(&tid)
            .is_some_and(|frames| frames.iter().any(|frame| frame.kind == Kind::Native))
        {
            return Err(Error::GuestAbort(
                "cannot detach a thread with active JNI native frames".into(),
            ));
        }
        if pending {
            return Err(Error::JniContext(
                "thread detach needs uncaught exception dispatch".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn release_thread(&mut self, tid: u32) {
        let Some(frames) = self.threads.remove(&tid) else {
            return;
        };
        self.frames -= frames.len();
        for frame in frames {
            self.reserved -= frame.reserved;
        }
    }

    pub(super) fn resolve_global(&self, handle: u64) -> Result<u64, Error> {
        self.globals.get(&handle).copied().ok_or_else(invalid)
    }

    fn lookup(&self, tid: u32, id: u64) -> Result<u64, Error> {
        if let Some(&value) = self.globals.get(&id) {
            return Ok(value);
        }
        self.threads
            .get(&tid)
            .and_then(|frames| {
                frames
                    .iter()
                    .rev()
                    .find_map(|frame| frame.locals.get(&id).copied())
            })
            .ok_or_else(invalid)
    }
}

fn handle(id: u64) -> bool {
    id >> 48 == PREFIX >> 48
}

// Rust callers can lend a VM object directly. Only registered objects
// qualify, never a guest data pointer, jmethodID or jfieldID.
pub(crate) fn resolve(e: &Engine, id: u64) -> Result<u64, Error> {
    if handle(id) {
        e.jni_state.refs.lookup(e.current_tid, id)
    } else if crate::java::is_reference_or_null(e, id) {
        Ok(id)
    } else {
        Err(invalid())
    }
}

pub(crate) fn native_frame<T>(
    e: &mut Engine,
    run: impl FnOnce(&mut Engine) -> Result<T, Error>,
) -> Result<T, Error> {
    let tid = e.current_tid;
    e.jni_state.refs.push(tid, Kind::Native, 16)?;
    let result = run(e);
    // A failing guest can leave explicit frames open or stop on another
    // thread. Only unwind frames created within this native entry.
    let store = &mut e.jni_state.refs;
    while store.top(tid) == Some(Kind::Explicit) {
        store.remove_frame(tid)?;
    }
    if store.top(tid) != Some(Kind::Native) {
        return Err(Error::JniContext("lost JNI native reference frame".into()));
    }
    store.remove_frame(tid)?;
    if store.threads[&tid].is_empty() {
        store.threads.remove(&tid);
    }
    result
}

fn reference_op(e: &mut Engine, slot: u32) -> Result<(), Error> {
    let value = e.arg(0)?;
    let tid = e.current_tid;
    if matches!(slot, 19 | 26) {
        let capacity = value as i32;
        if capacity < 0 {
            return e.set_ret(u64::from(u32::MAX));
        }
        let store = &mut e.jni_state.refs;
        if slot == 19 {
            store.root(tid)?;
            store.push(tid, Kind::Explicit, capacity as usize)?;
        } else if capacity > 0 {
            store.ensure(tid, capacity as usize)?;
        }
        return e.set_ret(0);
    }
    let object = resolve(e, value)?;
    let store = &mut e.jni_state.refs;
    let result = match slot {
        20 => {
            if store.top(tid) != Some(Kind::Explicit) {
                return Err(Error::JniContext(
                    "PopLocalFrame without PushLocalFrame".into(),
                ));
            }
            store.remove_frame(tid)?;
            store.local(tid, object)?
        }
        21 => store.global(object)?,
        22 => {
            if value != 0 && store.globals.remove(&value).is_none() {
                return Err(invalid());
            }
            return Ok(());
        }
        23 => {
            if store.globals.contains_key(&value) {
                return Err(invalid());
            }
            // ART leaves a valid reference from an outer frame alone.
            if let Some(frame) = store.threads.get_mut(&tid).and_then(|v| v.last_mut()) {
                frame.locals.remove(&value);
            }
            return Ok(());
        }
        24 => u64::from(object == resolve(e, e.arg(1)?)?),
        25 => store.local(tid, object)?,
        232 => {
            if value == 0 {
                0
            } else if store.globals.contains_key(&value) {
                2
            } else {
                1
            }
        }
        _ => return Err(Error::UnsupportedJni(slot)),
    };
    e.set_ret(result)
}

// Only fixed jobject arguments are translated here. Do not mistake primitive
// bits, IDs or buffer addresses for references. Invocation arguments in the
// three calling conventions are decoded separately from the method descriptor.
fn inputs(slot: u32) -> &'static [u32] {
    match slot {
        11 | 32 | 64..=93 => &[0, 1],
        104 | 154 | 174 => &[0, 2],
        172 => &[1, 2],
        10 | 13..=14 | 27..=63 | 94..=162 | 164..=166 | 168..=171 | 173 | 183..=218 | 220..=221 => {
            &[0]
        }
        _ => &[],
    }
}

fn returns_object(slot: u32) -> bool {
    matches!(slot, 6 | 10 | 15 | 27..=31 | 34..=36 | 64..=66 | 95 | 114..=116 | 145 | 163 | 167 | 172 | 173 | 175..=182)
}

pub(super) fn call(e: &mut Engine, slot: u32, guest: bool) -> Result<(), Error> {
    if matches!(slot, 19..=26 | 232) {
        return reference_op(e, slot);
    }
    let mut replacements = [None; 2];
    for (&index, change) in inputs(slot).iter().zip(&mut replacements) {
        let value = e.arg(index)?;
        if handle(value) {
            *change = Some((crate::reg_x(index + 1), value, resolve(e, value)?));
        }
    }
    for &(reg, _, object) in replacements.iter().flatten() {
        e.uc.reg_write(reg, object)?;
    }
    let result = super::dispatch(e, slot);
    for &(reg, handle, _) in replacements.iter().flatten() {
        e.uc.reg_write(reg, handle)?;
    }
    result?;
    let tid = e.current_tid;
    if returns_object(slot)
        && (guest
            || matches!(
                e.jni_state.refs.top(tid),
                Some(Kind::Explicit | Kind::Native)
            ))
    {
        let object = resolve(e, e.reg(0)?)?;
        let local = e.jni_state.refs.local(tid, object)?;
        e.set_ret(local)?;
    }
    Ok(())
}

#[cfg(test)]
mod detach_tests {
    use super::*;

    #[test]
    fn detach_reclaims_only_the_selected_threads_locals_and_reservations() {
        let mut store = Store::default();
        let other = store.local(2, 42).unwrap();
        let global = store.global(42).unwrap();
        let root = store.local(1, 42).unwrap();
        store.ensure(1, 3).unwrap();
        store.push(1, Kind::Explicit, 7).unwrap();
        let inner = store.local(1, 43).unwrap();
        store.push(1, Kind::Explicit, 0).unwrap();
        assert_eq!((store.frames, store.reserved), (4, 12));

        store.detach(1, false).unwrap();
        assert!(!store.threads.contains_key(&1));
        store.detach(1, false).unwrap();
        assert_eq!((store.frames, store.reserved), (1, 1));
        assert_eq!(store.lookup(2, other).unwrap(), 42);
        assert_eq!(store.lookup(2, global).unwrap(), 42);

        let fresh = store.local(1, 42).unwrap();
        assert_eq!(store.lookup(1, fresh).unwrap(), 42);
        assert_eq!(store.lookup(1, global).unwrap(), 42);
        for id in [root, inner] {
            assert!(matches!(
                store.lookup(1, id),
                Err(Error::InvalidJavaObject(_))
            ));
        }
        store.detach(1, false).unwrap();
        store.detach(2, false).unwrap();
        assert_eq!((store.frames, store.reserved), (0, 0));
    }

    #[test]
    fn detach_rejects_a_native_frame_even_under_explicit_frames_without_unwinding() {
        let mut store = Store::default();
        let root = store.local(1, 10).unwrap();
        store.push(1, Kind::Native, 16).unwrap();
        let native = store.local(1, 11).unwrap();
        store.push(1, Kind::Explicit, 3).unwrap();
        let inner = store.local(1, 12).unwrap();
        assert!(matches!(store.detach(1, true), Err(Error::GuestAbort(_))));
        assert_eq!((store.frames, store.reserved), (3, 20));
        assert_eq!(store.lookup(1, root).unwrap(), 10);
        assert_eq!(store.lookup(1, native).unwrap(), 11);
        assert_eq!(store.lookup(1, inner).unwrap(), 12);
        assert!(store.top(1) == Some(Kind::Explicit));
        store.remove_frame(1).unwrap();
        assert!(matches!(store.detach(1, false), Err(Error::GuestAbort(_))));
        assert!(store.top(1) == Some(Kind::Native));
        store.remove_frame(1).unwrap();
        store.detach(1, false).unwrap();
        assert_eq!((store.frames, store.reserved), (0, 0));
    }
}
