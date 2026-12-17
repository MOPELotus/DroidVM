//! Android 16 arm64 native thread and JNI environment prefixes.
//! Both prefixes end at a guard page. Never read unrelated arena data as ART fields.
use crate::{libc_memory, Engine, Error, RegisterARM64, PAGE};
use unicorn_engine::unicorn_const::Prot;

pub(super) const MAX_PEERS: u32 = 65536;
const BASE: u64 = 0x5_0000_0000;
const STRIDE: u64 = 4 * PAGE;
// Android 16 thread_state.h and Thread::StateAndFlags on little-endian arm64.
pub(super) const NATIVE: u8 = 92;
pub(super) const WAITING: u8 = 71;
pub(super) const BLOCKED: u8 = 70;
pub(super) const TIMED_WAITING: u8 = 68;
const PREFIX: u64 = 24;

#[derive(Clone, Copy)]
pub(super) struct Record {
    pub(super) env: u64,
    pub(super) java_peer: Option<u64>,
    pub(super) java_started: bool,
    pub(super) interrupted: bool,
    pub(super) attaching: Option<crate::java::PendingPeer>,
    pub(super) detach: Option<crate::java::monitor::Detach>,
    pub(super) cached_name: Option<u64>,
    slot: u64,
    pub(super) id: u32,
}

fn tls_slot(e: &Engine) -> Result<u64, Error> {
    let tp = e.uc.reg_read(RegisterARM64::TPIDR_EL0)?;
    tp.checked_add(7 * 8)
        .ok_or_else(|| Error::JniContext("ART TLS slot overflow".into()))
}

impl Record {
    pub(super) fn thread(self) -> u64 {
        self.env - 2 * PAGE
    }

    pub(super) fn validate(self, e: &Engine) -> Result<(), Error> {
        if tls_slot(e)? != self.slot
            || e.read_u64(self.slot)? != self.thread()
            || e.read_u64(self.env + 8)? != self.thread()
            || e.read_u64(self.env + 16)? != e.jvm
        {
            return Err(Error::JniContext(
                "ART thread and JNIEnv identity mismatch".into(),
            ));
        }
        Ok(())
    }

    pub(super) fn preflight_release(self, e: &Engine) -> Result<(), Error> {
        self.validate(e)?;
        libc_memory::access(e, self.slot, 8, true)
    }

    pub(super) fn release(self, e: &mut Engine) -> Result<(), Error> {
        self.preflight_release(e)?;
        let base = self.thread() + PREFIX - PAGE;
        e.uc.mem_unmap(base, STRIDE)?;
        e.write_u64(self.slot, 0)
    }
}

pub(super) fn install(e: &mut Engine, table: u64, daemon: bool) -> Result<Record, Error> {
    let slot = tls_slot(e)?;
    if e.read_u64(slot)? != 0 {
        return Err(Error::JniContext("ART TLS slot already occupied".into()));
    }
    libc_memory::access(e, slot, 8, true)?;
    // IDs are reusable. Addresses are not, so an expired JNIEnv cannot alias a new one.
    let mut used = [false; 1025];
    for record in e.jni_state.environments.values() {
        used[record.id as usize] = true;
    }
    let id = (1..used.len())
        .find(|&i| !used[i])
        .ok_or_else(|| Error::Allocation("no free ART thread ID".into()))? as u32;
    let index = e.jni_state.next_peer;
    if index >= MAX_PEERS {
        return Err(Error::Allocation(
            "ART thread address window exhausted".into(),
        ));
    }
    let base = BASE + u64::from(index) * STRIDE;
    let thread = base + PAGE - PREFIX;
    let env = thread + 2 * PAGE;
    let rw = Prot::READ | Prot::WRITE;
    e.uc.mem_map(base, STRIDE, Prot::NONE)?;
    let result = (|| {
        e.uc.mem_protect(base, PAGE, rw)?;
        e.uc.mem_protect(base + 2 * PAGE, PAGE, rw)?;
        // Zeroed suspend_count and throwing_OutOfMemoryError flank the IDs and daemon flag.
        e.write_u32(thread, u32::from(NATIVE) << 24)?;
        e.write_u32(thread + 8, id)?;
        e.write_u32(thread + 12, e.current_tid)?;
        e.write_u32(thread + 16, u32::from(daemon))?;
        e.write_u64(env, table)?;
        e.write_u64(env + 8, thread)?;
        e.write_u64(env + 16, e.jvm)?;
        e.write_u64(slot, thread)
    })();
    if let Err(err) = result {
        e.uc.mem_unmap(base, STRIDE)?;
        return Err(err);
    }
    e.jni_state.next_peer += 1;
    Ok(Record {
        env,
        slot,
        id,
        java_peer: None,
        java_started: false,
        interrupted: false,
        attaching: None,
        detach: None,
        cached_name: None,
    })
}
