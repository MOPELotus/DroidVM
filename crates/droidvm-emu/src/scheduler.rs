//! Bounded ready-context rotation for native threads.
//! Unicorn contexts preserve CPU state, while process mappings intentionally remain shared.
use crate::{Engine, Error, RegisterARM64};
use std::cell::Cell;
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};
use unicorn_engine::{Context, Unicorn};

pub(crate) const QUANTUM: usize = 10_000;
// Bound total host sleep per entry, separately from the guest instruction budget.
const IDLE_LIMIT: Duration = Duration::from_secs(5);
const MAX_READY: usize = 256; // VM resource bound, not an Android process/thread limit.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Wait {
    Mutex(u64),
    Monitor(u64),
    Object(u64),
    Notified(u64),
    Once(u64),
    Cond(u64),
    Join(u64),
    Guard(u64),
    /// A relative sleep that expires on its own deadline.
    Sleep(i128),
}

#[derive(Default)]
pub(crate) struct Ready {
    queue: VecDeque<(u32, Context, Option<Wait>)>,
    blocked: VecDeque<(u32, Context, Wait)>,
    // Only one active wait per TID. The outcome of a condition wait must
    // survive blocking again during the mandatory (untimed) mutex relock.
    deadlines: HashMap<u32, i128>,
    timed_out: HashMap<u32, Wait>,
    retry: Option<Wait>,
    spare: Option<Context>,
    clear_stub: u64,
}

#[derive(Clone, Default)]
pub(crate) struct ResumeGate {
    pending: Rc<Cell<Option<(u64, u64)>>>,
    idle: Rc<Cell<Duration>>,
}
pub(crate) enum ResumeEvent {
    Guest,
    ClearExclusive,
    Resume(u64),
}
impl ResumeGate {
    pub(crate) fn event(&self, address: u64) -> ResumeEvent {
        if let Some((stub, target)) = self.pending.get() {
            if address == stub {
                return ResumeEvent::ClearExclusive;
            }
            if address == stub + 4 {
                self.pending.set(None);
                return ResumeEvent::Resume(target);
            }
        }
        ResumeEvent::Guest
    }
    // The caller is about to block or exit. A sleeping thread with a deadline
    // can make progress even if there is no other runnable context.
    fn await_runnable(&self, ready: &mut Ready, active: Option<(u32, Wait)>) -> Result<(), Error> {
        while let Some(&next) = ready.deadlines.values().min() {
            let now = crate::cond_deadline::now()?;
            ready.expire(now)?;
            if let Some((tid, key)) = active {
                if ready.deadlines.get(&tid).is_some_and(|&end| end <= now) {
                    ready.deadlines.remove(&tid);
                    ready.timed_out.insert(tid, key);
                    break;
                }
            }
            if ready.has_ready() {
                break;
            }
            let left = IDLE_LIMIT.saturating_sub(self.idle.get());
            if left.is_zero() {
                return Err(Error::Scheduler(
                    "wait deadline exceeds remaining idle budget".into(),
                ));
            }
            if next <= now {
                return Err(Error::Scheduler(
                    "expired timer has no matching waiter".into(),
                ));
            }
            let nanos = (next - now).min(left.as_nanos() as i128);
            let start = Instant::now();
            std::thread::sleep(Duration::from_nanos(nanos as u64));
            self.idle
                .set(self.idle.get().saturating_add(start.elapsed()));
        }
        Ok(())
    }
    pub(crate) fn park(&self, e: &mut Engine, key: Wait, address: u64) -> Result<u64, Error> {
        self.await_runnable(&mut e.scheduler, Some((e.current_tid, key)))?;
        if e.scheduler.timed_out.get(&e.current_tid) == Some(&key) {
            // The deadline passed before we switched out. Replay only the
            // expired import, never the mutex relock of a timed-out condition.
            e.scheduler.retry = Some(key);
            return Ok(address);
        }
        if !e.scheduler.has_ready() {
            return Err(match key {
                Wait::Mutex(p) => Error::ThreadBlocked(p),
                Wait::Monitor(p) => Error::MonitorBlocked(p),
                Wait::Object(p) | Wait::Notified(p) => Error::ObjectWaitBlocked(p),
                Wait::Once(p) => Error::OnceBlocked(p),
                Wait::Cond(p) => Error::CondBlocked(p),
                Wait::Join(p) => Error::JoinBlocked(p),
                Wait::Guard(p) => Error::GuardBlocked(p),
                Wait::Sleep(nanos) => Error::SleepBlocked(nanos),
            });
        }
        e.java_methods.check_thread_switch()?;
        // Keep the original import and argument registers. A wake is permission
        // to compete again, not ownership or a successful initializer return.
        e.uc.reg_write(RegisterARM64::PC, address)?;
        let monitor = matches!(key, Wait::Object(_) | Wait::Monitor(_));
        if monitor {
            crate::jni::monitor_state(e, Some(key))?;
        }
        if let Err(err) = e.scheduler.park(&e.uc, &mut e.current_tid, key) {
            if monitor {
                crate::jni::monitor_state(e, None)?;
            }
            return Err(err);
        }
        self.resume(e)
    }
    pub(crate) fn exit(&self, e: &mut Engine) -> Result<u64, Error> {
        e.java_methods.check_thread_switch()?;
        self.await_runnable(&mut e.scheduler, None)?;
        let Some((next, context, retry)) = e.scheduler.queue.front() else {
            return Err(Error::Scheduler(
                "last runnable child exited while peers were blocked".into(),
            ));
        };
        e.uc.context_restore(context)?;
        e.current_tid = *next;
        e.scheduler.retry = *retry;
        e.scheduler.spare = e.scheduler.queue.pop_front().map(|(_, context, _)| context);
        self.resume(e)
    }
    pub(crate) fn rotate(&self, e: &mut Engine) -> Result<u64, Error> {
        e.scheduler.poll_timers()?;
        if !e.scheduler.has_ready() {
            return Ok(e.uc.reg_read(RegisterARM64::PC)?);
        }
        e.java_methods.check_thread_switch()?;
        e.scheduler.rotate(&e.uc, &mut e.current_tid)?;
        self.resume(e)
    }
    fn resume(&self, e: &mut Engine) -> Result<u64, Error> {
        e.cpu_clock.finish()?;
        e.cpu_clock.begin(e.current_tid)?;
        let target = e.uc.reg_read(RegisterARM64::PC)?;
        if e.scheduler.clear_stub == 0 {
            e.scheduler.clear_stub = e.words_stub(&[0xd503_3f5f, 0xd420_0000])?;
            // CLREX; private stop
        }
        let stub = e.scheduler.clear_stub;
        self.pending.set(Some((stub, target)));
        Ok(stub)
    }
}
impl Ready {
    fn park(&mut self, uc: &Unicorn<'_, ()>, active: &mut u32, key: Wait) -> Result<(), Error> {
        if self.queue.is_empty() {
            return Err(Error::Scheduler("blocked with no runnable thread".into()));
        }
        self.blocked
            .try_reserve(1)
            .map_err(|_| Error::Scheduler("wait queue allocation failed".into()))?;
        self.rotate(uc, active)?;
        let (tid, context, _) = self.queue.pop_back().expect("outgoing context");
        self.blocked.push_back((tid, context, key));
        Ok(())
    }
    pub(crate) fn monitor_retry(&mut self) -> Option<u64> {
        let Wait::Monitor(object) = self.retry? else {
            return None;
        };
        self.retry = None;
        Some(object)
    }

