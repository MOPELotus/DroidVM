//! Exit continuations run as native guest calls. Each dispatch advances
//! exactly one callback or terminates the current CPU context.
use super::{cxx, ALT, SHADOW};
use crate::{
    extra_stacks, pthread_cleanup,
    scheduler::{ResumeGate, Wait},
    thread_list, tls, tsd, Engine, Error, RegisterARM64,
};

const OPEN: u32 = 0;
const EXITED: u32 = 1;
const JOINED: u32 = 2;
const DETACHED: u32 = 3;
const ESRCH: u64 = 3;
const EINVAL: u64 = 22;
const EDEADLK: u64 = 35;

// Android 16 bionic pthread_exit.cpp: retain the original result across
// C++ callbacks and only publish it once the per-thread list is drained.
pub(super) enum Exit {
    ThreadLocals { result: u64, active: Option<u64> },
    Handlers,
    Keys(tsd::Cleanup),
}

impl Exit {
    pub(super) fn in_thread_locals(&self) -> bool {
        matches!(self, Self::ThreadLocals { .. })
    }

    fn next(&mut self, e: &mut Engine, thread: u64) -> Result<Option<(u64, u64)>, Error> {
        loop {
            match self {
                Self::ThreadLocals { result, active } => {
                    if let Some(pointer) = active.take() {
                        cxx::complete(e, thread, pointer)?;
                    }
                    if let Some((pointer, pc, arg)) = cxx::pop(e, thread)? {
                        *active = Some(pointer);
                        return Ok(Some((pc, arg)));
                    }
                    e.write_u64(thread + 112, *result)?;
                    *self = Self::Handlers;
                }
                Self::Handlers => {
                    if let Some(callback) = pthread_cleanup::next(e)? {
                        return Ok(Some(callback));
                    }
                    *self = Self::Keys(tsd::Cleanup::default());
                }
                Self::Keys(keys) => return keys.next(e),
            }
        }
    }
}

fn state(e: &Engine, p: u64) -> Result<u32, Error> {
    Ok(u32::from_le_bytes(e.read(p + 80, 4)?.try_into().unwrap()))
}

fn invalid() -> Error {
    Error::Scheduler("inconsistent native thread lifecycle".into())
}

pub(super) fn reap(e: &mut Engine, p: u64) -> Result<(), Error> {
    let m = &e.pthreads.children.get(&p).ok_or_else(invalid)?.primary;
    let (base, size) = (m.base, m.size);
    thread_list::remove(e, p)?;
    // A user stack is not part of the primary mapping. Never use mutable
    // guest-supplied mmap fields to choose memory for host unmapping.
    e.uc.mem_unmap(base, size)?;
    e.pthreads.children.remove(&p);
    Ok(())
}

pub(crate) fn join(e: &mut Engine) -> Result<(), Error> {
    let p = e.reg(0)?;
    if p == tls::current_thread(e)? {
        return e.set_ret(EDEADLK);
    }
    if thread_list::find(e, p, "pthread_join")?.is_none() {
        return e.set_ret(ESRCH);
    }
    let retry = e.scheduler.take_retry(Wait::Join(p));
    match state(e, p)? {
        OPEN | EXITED if !retry => e.write_u32(p + 80, JOINED)?,
        JOINED if retry => {}
        JOINED | DETACHED => return e.set_ret(EINVAL),
        _ => return Err(invalid()),
    }
    if e.read(p + 16, 4)? != [0; 4] {
        return Err(Error::JoinBlocked(p));
    }
    if !e
        .pthreads
        .children
        .get(&p)
        .is_some_and(|child| child.exited)
    {
        return Err(invalid());
    }
    let out = e.reg(1)?;
    if out != 0 {
        e.write_u64(out, e.read_u64(p + 112)?)?;
    }
    reap(e, p)?;
    e.set_ret(0)
}

