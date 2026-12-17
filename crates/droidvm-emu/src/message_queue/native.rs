//! Android 16 `android_os_MessageQueue.cpp`:96–100,138,207–220.
//! VM-local queue ownership and coalesced wake readiness only. Handles
//! are opaque, never guest memory addresses. No blocking or fd callbacks.
use crate::{Engine, Error};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

const PREFIX: u64 = 0x001b_0000_0000_0000;
const LIMIT: u64 = (1 << 48) - 1;

#[derive(Default)]
pub(crate) struct Queues {
    next: u64,
    threads: HashMap<u32, Arc<AtomicBool>>,
    handles: HashMap<u64, Arc<AtomicBool>>,
}
fn invalid() -> Error {
    Error::InvalidJavaObject("unknown native message queue".into())
}

impl Queues {
    #[cfg(test)]
    pub(crate) fn holds_thread(&self, tid: u32) -> bool {
        self.threads.contains_key(&tid)
    }

    pub(crate) fn thread_exit(&mut self, tid: u32) {
        self.threads.remove(&tid);
    }
    fn get(&self, id: u64) -> Result<&AtomicBool, Error> {
        self.handles.get(&id).map(AsRef::as_ref).ok_or_else(invalid)
    }
}

impl Engine {
    /// Acquire a native queue for the calling thread, sharing its wake state.
    pub fn new_native_message_queue(&mut self) -> Result<u64, Error> {
        let q = &mut self.native_queues;
        if q.next >= LIMIT {
            return Err(Error::InvalidJavaObject(
                "native queue handles exhausted".into(),
            ));
        }
        let looper = q.threads.entry(self.current_tid).or_default();
        q.next += 1;
        let id = PREFIX | q.next;
        q.handles.insert(id, Arc::clone(looper));
        Ok(id)
    }
    /// Drop the queue reference while preserving the thread's Looper.
    pub fn destroy_native_message_queue(&mut self, id: u64) -> Result<(), Error> {
        self.native_queues.handles.remove(&id).ok_or_else(invalid)?;
        Ok(())
    }
    /// Signal a queue, including a queue owned by a different thread.
    pub fn wake_native_message_queue(&self, id: u64) -> Result<(), Error> {
        self.native_queues.get(id)?.store(true, Ordering::Release);
        Ok(())
    }
    /// Drain the pending wake condition without polling other event sources.
    pub fn drain_queue_wake(&self, id: u64) -> Result<bool, Error> {
        Ok(self.native_queues.get(id)?.swap(false, Ordering::AcqRel))
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn queue_lifetime_does_not_reset_thread_looper() {
        let mut e = Engine::new().unwrap();
        let a = e.new_native_message_queue().unwrap();
        let b = e.new_native_message_queue().unwrap();
        assert_ne!(a, b);
        assert!(!e.drain_queue_wake(a).unwrap());
        e.wake_native_message_queue(a).unwrap();
        e.wake_native_message_queue(b).unwrap();
        assert!(e.drain_queue_wake(b).unwrap());
        assert!(!e.drain_queue_wake(a).unwrap());
        e.wake_native_message_queue(a).unwrap();
        e.destroy_native_message_queue(a).unwrap();
        e.destroy_native_message_queue(b).unwrap();
        assert!(e.destroy_native_message_queue(a).is_err());
        assert!(e.wake_native_message_queue(b).is_err());
        let c = e.new_native_message_queue().unwrap();
        assert_ne!(c, a);
        assert!(e.drain_queue_wake(c).unwrap());
    }
    #[test]
    fn thread_release_preserves_live_handles_but_not_a_reused_tid() {
        let mut e = Engine::new().unwrap();
        let main = e.new_native_message_queue().unwrap();
        let tid = e.current_tid;
        e.current_tid = tid + 1;
        let worker = e.new_native_message_queue().unwrap();
        let weak = Arc::downgrade(&e.native_queues.handles[&worker]);
        e.current_tid = tid;
        e.wake_native_message_queue(worker).unwrap();
        assert!(!e.drain_queue_wake(main).unwrap());
        e.native_queues.thread_exit(tid + 1);
        e.current_tid = tid + 1;
        let fresh = e.new_native_message_queue().unwrap();
        assert!(!e.drain_queue_wake(fresh).unwrap());
        assert!(e.drain_queue_wake(worker).unwrap());
        e.destroy_native_message_queue(worker).unwrap();
        assert!(weak.upgrade().is_none());
    }
}
