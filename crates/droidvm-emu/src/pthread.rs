//! `AArch64` child bootstrap for bionic pthreads. All control transfers are
//! guest PCs, including a separate start boundary and a non-returning exit.
pub(crate) mod cxx;
pub(crate) mod lifecycle;
pub(crate) mod managed;
#[cfg(test)]
mod priority_tests;
use crate::{
    extra_stacks, libc_memory, pthread_attr, thread_list, thread_mapping, tls, Engine, Error,
    RegisterARM64, PAGE,
};
use std::collections::HashMap;
use unicorn_engine::{uc_error, Context};

const EAGAIN: u64 = 11;
const RECORD_BYTES: u64 = 824;
// Per-VM resources, not ABI limits. Each slot contains a <=128 MiB primary
// mapping plus separate alternate and shadow stacks. Reuse only after reaping.
const MAX_CHILDREN: usize = 32;
const BASE: u64 = 0x1_0000_0000;
const STRIDE: u64 = 0x1000_0000;
const ALT: u64 = 0x0800_0000;
const SHADOW: u64 = 0x0900_0000;

#[derive(Default)]
pub(crate) struct Store {
    managed: std::collections::VecDeque<managed::Task>,
    children: HashMap<u64, Child>,
    // The initial guest task starts at normal nice, independent of the host.
    pub(crate) main_nice: i8,
    main_binder_identity: Option<u64>,
    pub(crate) dtors: cxx::Store,
    last_tid: u32,
    pub(crate) entry: u64,
    exit: u64,
    pub(crate) cleanup_return: u64,
}

impl Store {
    pub(crate) fn live_count(&self) -> usize {
        1 + self.children.values().filter(|child| !child.exited).count()
    }
}

pub(crate) fn running_child(e: &Engine) -> Result<bool, Error> {
    let record = tls::current_thread(e)?;
    Ok(e.pthreads.children.get(&record).is_some_and(|child| {
        child.tid == e.current_tid && child.started && !child.exited && child.exiting.is_none()
    }))
}

// ART thread.cc:652–655,4888–4891, palette_android.cc:47–79.
// Only update the guest pthread entering its Java start callback.
pub(crate) fn set_java_child_priority(e: &mut Engine, priority: i32) -> Result<(), Error> {
    let value = priority
        .checked_sub(1)
        .and_then(|v| crate::palette::NICE.get(v as usize))
        .ok_or_else(|| Error::InvalidJavaObject("invalid Thread priority".into()))?;
    let record = tls::current_thread(e)?;
    let child = e
        .pthreads
        .children
        .get_mut(&record)
        .filter(|c| c.tid == e.current_tid && c.started && !c.exited && c.exiting.is_none())
        .ok_or_else(|| Error::JniContext("Java thread requires a running child".into()))?;
    child.nice = *value;
    Ok(())
}

pub(crate) fn nice(e: &Engine, tid: u32) -> Option<i8> {
    if tid == e.process_id {
        return Some(e.pthreads.main_nice);
    }
    e.pthreads
        .children
        .values()
        .find(|child| child.tid == tid && !child.exited)
        .map(|child| child.nice)
}

/// Update one task in the modeled guest process, using Linux nice semantics.
pub(crate) fn set_nice(e: &mut Engine, tid: u32, value: i8) -> bool {
    if !(-20..=19).contains(&value) {
        return false;
    }
    if tid == e.process_id {
        e.pthreads.main_nice = value;
        return true;
    }
    if let Some(child) = e
        .pthreads
        .children
        .values_mut()
        .find(|child| child.tid == tid && !child.exited)
    {
        child.nice = value;
        return true;
    }
    false
}

// IPCThreadState.cpp:1053–1055. This belongs to the native guest thread,
// independent of Java attachment. Reaping its pthread drops the identity.
pub(crate) fn binder_identity(e: &mut Engine) -> Result<&mut Option<u64>, Error> {
    let record = tls::current_thread(e)?;
    if record == tls::MAIN_THREAD && e.read(record + 16, 4)? == e.current_tid.to_le_bytes() {
        return Ok(&mut e.pthreads.main_binder_identity);
    }
    e.pthreads
        .children
        .get_mut(&record)
        .filter(|c| c.tid == e.current_tid && c.started && !c.exited)
        .map(|c| &mut c.binder_identity)
        .ok_or_else(|| Error::Scheduler("missing Binder guest thread".into()))
}