    pub(crate) fn object_retry(&mut self, tid: u32) -> Option<(u64, bool)> {
        let key = self.retry?;
        let (Wait::Object(object) | Wait::Notified(object) | Wait::Monitor(object)) = key else {
            return None;
        };
        self.retry = None;
        Some((object, self.take_timeout(tid, key)))
    }

    pub(crate) fn has_deadline(&self, tid: u32) -> bool {
        self.deadlines.contains_key(&tid)
    }

    #[cfg(test)]
    pub(crate) fn waiting_for_monitor(&self, tid: u32) -> bool {
        self.blocked
            .iter()
            .any(|(t, _, w)| *t == tid && matches!(w, Wait::Monitor(_)))
            || self
                .queue
                .iter()
                .any(|(t, _, w)| *t == tid && matches!(w, Some(Wait::Monitor(_))))
    }

    pub(crate) fn is_retry(&self, key: Wait) -> bool {
        self.retry == Some(key)
    }
    pub(crate) fn take_retry(&mut self, key: Wait) -> bool {
        self.retry.take_if(|w| *w == key).is_some()
    }
    pub(crate) fn arm(&mut self, tid: u32, deadline: i128) {
        self.deadlines.insert(tid, deadline);
    }
    pub(crate) fn has_timers(&self) -> bool {
        !self.deadlines.is_empty()
    }
    pub(crate) fn take_timeout(&mut self, tid: u32, key: Wait) -> bool {
        if self.timed_out.get(&tid) != Some(&key) {
            return false;
        }
        self.timed_out.remove(&tid);
        true
    }
    pub(crate) fn poll_timers(&mut self) -> Result<(), Error> {
        if self.has_timers() {
            self.expire(crate::cond_deadline::now()?)?;
        }
        Ok(())
    }
    fn expire(&mut self, now: i128) -> Result<(), Error> {
        // Expire specific TIDs, in wait-queue order. Another waiter on the
        // same mutex or condition may have a different (or no) deadline.
        while let Some(index) = self.blocked.iter().position(|(tid, _, key)| {
            matches!(
                key,
                Wait::Cond(_)
                    | Wait::Mutex(_)
                    | Wait::Object(_)
                    | Wait::Notified(_)
                    | Wait::Sleep(_)
            ) && self.deadlines.get(tid).is_some_and(|&end| end <= now)
        }) {
            let key = self.blocked[index].2;
            let tid = self.dequeue(index)?;
            self.timed_out.insert(tid, key);
        }
        Ok(())
    }
    pub(crate) fn reserve_wakes(&mut self, count: usize) -> Result<(), Error> {
        self.queue
            .try_reserve(count.min(self.blocked.len()))
            .map_err(|_| Error::Scheduler("wake queue allocation failed".into()))
    }
    fn dequeue(&mut self, index: usize) -> Result<u32, Error> {
        self.reserve_wakes(1)?;
        let (tid, context, key) = self.blocked.remove(index).expect("matching waiter");
        self.deadlines.remove(&tid);
        self.queue.push_back((tid, context, Some(key)));
        Ok(tid)
    }
    // A monitor entrant has already left the wait set. A second interrupt
    // there sets the flag for the next operation without cancelling entry.
    pub(crate) fn interrupt_wait(&mut self, tid: u32) -> Result<(), Error> {
        if let Some(index) = self
            .blocked
            .iter()
            .position(|(t, _, w)| *t == tid && matches!(w, Wait::Object(_) | Wait::Notified(_)))
        {
            self.dequeue(index)?;
        }
        Ok(())
    }

    /// True when at least one thread is parked on `key`.
    pub(crate) fn has_waiter(&self, key: Wait) -> bool {
        self.blocked.iter().any(|(_, _, w)| *w == key)
    }
    pub(crate) fn wake_one(&mut self, key: Wait) -> Result<(), Error> {
        if let Some(index) = self.blocked.iter().position(|(_, _, w)| *w == key) {
            self.dequeue(index)?;
        }
        Ok(())
    }
    // ART Monitor::Notify prepends one waiter to the wake set. NotifyAll
    // appends the wait set in order. Deadlines remain live until signalled.
    pub(crate) fn notify_object(&mut self, object: u64, all: bool) -> Result<(), Error> {
        self.poll_timers()?;
        self.mark_notified(object, all);
        Ok(())
    }

    pub(crate) fn mark_notified(&mut self, object: u64, all: bool) {
        while let Some(index) = self
            .blocked
            .iter()
            .position(|(_, _, w)| *w == Wait::Object(object))
        {
            let (tid, context, _) = self.blocked.remove(index).expect("matching object waiter");
            let notified = (tid, context, Wait::Notified(object));
            if all {
                self.blocked.push_back(notified);
            } else {
                self.blocked.push_front(notified);
                break;
            }
        }
    }

    // The caller polls timers and reserves both wakes before releasing ownership.
    pub(crate) fn release_monitor(&mut self, object: u64) -> Result<(), Error> {
        self.wake_one(Wait::Notified(object))?;
        self.wake_one(Wait::Monitor(object))
    }

