//! Android 16 bionic `__cxa_thread_atexit_impl.cpp` and linker DSO counters.
//! The guest owns the ABI-visible list. Record ownership independently so a
//! corrupt head cannot cause an unrelated heap allocation to be released.
use crate::{heap, tls, Engine, Error};
use std::collections::HashMap;

const HEAD: u64 = 232;
const NODE_SIZE: u64 = 32;

struct Node {
    thread: u64,
    words: [u64; 4],
    running: bool,
}

// The loader keeps all installed images resident. Each non-null cookie
// with at least one pending or running destructor holds one extra DSO
// reference. The raw cookie (including its tag) is the counter key.
struct Pin {
    base: u64,
    count: u32,
}

#[derive(Default)]
pub(crate) struct Store {
    nodes: HashMap<u64, Node>,
    heads: HashMap<u64, u64>,
    pins: HashMap<u64, Pin>,
}

impl Store {
    pub(crate) fn owns(&self, pointer: u64) -> bool {
        self.nodes.contains_key(&pointer)
    }
}

fn invalid() -> Error {
    Error::Scheduler("inconsistent thread-local destructor list".into())
}

fn head(e: &Engine, thread: u64) -> Result<u64, Error> {
    let slot = thread.checked_add(HEAD).ok_or_else(invalid)?;
    let actual = e.read_u64(slot)?;
    if actual != e.pthreads.dtors.heads.get(&thread).copied().unwrap_or(0) {
        return Err(invalid());
    }
    Ok(actual)
}

pub(crate) fn register(e: &mut Engine) -> Result<(), Error> {
    let thread = tls::current_thread(e)?;
    if let Some(child) = e.pthreads.children.get(&thread) {
        if child.tid != e.current_tid || child.exited || !child.started {
            return Err(invalid());
        }
        if child
            .exiting
            .as_ref()
            .is_some_and(|exit| !exit.in_thread_locals())
        {
            return Err(Error::Scheduler(
                "registration after C++ thread finalization".into(),
            ));
        }
    } else if e.current_tid != e.process_id || thread != tls::MAIN_THREAD {
        return Err(invalid());
    }
    let function = e.reg(0)?;
    let argument = e.reg(1)?;
    let cookie = e.reg(2)?;
    let next = head(e, thread)?;
    let module = if cookie == 0 {
        None
    } else {
        let base = e
            .containing_library(cookie)
            .ok_or_else(|| Error::GuestAbort("thread-local destructor DSO unknown".into()))?;
        Some(base)
    };
    let store = &mut e.pthreads.dtors;
    let exhausted = |_| Error::Allocation("C++ thread destructor registry exhausted".into());
    store.nodes.try_reserve(1).map_err(exhausted)?;
    store.heads.try_reserve(1).map_err(exhausted)?;
    if module.is_some() {
        store.pins.try_reserve(1).map_err(exhausted)?;
    }
    let pointer = heap::allocate(e, NODE_SIZE)?
        .ok_or_else(|| Error::Allocation("C++ thread destructor allocation failed".into()))?;
    let words = [function, argument, cookie, next];
    let publish = (|| {
        for (i, word) in words.iter().enumerate() {
            e.write_u64(pointer + 8 * i as u64, *word)?;
        }
        e.write_u64(thread + HEAD, pointer)
    })();
    if let Err(error) = publish {
        heap::release(e, pointer)?;
        return Err(error);
    }
    let store = &mut e.pthreads.dtors;
    if let Some(base) = module {
        // Each counter is bounded by the total number of live heap blocks.
        store
            .pins
            .entry(cookie)
            .or_insert(Pin { base, count: 0 })
            .count += 1;
    }
    store.nodes.insert(
        pointer,
        Node {
            thread,
            words,
            running: false,
        },
    );
    store.heads.insert(thread, pointer);
    e.set_ret(0)
}

pub(super) fn pop(e: &mut Engine, thread: u64) -> Result<Option<(u64, u64, u64)>, Error> {
    let pointer = head(e, thread)?;
    if pointer == 0 {
        return Ok(None);
    }
    let node = e.pthreads.dtors.nodes.get(&pointer).ok_or_else(invalid)?;
    if node.thread != thread || node.running {
        return Err(invalid());
    }
    for (i, &word) in node.words.iter().enumerate() {
        if e.read_u64(pointer + 8 * i as u64)? != word {
            return Err(invalid());
        }
    }
    let [pc, argument, _, next] = node.words;
    if pc == 0 || pc % 4 != 0 {
        return Err(Error::GuestAbort(
            "invalid C++ thread destructor address".into(),
        ));
    }
    // Unlink before transferring control. The callback may register more.
    e.write_u64(thread + HEAD, next)?;
    let store = &mut e.pthreads.dtors;
    if next == 0 {
        store.heads.remove(&thread);
    } else {
        store.heads.insert(thread, next);
    }
    store.nodes.get_mut(&pointer).unwrap().running = true;
    Ok(Some((pointer, pc, argument)))
}

pub(super) fn complete(e: &mut Engine, thread: u64, pointer: u64) -> Result<(), Error> {
    let store = &e.pthreads.dtors;
    let node = store.nodes.get(&pointer).ok_or_else(invalid)?;
    if node.thread != thread || !node.running {
        return Err(invalid());
    }
    let cookie = node.words[2];
    if e.read_u64(pointer + 16)? != cookie {
        return Err(invalid());
    }
    if cookie != 0 {
        let pin = store.pins.get(&cookie).ok_or_else(invalid)?;
        if pin.count == 0 || e.containing_library(cookie) != Some(pin.base) {
            return Err(invalid());
        }
        let pins = &mut e.pthreads.dtors.pins;
        let pin = pins.get_mut(&cookie).unwrap();
        pin.count -= 1;
        if pin.count == 0 {
            pins.remove(&cookie);
        }
    }
    e.pthreads.dtors.nodes.remove(&pointer);
    heap::release(e, pointer)
}

#[cfg(test)]
mod tests;