struct Child {
    tid: u32,
    nice: i8,
    binder_identity: Option<u64>,
    primary: thread_mapping::Mapping,
    started: bool,
    exiting: Option<lifecycle::Exit>,
    exited: bool,
}

pub(crate) fn install(e: &mut Engine) -> Result<(), Error> {
    // Hooks snapshot imports at the start of an invocation.
    if e.pthreads.entry == 0 {
        e.pthreads.exit = e.import_stub("pthread_exit")?;
        e.pthreads.cleanup_return = e.words_stub(&[0xd420_0000])?;
        e.pthreads.entry = e.words_stub(&[0xd420_0000])?;
    }
    Ok(())
}

struct Attributes {
    raw: Option<Vec<u8>>,
    base: u64,
    size: u64,
    guard: u64,
    flags: u32,
}
impl Attributes {
    fn load(e: &Engine, addr: u64) -> Result<Self, Error> {
        if addr == 0 {
            return Ok(Self {
                raw: None,
                base: 0,
                size: pthread_attr::DEFAULT_STACK,
                guard: pthread_attr::DEFAULT_GUARD,
                flags: 0,
            });
        }
        let raw = e.read(addr, pthread_attr::SIZE)?;
        let word = |n: usize| u32::from_le_bytes(raw[n..n + 4].try_into().unwrap());
        let wide = |n: usize| u64::from_le_bytes(raw[n..n + 8].try_into().unwrap());
        let flags = word(0);
        let explicit = flags & pthread_attr::EXPLICIT != 0;
        // The default legacy policy ignores priority for SCHED_NORMAL. Our
        // admitted parent contexts all use the normal scheduler.
        if flags & pthread_attr::INHERIT == 0 && (word(32) != 0 || (explicit && word(36) != 0)) {
            return Err(Error::Scheduler(
                "pthread scheduling policy/priority not implemented".into(),
            ));
        }
        Ok(Self {
            base: wide(8),
            size: wide(16),
            guard: wide(24),
            flags,
            raw: Some(raw),
        })
    }

    fn allocate(
        &mut self,
        e: &mut Engine,
        slot: u64,
    ) -> Result<Option<(thread_mapping::Mapping, u64)>, Error> {
        if self.size < pthread_attr::MIN_STACK {
            return Ok(None);
        }
        let own_stack = self.base == 0;
        let (size, guard) = if own_stack {
            let Some(rounded) = self.guard.checked_add(PAGE - 1) else {
                return Ok(None);
            };
            self.guard = rounded & !(PAGE - 1);
            (self.size, self.guard)
        } else {
            let Some(top) = self.base.checked_add(self.size) else {
                return Ok(None);
            };
            if (self.base | top) & (PAGE - 1) != 0 {
                return Ok(None);
            }
            libc_memory::access(e, self.base, self.size, true)?;
            libc_memory::access(e, self.base, self.size, false)?;
            (0, thread_mapping::GUARD_SIZE)
        };
        let mapping = match thread_mapping::allocate_at(e, slot, size, guard) {
            Ok(mapping) => mapping,
            Err(Error::Allocation(_) | Error::Unicorn(uc_error::NOMEM | uc_error::MAP)) => {
                return Ok(None)
            }
            Err(error) => return Err(error),
        };
        let top = if own_stack {
            self.base = mapping.base;
            mapping.static_tls
        } else {
            self.base + self.size
        };
        let record = (top - RECORD_BYTES) & !15;
        self.size = record - self.base;
        Ok(Some((mapping, record)))
    }

    fn write(&self, e: &mut Engine, record: u64) -> Result<(), Error> {
        let addr = record + 24;
        if let Some(raw) = &self.raw {
            e.write(addr, raw)?;
        } else {
            pthread_attr::initialize(e, addr)?;
            e.write_u32(addr, self.flags)?;
        }
        e.write_u64(addr + 8, self.base)?;
        e.write_u64(addr + 16, self.size)?;
        e.write_u64(addr + 24, self.guard)?;
        if self.flags & pthread_attr::DETACHED != 0 {
            e.write_u32(record + 80, 3)?;
        }
        Ok(())
    }
}