pub(crate) fn detach(e: &mut Engine) -> Result<(), Error> {
    let p = e.reg(0)?;
    if thread_list::find(e, p, "pthread_detach")?.is_none() {
        return e.set_ret(ESRCH);
    }
    match state(e, p)? {
        OPEN => e.write_u32(p + 80, DETACHED)?,
        EXITED => {
            if !e
                .pthreads
                .children
                .get(&p)
                .is_some_and(|child| child.exited)
            {
                return Err(invalid());
            }
            e.write_u32(p + 80, JOINED)?;
            reap(e, p)?;
        }
        JOINED | DETACHED => return e.set_ret(EINVAL),
        _ => return Err(invalid()),
    }
    e.set_ret(0)
}

pub(crate) fn exit(e: &mut Engine, gate: &ResumeGate, returning: bool) -> Result<u64, Error> {
    e.java_methods.check_thread_switch()?;
    if e.current_tid == e.process_id || crate::jni::is_attached(e) {
        return Err(Error::Scheduler(
            "main or managed thread exit is unsupported".into(),
        ));
    }
    let p = tls::current_thread(e)?;
    let child = e.pthreads.children.get_mut(&p).ok_or_else(invalid)?;
    if child.tid != e.current_tid
        || !child.started
        || child.exited
        || returning != child.exiting.is_some()
    {
        return Err(invalid());
    }
    let mut exit = match child.exiting.take() {
        Some(exit) => exit,
        None => Exit::ThreadLocals {
            result: e.reg(0)?,
            active: None,
        },
    };
    if let Some((pc, arg)) = exit.next(e, p)? {
        e.pthreads.children.get_mut(&p).unwrap().exiting = Some(exit);
        e.uc.reg_write(RegisterARM64::X30, e.pthreads.cleanup_return)?;
        e.set_ret(arg)?;
        return Ok(pc);
    }
    finish_record(e, p)?;
    gate.exit(e)
}

pub(super) fn exit_managed(e: &mut Engine, p: u64) -> Result<(), Error> {
    if tls::current_thread(e)? != p || crate::jni::is_attached(e) || state(e, p)? != DETACHED {
        return Err(invalid());
    }
    let mut exit = Exit::ThreadLocals {
        result: 0,
        active: None,
    };
    if exit.next(e, p)?.is_some() {
        return Err(Error::Scheduler(
            "native exit callbacks on a Java-started thread".into(),
        ));
    }
    finish_record(e, p)
}