    pub(crate) fn wake_all(&mut self, key: Wait) -> Result<(), Error> {
        while self.blocked.iter().any(|(_, _, w)| *w == key) {
            self.wake_one(key)?;
        }
        Ok(())
    }
    pub(crate) fn is_blocked(&self, tid: u32) -> bool {
        self.blocked.iter().any(|(blocked, _, _)| *blocked == tid)
    }
    pub(crate) fn has_ready(&self) -> bool {
        !self.queue.is_empty()
    }
    pub(crate) fn cancel(&mut self, tid: u32) {
        self.queue.retain(|&(id, _, _)| id != tid);
        self.deadlines.remove(&tid);
        self.timed_out.remove(&tid);
    }
    // Each context belongs exclusively to this engine.
    pub(crate) fn enqueue(&mut self, active: u32, tid: u32, context: Context) -> Result<(), Error> {
        if tid == 0
            || tid == active
            || self.queue.iter().any(|(id, _, _)| *id == tid)
            || self.blocked.iter().any(|(id, _, _)| *id == tid)
        {
            return Err(Error::Scheduler("duplicate or invalid ready TID".into()));
        }
        if self.queue.len() + self.blocked.len() >= MAX_READY {
            return Err(Error::Scheduler("ready context resource limit".into()));
        }
        self.queue
            .try_reserve(1)
            .map_err(|_| Error::Scheduler("ready queue allocation failed".into()))?;
        self.queue.push_back((tid, context, None));
        Ok(())
    }
    pub(crate) fn rotate(&mut self, uc: &Unicorn<'_, ()>, active: &mut u32) -> Result<(), Error> {
        let Some((next_id, next, _)) = self.queue.front() else {
            return Ok(());
        };
        if *next_id == *active || *active == 0 {
            return Err(Error::Scheduler(
                "active context also appears in ready queue".into(),
            ));
        }
        let outgoing = if let Some(mut spare) = self.spare.take() {
            if let Err(error) = uc.context_save(&mut spare) {
                self.spare = Some(spare);
                return Err(error.into());
            }
            spare
        } else {
            uc.context_init()?
        };
        if let Err(error) = uc.context_restore(next) {
            let rollback = uc.context_restore(&outgoing);
            self.spare = Some(outgoing);
            rollback?;
            return Err(error.into());
        }
        let (next_id, saved_next, retry) = self.queue.pop_front().expect("front checked above");
        self.queue.push_back((*active, outgoing, self.retry.take()));
        self.retry = retry;
        self.spare = Some(saved_next);
        *active = next_id;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Engine, Module, RegisterARM64, TLS_BASE};
    fn child_context(e: &mut Engine, pc: u64) -> Context {
        let main = e.uc.context_init().unwrap();
        crate::tls::install_test_context(e, 2);
        let stack = e.alloc_data(65536, 16).unwrap();
        e.uc.reg_write(RegisterARM64::SP, stack + 65536).unwrap();
        e.uc.reg_write(RegisterARM64::PC, pc).unwrap();
        let child = e.uc.context_init().unwrap();
        e.uc.context_restore(&main).unwrap();
        e.current_tid = 1;
        child
    }
    #[test]
    fn raw_futex_wake_resumes_the_waiting_svc_after_a_peer_changes_the_word() {
        let mut e = Engine::new().unwrap();
        let shared = e.alloc_data(8, 4).unwrap();
        e.write_u64(shared, 7).unwrap();
        e.uc.reg_write(RegisterARM64::X20, shared).unwrap();
        let peer = e
            .words_stub(&[
                0x5280_0103, // mov w3,#8
                0xb900_0283, // str w3,[x20]
                0xaa14_03e0, // mov x0,x20
                0xd280_1021, // mov x1,#129 (FUTEX_WAKE_PRIVATE)
                0xd280_0022, // mov x2,#1
                0xd280_0c48, // mov x8,#98
                0xd400_0001, // svc #0
                0xb900_0680, // str w0,[x20,#4]
                0x1400_0000, // b .
            ])
            .unwrap();
        let child = child_context(&mut e, peer);
        e.scheduler.enqueue(1, 2, child).unwrap();
        let base = e
            .words_stub(&[
                0xaa14_03e0, // mov x0,x20
                0xd280_1001, // mov x1,#128 (FUTEX_WAIT_PRIVATE)
                0xd280_00e2, // mov x2,#7
                0xd280_0003, // mov x3,#0
                0xd280_0c48, // mov x8,#98
                0xd400_0001, // svc #0
                0xaa00_03f3, // mov x19,x0
                0xd280_00c0,
                0xf2a0_0020,
                0xd65f_03c0,
            ])
            .unwrap();
        e.export("JNI_OnLoad", base);
        let module = Module {
            name: "futex.so".into(),
            base,
            size: 40,
        };
        e.run_onload_with_budget(&module, QUANTUM * 5).unwrap();
        assert_eq!(e.current_tid, 1);
        assert_eq!(e.reg(19).unwrap(), 0);
        assert_eq!(e.read_u64(shared).unwrap(), 0x0000_0001_0000_0008);
        assert!(e.scheduler.blocked.is_empty());
        assert!(e.scheduler.retry.is_none());
    }

    #[test]
    fn detach_wakes_one_waiter_per_monitor_in_final_release_order() {
        use crate::{jni, RegisterARM64};
        let mut e = Engine::new().unwrap();
        jni::start_main(&mut e).unwrap();
        let env = jni::install_env(&mut e).unwrap().0;
        let a = e.new_string("a").unwrap();
        let b = e.new_string("b").unwrap();
        for object in [a, b, a] {
            e.set_ret(env).unwrap();
            e.uc.reg_write(RegisterARM64::X1, object).unwrap();
            jni::guest_call(&mut e, 217).unwrap();
        }
        for (tid, object) in [(2, a), (3, b), (4, a)] {
            e.scheduler.blocked.push_back((
                tid,
                e.uc.context_init().unwrap(),
                Wait::Monitor(object),
            ));
        }
        // The last release of B precedes the last release of A.
        crate::java::monitor::detach(&mut e, false).unwrap();
        let woken: Vec<_> = e
            .scheduler
            .queue
            .iter()
            .map(|(tid, _, retry)| (*tid, *retry))
            .collect();
        assert_eq!(
            woken,
            [(3, Some(Wait::Monitor(b))), (2, Some(Wait::Monitor(a)))]
        );
        assert!(e.scheduler.is_blocked(4));
    }