impl Child {
    fn prepare(
        &self,
        e: &mut Engine,
        attr: &Attributes,
        record: u64,
        routine: u64,
        argument: u64,
    ) -> Result<Context, Error> {
        let m = &self.primary;
        // A caller-provided stack can contain arbitrary prior data.
        e.write(record, &[0; RECORD_BYTES as usize])?;
        e.write_u32(record + 16, self.tid)?;
        e.write_u32(record + 20, e.process_id & 0x7fff_ffff)?;
        attr.write(e, record)?;
        e.write_u64(record + 96, routine)?;
        e.write_u64(record + 104, argument)?;
        // No guest delivery or interleaving during the host-side clone window.
        e.write_u64(record + 120, e.signal_masks.get(e.current_tid))?;
        e.write_u64(record + 144, record)?;
        e.write_u32(record + 156, 1)?; // creator holds the startup handshake
        e.write_u64(record + 168, m.base)?;
        e.write_u64(record + 176, m.size)?;
        e.write_u64(record + 184, m.writable)?;
        e.write_u64(record + 192, m.writable_size)?;
        let tp = tls::initialize_child(e, m.static_tls, record)?;
        let mut context = e.uc.context_init()?;
        for n in 1..=30 {
            context.reg_write(crate::reg_x(n), 0)?;
        }
        context.reg_write(RegisterARM64::X0, record)?;
        context.reg_write(RegisterARM64::TPIDR_EL0, tp)?;
        context.reg_write(RegisterARM64::SP, record)?;
        context.reg_write(RegisterARM64::PC, e.pthreads.entry)?;
        Ok(context)
    }
}

pub(crate) fn create(e: &mut Engine) -> Result<(), Error> {
    let out = e.reg(0)?;
    let attr = Attributes::load(e, e.reg(1)?)?;
    let created = spawn(
        e,
        attr,
        Some(out),
        e.reg(2)?,
        e.reg(3)?,
        |e, tid, record, context| {
            e.scheduler.enqueue(e.current_tid, tid, context)?;
            e.write_u64(out, record)
        },
    )?;
    e.set_ret(if created.is_some() { 0 } else { EAGAIN })
}

// Publish the prepared CPU context only after linking the bionic record.
// The caller decides where the new thread can first be scheduled.
fn spawn<T>(
    e: &mut Engine,
    mut attr: Attributes,
    out: Option<u64>,
    routine: u64,
    argument: u64,
    publish: impl FnOnce(&mut Engine, u32, u64, Context) -> Result<T, Error>,
) -> Result<Option<T>, Error> {
    let Some(slot) = (0..MAX_CHILDREN)
        .map(|i| BASE + i as u64 * STRIDE)
        .find(|&base| {
            !e.pthreads
                .children
                .values()
                .any(|child| child.primary.base == base)
        })
    else {
        return Ok(None);
    };
    let tid = e.pthreads.last_tid.max(e.process_id) + 1;
    if tid >= 1 << 22 || e.pthreads.children.try_reserve(1).is_err() {
        return Ok(None);
    }
    if let Some(out) = out {
        libc_memory::access(e, out, 8, true)?;
    }
    let inherited_nice = nice(e, e.current_tid)
        .ok_or_else(|| Error::Scheduler("missing pthread creator priority".into()))?;
    let Some((primary, record)) = attr.allocate(e, slot)? else {
        return Ok(None);
    };
    let child = Child {
        tid,
        nice: inherited_nice,
        binder_identity: None,
        primary,
        started: false,
        exiting: None,
        exited: false,
    };
    let result = (|| {
        if thread_list::overlaps(e, record, RECORD_BYTES)
            || out.is_some_and(|out| out < record + RECORD_BYTES && out + 8 > record)
        {
            return Err(Error::Scheduler(
                "pthread record aliases live thread or output".into(),
            ));
        }
        let context = child.prepare(e, &attr, record, routine, argument)?;
        thread_list::add(e, record)?;
        let publication = e
            .write_u32(record + 156, 0)
            .and_then(|()| publish(e, tid, record, context));
        if publication.is_err() {
            e.scheduler.cancel(tid);
            thread_list::remove(e, record)?;
        }
        publication
    })();
    let value = match result {
        Ok(value) => value,
        Err(err) => {
            e.uc.mem_unmap(child.primary.base, child.primary.size)?;
            return Err(err);
        }
    };
    e.signal_masks.set(tid, u64::MAX);
    e.thread_names.inherit(e.current_tid, tid);
    e.pthreads.last_tid = tid;
    e.pthreads.children.insert(record, child);
    Ok(Some(value))
}