fn finish_record(e: &mut Engine, p: u64) -> Result<(), Error> {
    let base = e.pthreads.children[&p].primary.base;
    let status = state(e, p)?;
    if !matches!(status, OPEN | JOINED | DETACHED) {
        return Err(invalid());
    }
    extra_stacks::release_alternate(e, p, base + ALT)?;
    if status == OPEN {
        e.write_u32(p + 80, EXITED)?;
    }
    e.write(p + 152, &[1])?;
    e.signal_masks.set(e.current_tid, u64::MAX);
    extra_stacks::release_shadow(e, base + SHADOW)?;
    e.signal_masks.remove(e.current_tid);
    e.thread_names.remove(e.current_tid);
    e.native_queues.thread_exit(e.current_tid);
    if status == DETACHED {
        // No clear_child_tid write when the record is unmapped at exit.
        reap(e, p)?;
    } else {
        e.write_u32(p + 16, 0)?;
        e.pthreads.children.get_mut(&p).unwrap().exited = true;
        e.scheduler.wake_all(Wait::Join(p))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    mod cxx_exit;
    use super::*;
    use crate::{scheduler::QUANTUM, Module};
    use unicorn_engine::uc_error;

    fn spawn(e: &mut Engine, attr: u64, routine: u64, arg: u64) -> u64 {
        let out = e.alloc_data(8, 8).unwrap();
        e.import_stub("pthread_create").unwrap();
        for (i, v) in [out, attr, routine, arg].into_iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32), v).unwrap();
        }
        e.dispatch_host_import("pthread_create").unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        e.read_u64(out).unwrap()
    }
    fn run(e: &mut Engine, code: &[u32]) -> Result<(), Error> {
        let mut words = vec![0xa9bf_7bfd];
        words.extend_from_slice(code);
        words.extend([0xd280_00c0, 0xf2a0_0020, 0xa8c1_7bfd, 0xd65f_03c0]);
        let base = e.words_stub(&words)?;
        e.export("JNI_OnLoad", base);
        let m = Module {
            name: "join.so".into(),
            base,
            size: words.len() as u64 * 4,
        };
        e.run_onload_with_budget(&m, QUANTUM * 6)
    }
    fn join_guest(e: &mut Engine, p: u64, out: u64) -> Result<(), Error> {
        let join = e.import_stub("pthread_join")?;
        for (i, x) in [(19, p), (20, join), (21, out)] {
            e.uc.reg_write(crate::reg_x(i), x)?;
        }
        // pthread_join(child, out); a nonzero result spins to timeout.
        run(e, &[0xaa13_03e0, 0xaa15_03e1, 0xd63f_0280, 0x3500_0000])
    }
    fn wait_for_signal(e: &mut Engine, flag: u64) {
        e.uc.reg_write(RegisterARM64::X19, flag).unwrap();
        run(e, &[0xf940_0269, 0xb4ff_ffe9]).unwrap();
    }
    fn unmapped(e: &Engine, p: u64) {
        assert!(matches!(
            e.read(p, 1),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }
    #[test]
    fn native_queue_survives_the_guest_threads_last_reference() {
        let mut e = Engine::new().unwrap();
        let main = e.new_native_message_queue().unwrap();
        let ret = e.words_stub(&[0xd65f_03c0]).unwrap();
        let child = spawn(&mut e, 0, ret, 0);
        let tid = e.pthreads.children[&child].tid;
        e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
        assert_eq!(e.current_tid, tid);
        let queue = e.new_native_message_queue().unwrap();
        e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
        assert_eq!(e.current_tid, e.process_id);
        assert!(e.native_queues.holds_thread(tid));
        e.wake_native_message_queue(queue).unwrap();
        join_guest(&mut e, child, 0).unwrap();
        assert!(!e.native_queues.holds_thread(tid));
        assert!(e.native_queues.holds_thread(e.process_id));
        assert!(!e.drain_queue_wake(main).unwrap());
        assert!(e.drain_queue_wake(queue).unwrap());
        e.destroy_native_message_queue(queue).unwrap();
        assert!(e.drain_queue_wake(queue).is_err());
    }
    #[test]
    fn parent_joins_before_native_child_runs_and_reaps_once() {
        let mut e = Engine::new().unwrap();
        let main = tls::current_thread(&e).unwrap();
        let ret = e.words_stub(&[0xd65f_03c0]).unwrap();
        let out = e.alloc_data(8, 8).unwrap();
        let p = spawn(&mut e, 0, ret, 0xdead_1234_8765_4321);
        let base = e.pthreads.children[&p].primary.base;
        join_guest(&mut e, p, out).unwrap();
        assert_eq!(e.read_u64(out).unwrap(), 0xdead_1234_8765_4321);
        assert_eq!(e.current_tid, 1);
        assert_eq!(e.read_u64(main + 8).unwrap(), 0);
        assert!(!e.scheduler.has_ready());
        assert!(e.pthreads.children.is_empty());
        assert!(!e.alternate_stacks.contains_key(&2));
        for addr in [p, base, base + ALT, base + SHADOW] {
            unmapped(&e, addr);
        }
        e.set_ret(p).unwrap();
        assert!(matches!(join(&mut e), Err(Error::GuestAbort(_))));
        let next = spawn(&mut e, 0, ret, 0);
        assert_eq!(e.pthreads.children[&next].tid, 3);
        assert_eq!(e.pthreads.children[&next].primary.base, base);
    }
    #[test]
    fn exited_joinable_child_keeps_record_until_join_or_detach() {
        for late_detach in [true, false] {
            let mut e = Engine::new().unwrap();
            let exit = e.import_stub("pthread_exit").unwrap();
            let data = e.alloc_data(24, 8).unwrap();
            e.write_u64(data + 8, exit).unwrap();
            let routine = e
                .words_stub(&[
                    0xf900_0000,
                    0xf940_0409,
                    0xd63f_0120,
                    0xd420_0000, // *arg=arg; pthread_exit(arg); trap
                ])
                .unwrap();
            let p = spawn(&mut e, 0, routine, data);
            wait_for_signal(&mut e, data);
            assert_eq!(state(&e, p).unwrap(), EXITED);
            assert_eq!(e.read(p + 16, 4).unwrap(), [0; 4]);
            assert_eq!(e.read(p + 152, 1).unwrap(), [1]);
            assert_eq!(e.read_u64(p + 112).unwrap(), data);
            assert_eq!(e.read_u64(p + 128).unwrap(), 0);
            assert!(!e.scheduler.has_ready());
            e.set_ret(p).unwrap();
            if late_detach {
                detach(&mut e).unwrap();
            } else {
                e.uc.reg_write(RegisterARM64::X1, data + 16).unwrap();
                join(&mut e).unwrap();
                assert_eq!(e.read_u64(data + 16).unwrap(), data);
            }
            assert_eq!(e.reg(0).unwrap(), 0);
            unmapped(&e, p);
        }
    }
    #[test]
    fn detach_live_thread_preserves_caller_stack_and_refuses_second_claim() {
        let mut e = Engine::new().unwrap();
        let stack = e.alloc_data(32768, 4096).unwrap();
        let attr = e.alloc_data(56, 8).unwrap();
        crate::pthread_attr::initialize(&mut e, attr).unwrap();
        e.write_u64(attr + 8, stack).unwrap();
        e.write_u64(attr + 16, 32768).unwrap();
        let routine = e.words_stub(&[0xf900_0000, 0xd65f_03c0]).unwrap();
        let p = spawn(&mut e, attr, routine, stack);
        let base = e.pthreads.children[&p].primary.base;
        for (name, code) in [
            ("pthread_detach", 0),
            ("pthread_detach", EINVAL),
            ("pthread_join", EINVAL),
        ] {
            e.set_ret(p).unwrap();
            e.dispatch_host_import(name).unwrap();
            assert_eq!(e.reg(0).unwrap(), code);
        }
        wait_for_signal(&mut e, stack);
        assert_eq!(e.read_u64(stack).unwrap(), stack);
        assert_eq!(e.read(p + 16, 4).unwrap(), 2_u32.to_le_bytes());
        assert!(e.pthreads.children.is_empty());
        unmapped(&e, base);
        let me = tls::current_thread(&e).unwrap();
        for (id, code) in [(me, EDEADLK), (0, ESRCH)] {
            e.set_ret(id).unwrap();
            join(&mut e).unwrap();
            assert_eq!(e.reg(0).unwrap(), code);
        }
    }

    #[test]
    fn native_cleanup_pop_then_exit_unlinks_each_handler_before_guest_callback() {
        let mut e = Engine::new().unwrap();
        // Two caller-owned nodes at +64 and +88. The first callback adds 1,
        // the second adds 2. Each doubles the prior log, exposing call order.
        let data = e.alloc_data(112, 8).unwrap();
        let push = e.import_stub("__pthread_cleanup_push").unwrap();
        let pop = e.import_stub("__pthread_cleanup_pop").unwrap();
        e.write_u64(data + 8, push).unwrap();
        e.write_u64(data + 16, pop).unwrap();
        for (off, add) in [(24, 0x9100_0529), (32, 0x9100_0929)] {
            let callback = e
                .words_stub(&[0xf940_0009, 0x8b09_0129, add, 0xf900_0009, 0xd65f_03c0])
                .unwrap();
            e.write_u64(data + off, callback).unwrap();
        }
        let routine = e
            .words_stub(&[
                0xaa00_03f3,
                0xaa1e_03f4, // save argument and LR
                0xaa13_03e2,
                0xf940_0e61,
                0xf940_0669,
                0x9101_0260,
                0xd63f_0120, // push first
                0xaa13_03e2,
                0xf940_1261,
                0xf940_0669,
                0x9101_6260,
                0xd63f_0120, // push second
                0x9101_6260,
                0x5280_0021,
                0xf940_0a69,
                0xd63f_0120, // pop(second,1)
                0xf940_0260,
                0xd61f_0280, // return intermediate log via saved LR
            ])
            .unwrap();
        let p = spawn(&mut e, 0, routine, data);
        join_guest(&mut e, p, data + 40).unwrap();
        assert_eq!(e.read_u64(data + 40).unwrap(), 2);
        assert_eq!(e.read_u64(data).unwrap(), 5);
        assert_eq!(e.read_u64(data + 88).unwrap(), data + 64);
    }

    fn key_fixture(e: &mut Engine, destructor: u64) -> (u64, u64) {
        let data = e.alloc_data(48, 8).unwrap();
        let set = e.import_stub("pthread_setspecific").unwrap();
        let get = e.import_stub("pthread_getspecific").unwrap();
        e.write_u64(data + 8, set).unwrap();
        e.write_u64(data + 16, get).unwrap();
        e.set_ret(data).unwrap();
        e.uc.reg_write(RegisterARM64::X1, destructor).unwrap();
        e.dispatch_host_import("pthread_key_create").unwrap();
        let key = e.read_u64(data).unwrap();
        e.set_ret(key).unwrap();
        e.uc.reg_write(RegisterARM64::X1, 0x4242).unwrap();
        e.dispatch_host_import("pthread_setspecific").unwrap();
        let routine = e
            .words_stub(&[
                0xaa00_03e1,
                0xf940_0409,
                0xb940_0000,
                0xd61f_0120, // tail call setspecific(key,data)
            ])
            .unwrap();
        (spawn(e, 0, routine, data), data)
    }
    #[test]
    fn native_destructor_reestablishes_key_four_times_without_touching_parent_tls() {
        let mut e = Engine::new().unwrap();
        let destructor = e
            .words_stub(&[
                0xaa00_03f3,
                0xaa1e_03f4, // save argument and LR
                0xb940_0260,
                0xf940_0a69,
                0xd63f_0120,
                0xb500_0000, // getspecific must see NULL
                0xf940_0e69,
                0x9100_0529,
                0xf900_0e69, // ++count
                0xaa14_03fe,
                0xaa13_03e1,
                0xb940_0260,
                0xf940_0669,
                0xd61f_0120, // re-establish
            ])
            .unwrap();
        let (p, data) = key_fixture(&mut e, destructor);
        join_guest(&mut e, p, data + 32).unwrap();
        assert_eq!(e.read_u64(data + 24).unwrap(), 4);
        e.set_ret(e.read_u64(data).unwrap()).unwrap();
        e.dispatch_host_import("pthread_getspecific").unwrap();
        assert_eq!(e.reg(0).unwrap(), 0x4242);
    }
    #[test]
    fn abort_in_destructor_never_publishes_an_exit_or_releases_joiner() {
        let mut e = Engine::new().unwrap();
        let abort = e.import_stub("abort").unwrap();
        let (p, data) = key_fixture(&mut e, abort);
        e.write_u64(data + 32, 0xfeed).unwrap();
        assert!(matches!(
            join_guest(&mut e, p, data + 32),
            Err(Error::GuestAbort(_))
        ));
        assert_eq!(e.read_u64(data + 32).unwrap(), 0xfeed);
        assert_eq!(state(&e, p).unwrap(), JOINED);
        assert_eq!(e.read(p + 16, 4).unwrap(), 2_u32.to_le_bytes());
        assert_eq!(e.read(p + 152, 1).unwrap(), [0]);
        assert!(e.alternate_stacks.contains_key(&2));
        assert!(!e.scheduler.has_ready());
    }
}