    #[test]
    fn object_notifications_wait_for_release_and_preserve_wake_set_order() {
        let e = Engine::new().unwrap();
        let mut ready = Ready::default();
        let object = Wait::Object(7);
        let monitor = Wait::Monitor(7);
        for (tid, key) in [
            (1, object),
            (2, monitor),
            (3, Wait::Object(8)),
            (4, object),
            (5, object),
            (6, monitor),
            (7, object),
        ] {
            ready
                .blocked
                .push_back((tid, e.uc.context_init().unwrap(), key));
        }
        ready.notify_object(7, false).unwrap();
        ready.notify_object(7, false).unwrap();
        ready.notify_object(7, true).unwrap();
        assert!(!ready.has_ready());
        for expected in [2, 4, 5, 6] {
            ready.reserve_wakes(2).unwrap();
            ready.release_monitor(7).unwrap();
            assert_eq!(ready.queue.len(), expected);
        }
        assert_eq!(
            ready
                .queue
                .iter()
                .map(|(tid, _, _)| *tid)
                .collect::<Vec<_>>(),
            [4, 2, 1, 6, 5, 7]
        );
        assert_eq!(ready.blocked.len(), 1);
        assert!(ready.is_blocked(3));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn object_deadlines_survive_notification_until_release_and_retry_once() {
        let e = Engine::new().unwrap();
        let mut ready = Ready::default();
        for tid in 1..=3 {
            ready
                .blocked
                .push_back((tid, e.uc.context_init().unwrap(), Wait::Object(7)));
            ready.arm(tid, if tid == 1 { 0 } else { i128::MAX });
        }
        ready.notify_object(7, false).unwrap();
        assert_eq!(ready.timed_out.get(&1), Some(&Wait::Object(7)));
        assert_eq!(ready.blocked.front().unwrap().0, 2);
        ready.notify_object(7, true).unwrap();
        ready.arm(2, 0);
        ready.poll_timers().unwrap();
        assert_eq!(ready.timed_out.get(&2), Some(&Wait::Notified(7)));
        ready.reserve_wakes(2).unwrap();
        ready.release_monitor(7).unwrap();
        assert!(!ready.has_timers());
        for tid in 1..=3 {
            let (id, _, retry) = ready.queue.pop_front().unwrap();
            assert_eq!(id, tid);
            ready.retry = retry;
            assert_eq!(ready.monitor_retry(), None);
            assert_eq!(ready.object_retry(tid), Some((7, tid != 3)));
            assert_eq!(ready.object_retry(tid), None);
        }
        assert!(ready.timed_out.is_empty());
        ready.retry = Some(Wait::Monitor(7));
        assert_eq!(ready.object_retry(3), Some((7, false)));
        ready.retry = Some(Wait::Cond(7));
        assert_eq!(ready.object_retry(3), None);
        assert!(ready.take_retry(Wait::Cond(7)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn active_object_timeout_does_not_replay_a_later_wait() {
        let mut e = Engine::new().unwrap();
        let gate = ResumeGate::default();
        let tid = e.current_tid;
        e.scheduler.arm(tid, 0);
        assert_eq!(gate.park(&mut e, Wait::Object(7), 0x4000).unwrap(), 0x4000);
        assert_eq!(e.scheduler.object_retry(tid), Some((7, true)));
        assert!(matches!(
            gate.park(&mut e, Wait::Object(7), 0x4000),
            Err(Error::ObjectWaitBlocked(7))
        ));
    }

    #[test]
    fn deadline_removes_only_its_waiter_and_broadcast_cancels_the_rest() {
        let engine = Engine::new().unwrap();
        let mut ready = Ready::default();
        let key = Wait::Cond(0x1234);
        for tid in 1..=4 {
            ready
                .blocked
                .push_back((tid, engine.uc.context_init().unwrap(), key));
        }
        ready.arm(1, 99);
        ready.arm(3, 10);
        ready.arm(4, 20);
        ready.expire(9).unwrap();
        assert!(!ready.has_ready());
        ready.expire(10).unwrap();
        assert_eq!(ready.queue.front().unwrap().0, 3);
        assert_eq!(ready.blocked.front().unwrap().0, 1);
        ready.wake_all(key).unwrap();
        assert!(!ready.has_timers());
        ready.expire(999).unwrap();
        assert_eq!(ready.queue.len(), 4);
        for tid in 1..=4 {
            assert_eq!(ready.take_timeout(tid, key), tid == 3);
            assert!(!ready.take_timeout(tid, key));
        }
    }

    #[test]
    fn timed_mutex_expiration_preserves_wake_order_and_cancels_signalled_deadlines() {
        let e = Engine::new().unwrap();
        let mut ready = Ready::default();
        let mutex = Wait::Mutex(0x1234);
        let cond = Wait::Cond(0x5678);
        for (tid, key) in [(1, mutex), (2, mutex), (3, cond), (4, mutex)] {
            ready
                .blocked
                .push_back((tid, e.uc.context_init().unwrap(), key));
        }
        ready.arm(1, 100);
        ready.arm(2, 10);
        ready.arm(3, 10);
        ready.expire(10).unwrap();
        ready.wake_one(mutex).unwrap();
        ready.expire(101).unwrap();
        assert_eq!(
            ready
                .queue
                .iter()
                .map(|(tid, _, retry)| (*tid, *retry))
                .collect::<Vec<_>>(),
            [(2, Some(mutex)), (3, Some(cond)), (1, Some(mutex))]
        );
        assert_eq!(ready.blocked.len(), 1);
        assert_eq!(ready.blocked.front().unwrap().0, 4);
        assert!(!ready.has_timers());
        assert!(!ready.take_timeout(1, mutex));
        assert!(!ready.take_timeout(2, Wait::Mutex(0x4321)));
        assert!(!ready.take_timeout(2, Wait::Cond(0x1234)));
        assert!(ready.take_timeout(2, mutex));
        assert!(!ready.take_timeout(2, mutex));
        assert!(ready.take_timeout(3, cond));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn active_timed_mutex_replays_once_and_can_wait_again_after_timeout() {
        let mut e = Engine::new().unwrap();
        let gate = ResumeGate::default();
        let key = Wait::Mutex(0x1000);
        let tid = e.current_tid;
        e.scheduler.arm(tid, 0);
        assert_eq!(gate.park(&mut e, key, 0x4000).unwrap(), 0x4000);
        assert_eq!(e.current_tid, tid);
        assert!(e.scheduler.take_retry(key));
        assert!(e.scheduler.take_timeout(tid, key));
        assert!(!e.scheduler.has_timers());
        assert!(matches!(
            gate.park(&mut e, key, 0x4000),
            Err(Error::ThreadBlocked(0x1000))
        ));
        assert!(!e.scheduler.is_retry(key));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn expired_condition_does_not_replay_the_untimed_mutex_relock() {
        let mut e = Engine::new().unwrap();
        let gate = ResumeGate::default();
        let cond = Wait::Cond(0x1000);
        let mutex = Wait::Mutex(0x2000);
        let tid = e.current_tid;
        e.scheduler.arm(tid, 0);
        gate.park(&mut e, cond, 0x4000).unwrap();
        assert!(e.scheduler.take_retry(cond));
        // A relock with no runnable owner must really block, even though
        // the preceding timed wait has a result pending on this same TID.
        assert!(matches!(
            gate.park(&mut e, mutex, 0x4000),
            Err(Error::ThreadBlocked(0x2000))
        ));
        assert!(!e.scheduler.take_timeout(tid, mutex));
        assert!(e.scheduler.take_timeout(tid, cond));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn exhausted_idle_budget_is_a_host_failure_and_never_a_guest_timeout() {
        let mut ready = Ready::default();
        let gate = ResumeGate::default();
        gate.idle.set(IDLE_LIMIT);
        ready.arm(1, i128::MAX);
        assert!(matches!(
            gate.await_runnable(&mut ready, Some((1, Wait::Cond(8)))),
            Err(Error::Scheduler(_))
        ));
        assert!(ready.has_timers());
        assert!(!ready.take_timeout(1, Wait::Cond(8)));
        ready.arm(1, 0);
        gate.await_runnable(&mut ready, Some((1, Wait::Cond(8))))
            .unwrap();
        assert!(ready.take_timeout(1, Wait::Cond(8)));
        assert!(!ready.has_timers());
    }

    #[cfg(target_os = "linux")]
    fn guest_timeout_with_idle_or_spinning_peer(condition: bool) {
        use crate::{clocks, cond_deadline};
        for (spin, realtime) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut e = Engine::new().unwrap();
            let wall = Duration::from_millis(1_600_000_000_998);
            let mono = Duration::from_millis(1_998);
            e.configure_clock(wall, mono).unwrap();
            let cond = e.alloc_data(48, 8).unwrap();
            let mutex = e.alloc_data(40, 8).unwrap();
            let ts = e.alloc_data(16, 8).unwrap();
            e.write_u32(mutex, 1).unwrap();
            let (import, first, second) = match (condition, realtime) {
                (true, true) => ("pthread_cond_timedwait", cond, mutex),
                (true, false) => ("pthread_cond_timedwait_monotonic_np", cond, mutex),
                (false, true) => ("pthread_mutex_timedlock", mutex, ts),
                (false, false) => ("pthread_mutex_timedlock_monotonic_np", mutex, ts),
            };
            let wait = e.import_stub(import).unwrap();
            for (reg, value) in [
                (RegisterARM64::X19, first),
                (RegisterARM64::X20, second),
                (RegisterARM64::X21, ts),
                (RegisterARM64::X22, wait),
            ] {
                e.uc.reg_write(reg, value).unwrap();
            }
            if spin {
                let pc = e.words_stub(&[0x1400_0000]).unwrap();
                let child = child_context(&mut e, pc);
                e.scheduler.enqueue(1, 2, child).unwrap();
            }
            let base = e
                .words_stub(&[
                    0xa9bf_7bfd,
                    0xaa13_03e0,
                    0xaa14_03e1,
                    0xaa15_03e2, // save LR, args
                    0xd63f_02c0,
                    0xaa00_03f7, // blr x22, preserve result in x23
                    0xd280_00c0,
                    0xf2a0_0020,
                    0xa8c1_7bfd,
                    0xd65f_03c0,
                ])
                .unwrap();
            e.export("JNI_OnLoad", base);
            let module = Module {
                name: "deadline.so".into(),
                base,
                size: 40,
            };
            clocks::set_errno(&mut e, 77).unwrap();
            let end = cond_deadline::now().unwrap() + 5_000_000;
            let absolute = if realtime { wall } else { mono } + Duration::from_millis(5);
            e.write_u64(ts, absolute.as_secs()).unwrap();
            e.write_u64(ts + 8, u64::from(absolute.subsec_nanos()))
                .unwrap();
            e.run_onload(&module).unwrap();
            assert!(cond_deadline::now().unwrap() >= end);
            assert_eq!(e.current_tid, 1);
            assert_eq!(e.uc.reg_read(RegisterARM64::X23).unwrap(), 110);
            assert_eq!(e.read_u64(cond).unwrap(), 0);
            if condition {
                assert_eq!(e.read_u64(mutex).unwrap(), 1); // reacquired
            } else {
                // NonPI::NormalMutexLock leaves the contended state in
                // place when the waiter times out. The owner still holds it.
                assert_eq!(e.read_u64(mutex).unwrap(), 2);
            }
            assert!(!e.scheduler.has_timers());
            assert!(e.scheduler.timed_out.is_empty());
            assert!(e.scheduler.blocked.is_empty());
            assert_eq!(
                e.read(clocks::errno_cell(&e).unwrap(), 4).unwrap(),
                77_u32.to_le_bytes()
            );
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_timed_wait_relocks_after_expiration_with_idle_or_spinning_peer() {
        guest_timeout_with_idle_or_spinning_peer(true);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn guest_timed_mutex_expires_with_idle_or_spinning_peer() {
        guest_timeout_with_idle_or_spinning_peer(false);
    }

    #[test]
    fn rotation_preserves_general_system_and_vector_state_and_shares_process_memory() {
        let mut e = Engine::new().unwrap();
        let memory = e.alloc_data(8, 8).unwrap();
        let registers = [
            RegisterARM64::X0,
            RegisterARM64::X18,
            RegisterARM64::X30,
            RegisterARM64::SP,
            RegisterARM64::PC,
            RegisterARM64::TPIDR_EL0,
            RegisterARM64::NZCV,
            RegisterARM64::FPCR,
            RegisterARM64::FPSR,
        ];
        let first = [
            11,
            12,
            13,
            0x1000,
            0x2000,
            TLS_BASE,
            0xa000_0000,
            0x0040_0000,
            0x0800_0000,
        ];
        let second = [
            21,
            22,
            23,
            0x3000,
            0x4000,
            TLS_BASE + 128,
            0x5000_0000,
            0x0080_0000,
            0x10,
        ];
        for (r, v) in registers.iter().zip(first) {
            e.uc.reg_write(*r, v).unwrap();
        }
        e.uc.reg_write_long(RegisterARM64::Q0, &[0x11; 16]).unwrap();
        e.uc.reg_write_long(RegisterARM64::Q31, &[0x12; 16])
            .unwrap();
        let main = e.uc.context_init().unwrap();
        for (r, v) in registers.iter().zip(second) {
            e.uc.reg_write(*r, v).unwrap();
        }
        e.uc.reg_write_long(RegisterARM64::Q0, &[0x21; 16]).unwrap();
        e.uc.reg_write_long(RegisterARM64::Q31, &[0x22; 16])
            .unwrap();
        let child = e.uc.context_init().unwrap();
        e.uc.context_restore(&main).unwrap();
        e.scheduler.enqueue(1, 2, child).unwrap();
        for round in 0..20 {
            e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
            let expected = if round % 2 == 0 { second } else { first };
            for (r, v) in registers.iter().zip(expected) {
                assert_eq!(e.uc.reg_read(*r).unwrap(), v);
            }
            let tag = if e.current_tid == 2 { 0x21 } else { 0x11 };
            assert_eq!(&*e.uc.reg_read_long(RegisterARM64::Q0).unwrap(), &[tag; 16]);
            assert_eq!(
                &*e.uc.reg_read_long(RegisterARM64::Q31).unwrap(),
                &[tag + 1; 16]
            );
            assert_eq!(e.read_u64(memory).unwrap(), round);
            e.write_u64(memory, round + 1).unwrap();
        }
        assert_eq!(e.current_tid, 1);
        assert_eq!(e.scheduler.queue.len(), 1);
    }
    fn wait_for_child(e: &mut Engine, signal: bool) -> Module {
        let flag = e.alloc_data(8, 8).unwrap();
        e.uc.reg_write(RegisterARM64::X20, flag).unwrap();
        let child_pc = e
            .words_stub(if signal {
                &[0x5280_0029, 0xb900_0289, 0x1400_0000] // flag=1; spin
            } else {
                &[0x1400_0000]
            })
            .unwrap();
        let child = child_context(e, child_pc);
        e.scheduler.enqueue(e.current_tid, 2, child).unwrap();
        let base = e
            .words_stub(&[
                0xa9bf_7bfd,
                0xb940_0289,
                0x34ff_ffe9, // save LR; poll flag until nonzero
                0xd280_00c0,
                0xf2a0_0020,
                0xa8c1_7bfd,
                0xd65f_03c0,
            ])
            .unwrap();
        e.export("JNI_OnLoad", base);
        Module {
            name: "ready-contexts.so".into(),
            base,
            size: 28,
        }
    }
    #[test]
    fn suspended_managed_call_cannot_transfer_its_caller_to_a_child() {
        let mut e = Engine::new().unwrap();
        let module = wait_for_child(&mut e, true);
        let gate = ResumeGate::default();
        e.java_methods.set_test_execution_depth(1);
        let pc = e.uc.reg_read(RegisterARM64::PC).unwrap();
        let blocked =
            |r: Result<u64, Error>| assert!(matches!(r, Err(Error::JavaLinkingUnavailable(_))));
        blocked(gate.park(&mut e, Wait::Mutex(42), 0x999));
        blocked(gate.exit(&mut e));
        blocked(gate.rotate(&mut e));
        assert_eq!(e.uc.reg_read(RegisterARM64::PC).unwrap(), pc);
        assert_eq!(e.current_tid, 1);
        assert_eq!(e.scheduler.queue.front().unwrap().0, 2);
        assert!(e.scheduler.blocked.is_empty());
        assert!(matches!(
            e.run_onload_with_budget(&module, QUANTUM * 4),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(e.current_tid, 1);
        assert_eq!(e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap(), TLS_BASE);
        e.java_methods.set_test_execution_depth(0);
        e.run_onload_with_budget(&module, QUANTUM * 4).unwrap();
        assert_eq!(e.current_tid, 1);
    }

    #[test]
    fn native_round_robin_runs_child_and_resumes_polling_main_with_its_own_tp_and_stack() {
        let mut e = Engine::new().unwrap();
        let module = wait_for_child(&mut e, true);
        let sp = e.uc.reg_read(RegisterARM64::SP).unwrap();
        e.run_onload_with_budget(&module, QUANTUM * 4).unwrap();
        assert_eq!(e.current_tid, 1);
        assert_eq!(e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap(), TLS_BASE);
        assert_eq!(e.uc.reg_read(RegisterARM64::SP).unwrap(), sp);
        assert_eq!(
            e.read_u64(e.uc.reg_read(RegisterARM64::X20).unwrap())
                .unwrap(),
            1
        );
        assert!(e.scheduler.has_ready()); // Child is still spinning, not falsely marked exited.
    }
    #[test]
    fn total_instruction_budget_is_shared_across_contexts_and_hooks_are_removed_on_timeout() {
        let mut e = Engine::new().unwrap();
        let module = wait_for_child(&mut e, false);
        let budget = QUANTUM * 3 + 17;
        assert!(
            matches!(e.run_onload_with_budget(&module, budget), Err(Error::Timeout(n)) if n==budget)
        );
        assert_eq!(e.current_tid, 2);
        assert_eq!(e.scheduler.queue.front().unwrap().0, 1);
        assert!(!e
            .uc
            .reg_read(RegisterARM64::TPIDR_EL0)
            .unwrap()
            .eq(&TLS_BASE));
        // The execution hook has been removed: a separate one-instruction run progresses.
        let code = e.words_stub(&[0xd280_00e0]).unwrap();
        e.uc.emu_start(code, code + 4, 0, 1).unwrap();
        assert_eq!(e.reg(0).unwrap(), 7);
    }
    #[test]
    fn invalid_ready_id_does_not_publish_and_an_empty_queue_does_not_touch_the_cpu() {
        let mut e = Engine::new().unwrap();
        e.uc.reg_write(RegisterARM64::X0, 77).unwrap();
        e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
        assert_eq!(e.reg(0).unwrap(), 77);
        for id in [0, 1] {
            assert!(e
                .scheduler
                .enqueue(1, id, e.uc.context_init().unwrap())
                .is_err());
            assert!(!e.scheduler.has_ready());
        }
        e.scheduler
            .enqueue(1, 2, e.uc.context_init().unwrap())
            .unwrap();
        assert!(e
            .scheduler
            .enqueue(1, 2, e.uc.context_init().unwrap())
            .is_err());
        assert_eq!(e.scheduler.queue.len(), 1);
    }
    #[test]
    fn host_import_at_quantum_boundary_is_dispatched_exactly_once_after_resume() {
        let mut e = Engine::new().unwrap();
        let output = e.alloc_data(8, 8).unwrap();
        let function = e.import_stub("pthread_key_create").unwrap();
        e.uc.reg_write(RegisterARM64::X20, function).unwrap();
        e.uc.reg_write(RegisterARM64::X23, output).unwrap();
        let child_pc = e.words_stub(&[0x1400_0000]).unwrap();
        let child = child_context(&mut e, child_pc);
        e.scheduler.enqueue(1, 2, child).unwrap();
        let mut words = vec![0xa9bf_7bfd, 0xaa17_03e0]; // save LR, x0=output
        words.resize(QUANTUM - 1, 0xd503_201f);
        words.extend_from_slice(&[
            0xd63f_0280,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ]);
        let base = e.words_stub(&words).unwrap();
        e.export("JNI_OnLoad", base);
        e.run_onload_with_budget(
            &Module {
                name: "quantum-import.so".into(),
                base,
                size: (words.len() * 4) as u64,
            },
            QUANTUM * 3,
        )
        .unwrap();
        assert_eq!(e.read(output, 4).unwrap(), 0x8000_0000_u32.to_le_bytes());
        e.uc.reg_write(RegisterARM64::X0, output).unwrap();
        e.uc.reg_write(RegisterARM64::X1, 0).unwrap();
        crate::tsd::call(&mut e, "pthread_key_create").unwrap();
        assert_eq!(e.read(output, 4).unwrap(), 0x8000_0001_u32.to_le_bytes());
    }
    #[test]
    fn switching_contexts_invalidates_exclusive_reservation_even_when_memory_value_is_restored() {
        let mut e = Engine::new().unwrap();
        let memory = e.alloc_data(8, 8).unwrap();
        e.uc.reg_write(RegisterARM64::X20, memory).unwrap();
        e.uc.reg_write(RegisterARM64::X21, 9).unwrap();
        let child_pc = e
            .words_stub(&[0xd280_0029, 0xf900_0289, 0xf900_029f, 0x1400_0000])
            .unwrap();
        let child = child_context(&mut e, child_pc);
        e.scheduler.enqueue(1, 2, child).unwrap();
        let mut words = vec![0xa9bf_7bfd, 0xc85f_7e89]; // save LR; LDXR x9,[x20]
        words.resize(QUANTUM, 0xd503_201f);
        words.extend_from_slice(&[
            0xc81a_7e95,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ]);
        let base = e.words_stub(&words).unwrap();
        e.export("JNI_OnLoad", base);
        e.run_onload_with_budget(
            &Module {
                name: "exclusive-switch.so".into(),
                base,
                size: (words.len() * 4) as u64,
            },
            QUANTUM * 3,
        )
        .unwrap();
        assert_ne!(e.uc.reg_read(RegisterARM64::X26).unwrap(), 0);
        assert_eq!(e.read_u64(memory).unwrap(), 0);
    }

    // Shared fixture: synchronization object at +0, entry points at +40/+48,
    // initialized value at +56 and number of once callers that returned at +64.
    fn run_contenders(e: &mut Engine, shared: u64, child: &[u32], parent: &[u32]) {
        let routine = e.words_stub(child).unwrap();
        e.import_stub("pthread_create").unwrap();
        for _ in 0..2 {
            let out = e.alloc_data(8, 8).unwrap();
            for (i, value) in [out, 0, routine, shared].into_iter().enumerate() {
                e.uc.reg_write(crate::reg_x(i as u32), value).unwrap();
            }
            e.dispatch_host_import("pthread_create").unwrap();
            assert_eq!(e.reg(0).unwrap(), 0);
        }
        e.uc.reg_write(RegisterARM64::X19, shared).unwrap();
        let mut words = vec![0xa9bf_7bfd];
        words.extend_from_slice(parent);
        words.extend([0xd280_00c0, 0xf2a0_0020, 0xa8c1_7bfd, 0xd65f_03c0]);
        let base = e.words_stub(&words).unwrap();
        e.export("JNI_OnLoad", base);
        let module = Module {
            name: "native-wait.so".into(),
            base,
            size: words.len() as u64 * 4,
        };
        e.run_onload_with_budget(&module, QUANTUM * 14).unwrap();
        assert_eq!(e.current_tid, 1);
        assert!(e.scheduler.blocked.is_empty());
        assert_eq!(e.scheduler.queue.len(), 2);
    }

    fn run_mutex_contenders(timed: bool) {
        let mut e = Engine::new().unwrap();
        let shared = e.alloc_data(88, 8).unwrap();
        let import = if timed {
            // A distant absolute monotonic deadline at shared+72. Both
            // wakeups should cancel their timers before the deadline.
            e.configure_clock(Duration::ZERO, Duration::ZERO).unwrap();
            e.write_u64(shared + 72, i64::MAX as u64).unwrap();
            "pthread_mutex_timedlock_monotonic_np"
        } else {
            "pthread_mutex_lock"
        };
        let lock = e.import_stub(import).unwrap();
        let unlock = e.import_stub("pthread_mutex_unlock").unwrap();
        e.write_u64(shared + 40, lock).unwrap();
        e.write_u64(shared + 48, unlock).unwrap();
        e.set_ret(shared).unwrap();
        e.dispatch_host_import("pthread_mutex_lock").unwrap();
        run_contenders(
            &mut e,
            shared,
            &[
                0xaa00_03f3,
                0x9101_2261, // add x1, x19, #72 (ignored by ordinary lock)
                0xf940_1674,
                0xd63f_0280, // lock(shared[, deadline])
                0x3500_0000, // cbnz w0, . (never count a failed lock)
                0xf940_1e69,
                0x9100_0529,
                0xf900_1e69, // ++count
                0xaa13_03e0,
                0xf940_1a74,
                0xd63f_0280,
                0x1400_0000, // unlock; spin
            ],
            &[
                0xb940_0269,
                0x7100_093f,
                0x54ff_ffc1, // wait for contended
                0xaa13_03e0,
                0xf940_1a74,
                0xd63f_0280, // unlock
                0xf940_1e69,
                0xf100_093f,
                0x54ff_ffc1, // wait for both increments
            ],
        );
        assert_eq!(e.read_u64(shared).unwrap(), 0);
        assert_eq!(e.read_u64(shared + 56).unwrap(), 2);
        assert!(!e.scheduler.has_timers());
        assert!(e.scheduler.timed_out.is_empty());
    }

    #[test]
    fn native_mutex_two_waiters_replay_lock_and_propagate_wake_after_owner_releases() {
        run_mutex_contenders(false);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn native_timed_mutex_wakeup_retries_lock_and_propagates_to_next_waiter() {
        run_mutex_contenders(true);
    }

    #[test]
    fn native_once_waiters_share_a_single_initializer_across_quantum_and_wake_all() {
        let mut e = Engine::new().unwrap();
        let shared = e.alloc_data(72, 8).unwrap();
        let once = e.import_stub("pthread_once").unwrap();
        let init = e
            .words_stub(&[
                0x5282_ee09,
                0x7100_0529,
                0x54ff_ffe1, // force a switch inside the callback
                0xf940_1e69,
                0x9100_0529,
                0xf900_1e69,
                0xd65f_03c0,
            ])
            .unwrap();
        e.write_u64(shared + 40, once).unwrap();
        e.write_u64(shared + 48, init).unwrap();
        run_contenders(
            &mut e,
            shared,
            &[
                0xaa00_03f3,
                0xf940_1a61,
                0xf940_1674,
                0xd63f_0280, // once(control, init)
                0xf940_2269,
                0x9100_0529,
                0xf900_2269,
                0x1400_0000, // ++returned; spin
            ],
            &[
                0xaa13_03e0,
                0xf940_1a61,
                0xf940_1674,
                0xd63f_0280,
                0xf940_2269,
                0xf100_093f,
                0x54ff_ffc1,
            ],
        );
        assert_eq!(e.read_u64(shared).unwrap(), 2);
        assert_eq!(e.read_u64(shared + 56).unwrap(), 1);
        assert_eq!(e.read_u64(shared + 64).unwrap(), 2);
    }
    #[test]
    fn cond_broadcast_releases_then_relocks_once_per_waiter_even_under_contention() {
        let mut e = Engine::new().unwrap();
        let shared = e.alloc_data(128, 8).unwrap();
        for (off, name) in [
            (88, "pthread_mutex_lock"),
            (96, "pthread_cond_wait"),
            (104, "pthread_mutex_unlock"),
            (112, "pthread_cond_broadcast"),
        ] {
            let stub = e.import_stub(name).unwrap();
            e.write_u64(shared + off, stub).unwrap();
        }
        // cond at +0, mutex at +48. Both children must park and release
        // before the parent can broadcast while holding the lock itself.
        run_contenders(
            &mut e,
            shared,
            &[
                0xaa00_03f3,
                0x9100_c260,
                0xf940_2e74,
                0xd63f_0280, // lock(mutex)
                0xaa13_03e0,
                0x9100_c261,
                0xf940_3274,
                0xd63f_0280, // wait(cond,mutex)
                0xf940_3e69,
                0x9100_0529,
                0xf900_3e69, // ++completed
                0x9100_c260,
                0xf940_3674,
                0xd63f_0280,
                0x1400_0000, // unlock; spin
            ],
            &[
                0xb940_0669,
                0x7100_093f,
                0x54ff_ffc1, // waiters == 2
                0x9100_c260,
                0xf940_2e74,
                0xd63f_0280, // lock
                0xaa13_03e0,
                0xf940_3a74,
                0xd63f_0280, // broadcast
                0xb940_3269,
                0x7100_093f,
                0x54ff_ffc1, // wait for mutex contention
                0x9100_c260,
                0xf940_3674,
                0xd63f_0280, // unlock
                0xf940_3e69,
                0xf100_093f,
                0x54ff_ffc1, // wait for completed == 2
            ],
        );
        assert_eq!(e.read_u64(shared).unwrap(), 4); // sequence 4, waiters 0
        assert_eq!(e.read_u64(shared + 48).unwrap(), 0);
        assert_eq!(e.read_u64(shared + 120).unwrap(), 2);
    }

    #[test]
    fn native_guard_release_wakes_both_children_and_skips_second_construction() {
        let mut e = Engine::new().unwrap();
        let shared = e.alloc_data(72, 8).unwrap();
        let acquire = e.import_stub("__cxa_guard_acquire").unwrap();
        let release = e.import_stub("__cxa_guard_release").unwrap();
        e.write_u64(shared + 40, acquire).unwrap();
        e.write_u64(shared + 48, release).unwrap();
        e.set_ret(shared).unwrap();
        e.dispatch_host_import("__cxa_guard_acquire").unwrap();
        assert_eq!(e.reg(0).unwrap(), 1);
        run_contenders(
            &mut e,
            shared,
            &[
                0xaa00_03f3,
                0xf940_1674,
                0xd63f_0280, // acquire
                0x3500_0000, // nonzero result here would spin instead of completing
                0xf940_2269,
                0x9100_0529,
                0xf900_2269,
                0x1400_0000,
            ],
            &[
                0xb940_0269,
                0x7108_013f,
                0x54ff_ffc1, // wait for state 0x200
                0xaa13_03e0,
                0xf940_1a74,
                0xd63f_0280, // release
                0xf940_2269,
                0xf100_093f,
                0x54ff_ffc1,
            ],
        );
        assert_eq!(e.read_u64(shared).unwrap(), 1);
        assert_eq!(e.read_u64(shared + 64).unwrap(), 2);
    }
}