pub(crate) fn start(e: &mut Engine) -> Result<u64, Error> {
    let record = tls::current_thread(e)?;
    let child = e
        .pthreads
        .children
        .get(&record)
        .ok_or_else(|| Error::Scheduler("unregistered child startup".into()))?;
    if child.tid != e.current_tid
        || child.started
        || e.reg(0)? != record
        || e.read(record + 156, 4)? != [0; 4]
    {
        return Err(Error::Scheduler("invalid pthread startup state".into()));
    }
    let base = child.primary.base;
    e.write_u32(record + 156, 1)?;
    extra_stacks::initialize_native(e, record, base + ALT, base + SHADOW)?;
    let mask = e.read_u64(record + 120)?;
    e.signal_masks.set(e.current_tid, mask);
    let argument = e.read_u64(record + 104)?;
    e.uc.reg_write(RegisterARM64::X0, argument)?;
    e.uc.reg_write(RegisterARM64::X30, e.pthreads.exit)?;
    e.pthreads.children.get_mut(&record).unwrap().started = true;
    e.read_u64(record + 96)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, TLS_BASE};
    fn args(e: &mut Engine, a: [u64; 4]) {
        e.import_stub("pthread_create").unwrap();
        for (i, x) in a.into_iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32), x).unwrap();
        }
    }
    fn invoke(e: &mut Engine, a: [u64; 4]) -> Result<u64, Error> {
        args(e, a);
        e.dispatch_host_import("pthread_create")?;
        e.reg(0)
    }
    fn rotate(e: &mut Engine) {
        e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    }
    #[test]
    fn native_create_runs_separate_context_after_publication_and_restores_parent() {
        let mut e = Engine::new().unwrap();
        let flag = e.alloc_data(32, 8).unwrap();
        let out = e.alloc_data(8, 8).unwrap();
        let create_fn = e.import_stub("pthread_create").unwrap();
        let routine = e
            .words_stub(&[
                0x9100_03e9,
                0xf900_0409, // save sp
                0xd53b_d04a,
                0xf900_080a, // save TPIDR_EL0
                0xf900_0c12,
                0xf940_054b,
                0xf900_000b, // save x18 then publish self to [x0]
                0x1400_0000,
            ])
            .unwrap();
        for (reg, x) in [(20, create_fn), (21, out), (22, routine), (23, flag)] {
            e.uc.reg_write(crate::reg_x(reg), x).unwrap();
        }
        let base = e
            .words_stub(&[
                0xa9bf_7bfd,
                0xaa15_03e0,
                0xaa16_03e2,
                0xaa17_03e3,
                0xd63f_0280, // create(out,0,fn,flag)
                0xf940_02e9,
                0xb4ff_ffe9, // poll [x23]
                0xd280_00c0,
                0xf2a0_0020,
                0xa8c1_7bfd,
                0xd65f_03c0,
            ])
            .unwrap();
        let main = tls::current_thread(&e).unwrap();
        let parent_scs = e.reg(18).unwrap();
        let module = Module {
            name: "pthread-bootstrap.so".into(),
            base,
            size: 44,
        };
        e.export("JNI_OnLoad", base);
        e.run_onload_with_budget(&module, 3 * crate::scheduler::QUANTUM)
            .unwrap();
        let handle = e.read_u64(out).unwrap();
        let tp = e.read_u64(flag + 16).unwrap();
        assert_eq!(e.current_tid, 1);
        assert_eq!(e.reg(18).unwrap(), parent_scs);
        assert_eq!(tls::current_thread(&e).unwrap(), main);
        assert_eq!(e.read_u64(main + 8).unwrap(), handle);
        assert_eq!(e.read_u64(handle).unwrap(), main);
        assert_eq!(e.read_u64(flag).unwrap(), handle);
        assert_eq!(e.read_u64(flag + 8).unwrap(), handle);
        assert_eq!(e.read_u64(flag + 24).unwrap(), BASE + SHADOW);
        assert_ne!(tp, TLS_BASE);
        assert_eq!(tp, e.read_u64(handle + 776).unwrap() + 24);
        assert_eq!(e.read_u64(tp + 40).unwrap(), e.initial_stack_guard);
        assert_eq!(e.read_u64(tp).unwrap(), e.read_u64(TLS_BASE).unwrap());
        assert_eq!(
            e.read_u64(tp - 8).unwrap(),
            e.read_u64(handle + 760).unwrap()
        );
        assert_eq!(e.read_u64(handle + 128).unwrap(), BASE + ALT);
        assert_eq!(e.read_u64(handle + 144).unwrap(), handle);
        assert_eq!(e.read_u64(handle + 32).unwrap(), BASE);
        assert_eq!(e.read_u64(handle + 40).unwrap(), handle - BASE);
        assert_eq!(e.read(handle + 16, 4).unwrap(), 2_u32.to_le_bytes());
        assert!(e.scheduler.has_ready());
    }

    #[test]
    fn child_inherits_creator_mask_snapshot_at_creation_not_on_first_run() {
        let mut e = Engine::new().unwrap();
        let out = e.alloc_data(8, 8).unwrap();
        e.signal_masks.set(1, 0x81);
        assert_eq!(invoke(&mut e, [out, 0, 0x4000, 0]).unwrap(), 0);
        let record = e.read_u64(out).unwrap();
        assert_eq!(e.read_u64(record + 120).unwrap(), 0x81);
        assert_eq!(e.signal_masks.get(1), 0x81);
        e.signal_masks.set(1, 0x42);
        rotate(&mut e);
        assert_eq!(e.signal_masks.get(2), !((1 << 8) | (1 << 18)));
        start(&mut e).unwrap();
        assert_eq!(e.signal_masks.get(2), 0x81);
        assert_eq!(e.signal_masks.get(1), 0x42);
    }

    #[test]
    fn supplied_stack_gets_zeroed_aligned_record_and_own_guarded_tls() {
        let mut e = Engine::new().unwrap();
        let out = e.alloc_data(8, 8).unwrap();
        let attr = e.alloc_data(56, 8).unwrap();
        let stack = e.alloc_data(32768, PAGE).unwrap();
        e.write(stack, &vec![0xab; 32768]).unwrap();
        pthread_attr::initialize(&mut e, attr).unwrap();
        e.write_u32(attr, 1).unwrap();
        e.write_u64(attr + 8, stack).unwrap();
        e.write_u64(attr + 16, 32768).unwrap();
        e.write_u64(attr + 24, 99).unwrap();
        e.write_u64(attr + 48, 456).unwrap();
        crate::clocks::set_errno(&mut e, 77).unwrap();
        let before = e.read(attr, 56).unwrap();
        assert_eq!(invoke(&mut e, [out, attr, 0x4000, 0x6789]).unwrap(), 0);
        let p = e.read_u64(out).unwrap();
        assert_eq!(e.read(attr, 56).unwrap(), before);
        assert_eq!(p, (stack + 32768 - 824) & !15);
        assert_eq!(e.read(p - 1, 1).unwrap(), [0xab]);
        assert_eq!(e.read(p + 824, 8).unwrap(), [0xab; 8]);
        assert_eq!(e.read_u64(p + 40).unwrap(), p - stack);
        assert_eq!(e.read_u64(p + 48).unwrap(), 99);
        assert_eq!(e.read_u64(p + 72).unwrap(), 456);
        assert_eq!(e.read_u64(p + 80).unwrap(), 3);
        assert_eq!(e.read_u64(p + 176).unwrap(), 45056);
        assert_eq!(e.read_u64(p + 776).unwrap(), BASE + 16384);
        assert_eq!(e.read(p + 248, 512).unwrap(), [0; 512]);
        assert_eq!(e.read_u64(p + 128).unwrap(), 0);
        assert!(!e.alternate_stacks.contains_key(&2));
        rotate(&mut e);
        assert_eq!(e.reg(0).unwrap(), p);
        assert_eq!(e.uc.reg_read(RegisterARM64::PC).unwrap(), e.pthreads.entry);
        assert_eq!(e.reg(18).unwrap(), 0);
        assert!(!crate::jni::is_attached(&e));
        assert_eq!(start(&mut e).unwrap(), 0x4000);
        assert_eq!(e.reg(0).unwrap(), 0x6789);
        assert_eq!(e.reg(30).unwrap(), e.pthreads.exit);
        assert!(start(&mut e).is_err());
        assert_eq!(e.read(tls::errno_address(&e).unwrap(), 4).unwrap(), [0; 4]);
        rotate(&mut e);
        assert_eq!(
            e.read(tls::errno_address(&e).unwrap(), 4).unwrap(),
            77_u32.to_le_bytes()
        );
    }

    #[test]
    fn guard_and_stack_failure_do_not_publish_change_errno_or_consume_slot() {
        let mut e = Engine::new().unwrap();
        let attr = e.alloc_data(56, 8).unwrap();
        let out = e.alloc_data(8, 8).unwrap();
        let main = tls::current_thread(&e).unwrap();
        crate::clocks::set_errno(&mut e, 71).unwrap();
        e.write_u64(out, 0xaabb).unwrap();
        for (size, guard) in [(65536, u64::MAX), (u64::MAX, 0), (1 << 30, 1)] {
            pthread_attr::initialize(&mut e, attr).unwrap();
            e.write_u64(attr + 16, size).unwrap();
            e.write_u64(attr + 24, guard).unwrap();
            assert_eq!(invoke(&mut e, [out, attr, 0x4000, 8]).unwrap(), EAGAIN);
            assert_eq!(e.read_u64(out).unwrap(), 0xaabb);
            assert_eq!(e.read_u64(main + 8).unwrap(), 0);
            assert!(e.pthreads.children.is_empty());
            assert!(!e.scheduler.has_ready());
        }
        assert!(matches!(
            invoke(&mut e, [0, 0, 0x4000, 0]),
            Err(Error::Unicorn(uc_error::WRITE_UNMAPPED))
        ));
        assert!(matches!(
            invoke(&mut e, [out, 1, 0x4000, 0]),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
        assert_eq!(
            e.read(tls::errno_address(&e).unwrap(), 4).unwrap(),
            71_u32.to_le_bytes()
        );
        pthread_attr::initialize(&mut e, attr).unwrap();
        e.write_u64(attr + 24, 1).unwrap();
        e.write_u64(attr + 16, 65537).unwrap();
        assert_eq!(invoke(&mut e, [out, attr, 0x4000, 8]).unwrap(), 0);
        let p = e.read_u64(out).unwrap();
        assert_eq!(e.read_u64(p + 48).unwrap(), PAGE);
        assert_eq!(e.read_u64(p + 168).unwrap(), BASE);
        assert_eq!(p, BASE + 18 * PAGE - 832);
    }
    #[test]
    fn broken_list_during_create_rolls_back_mapping_and_ready_context() {
        let mut e = Engine::new().unwrap();
        let out = e.alloc_data(8, 8).unwrap();
        let main = tls::current_thread(&e).unwrap();
        e.write_u64(main, main).unwrap();
        assert!(matches!(
            invoke(&mut e, [out, 0, 0, 0]),
            Err(Error::Scheduler(_))
        ));
        assert_eq!(e.read_u64(out).unwrap(), 0);
        assert!(e.pthreads.children.is_empty());
        assert!(!e.scheduler.has_ready());
        assert!(matches!(
            e.read(BASE, 1),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
    }
}
