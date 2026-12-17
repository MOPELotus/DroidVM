//! Stable VM/shared JNI tables and per-managed-thread environment identities.
//! ART reference hashes/behavior: profiles/android-36/jvm-invocation.json.
use super::{JNI_FIRST, JNI_SLOTS, JVM_BIAS, JVM_GET_ENV, JVM_SLOTS};
use crate::{java::monitor::Detach, Engine, Error};
use std::collections::HashMap;
#[cfg(test)]
mod attach_guest_tests;
mod java_thread;
#[cfg(test)]
mod join_guest_tests;
#[cfg(test)]
mod monitor_guest_tests;
pub(crate) use java_thread::{bind_java_thread, unbind_java_thread};
mod peer;
#[cfg(test)]
mod peer_tests;

struct Table {
    pointer: u64,
    hooks: Vec<(u64, u32)>,
}
#[derive(Default)]
pub(crate) struct Invocation {
    pub(super) refs: super::references::Store,
    env_table: Option<Table>,
    vm_hooks: Vec<(u64, u32)>,
    environments: HashMap<u32, peer::Record>,
    next_peer: u32,
    pub(crate) monitors: crate::java::monitor::Store,
    pub(super) pending_exceptions: HashMap<u32, super::pending::Exception>,
}
fn table(e: &mut Engine, count: u32, first: u32, bias: u32) -> Result<Table, Error> {
    let pointer = e.alloc_data(8 * u64::from(count), 8)?;
    e.write(pointer, &vec![0; count as usize * 8])?;
    let mut hooks = Vec::new();
    hooks
        .try_reserve((count - first) as usize)
        .map_err(|_| Error::Allocation("JNI table hook allocation failed".into()))?;
    for slot in first..count {
        let stub = super::slot_stub(e, slot + bias)?;
        e.write_u64(pointer + 8 * u64::from(slot), stub)?;
        hooks.push((stub, slot + bias));
    }
    Ok(Table { pointer, hooks })
}
/// Install/cache the current VM-managed thread's `JNIEnv`; native Attach is separate.
pub fn install_env(e: &mut Engine) -> Result<(u64, Vec<(u64, u32)>), Error> {
    install_env_with_mode(e, false)
}

fn install_env_with_mode(e: &mut Engine, daemon: bool) -> Result<(u64, Vec<(u64, u32)>), Error> {
    if e.jvm == 0 {
        return Err(Error::JniContext(
            "install the VM before a managed JNIEnv".into(),
        ));
    }
    if e.jni_state.env_table.is_none() {
        let t = table(e, JNI_SLOTS, JNI_FIRST, 0)?;
        e.jni_state.env_table = Some(t);
    }
    let t = e
        .jni_state
        .env_table
        .as_ref()
        .expect("table installed above");
    if let Some(record) = e.jni_state.environments.get(&e.current_tid) {
        record.validate(e)?;
        return Ok((record.env, t.hooks.clone()));
    }
    let pointer = t.pointer;
    if e.jni_state.environments.len() >= 1024 {
        return Err(Error::Allocation(
            "managed JNI environment resource limit".into(),
        ));
    }
    e.jni_state
        .environments
        .try_reserve(1)
        .map_err(|_| Error::Allocation("JNI environment registry allocation failed".into()))?;
    let record = peer::install(e, pointer, daemon)?;
    let env = record.env;
    e.jni_state.environments.insert(e.current_tid, record);
    Ok((env, e.jni_state.env_table.as_ref().unwrap().hooks.clone()))
}
/// Install/cache the process `JavaVM`; its three reserved slots remain NULL.
pub fn install_jvm(e: &mut Engine) -> Result<(u64, Vec<(u64, u32)>), Error> {
    if e.jvm != 0 {
        return Ok((e.jvm, e.jni_state.vm_hooks.clone()));
    }
    let t = table(e, JVM_SLOTS, 3, JVM_BIAS)?;
    let vm = e.alloc_data(8, 8)?;
    e.write_u64(vm, t.pointer)?;
    e.jvm = vm;
    e.jni_state.vm_hooks = t.hooks;
    Ok((vm, e.jni_state.vm_hooks.clone()))
}
// Main-thread startup is separate from installing a raw JNI table for a fixture.
pub(crate) fn start_main(e: &mut Engine) -> Result<u64, Error> {
    if e.current_tid != e.process_id {
        return Err(Error::JniContext(
            "main peer requires the process leader".into(),
        ));
    }
    install_jvm(e)?;
    install_env(e)?;
    if let Some(peer) = e.jni_state.environments[&e.current_tid].java_peer {
        return Ok(peer);
    }
    let native = e.jni_state.environments[&e.current_tid].thread();
    let (peer, name) = crate::java::create_main_peer(e, native)?;
    let record = e.jni_state.environments.get_mut(&e.current_tid).unwrap();
    record.java_peer = Some(peer);
    record.cached_name = Some(name);
    Ok(peer)
}

pub(crate) fn take_interrupt(e: &mut Engine) -> Result<bool, Error> {
    let record = e
        .jni_state
        .environments
        .get_mut(&e.current_tid)
        .ok_or_else(|| Error::JniContext("unattached thread".into()))?;
    Ok(std::mem::take(&mut record.interrupted))
}

// ART Thread::FromManagedThread returns null for an unstarted or exited thread.
// A stale or forged nativePeer must never address a different attached thread.
pub(crate) fn interrupt_status(
    e: &mut Engine,
    peer: u64,
    native: u64,
    set: bool,
) -> Result<bool, Error> {
    let target = e
        .jni_state
        .environments
        .iter_mut()
        .find(|(_, r)| r.java_peer == Some(peer) && !matches!(r.detach, Some(Detach::Join(_))));
    let Some((&tid, record)) = target else {
        return if native == 0 {
            Ok(false)
        } else {
            Err(Error::JniContext("missing interrupt target".into()))
        };
    };
    if native != record.thread() {
        return Err(Error::JniContext(
            "interrupt target nativePeer mismatch".into(),
        ));
    }
    if set && !record.interrupted {
        e.scheduler.interrupt_wait(tid)?;
        record.interrupted = true;
    }
    Ok(record.interrupted)
}

pub(crate) fn main_peer(e: &Engine) -> Option<u64> {
    e.jni_state.environments.get(&e.process_id)?.java_peer
}
pub(crate) fn current_peer(e: &Engine) -> Result<(u64, u64), Error> {
    let record = e
        .jni_state
        .environments
        .get(&e.current_tid)
        .ok_or_else(|| Error::JniContext("unattached thread".into()))?;
    record.validate(e)?;
    let peer = record
        .java_peer
        .ok_or_else(|| Error::JavaLinkingUnavailable("managed thread has no Java peer".into()))?;
    Ok((peer, record.thread()))
}

// Only the high byte changes. Preserve all low flags, including requests
// set while the guest thread was parked.
pub(crate) fn monitor_state(
    e: &mut Engine,
    wait: Option<crate::scheduler::Wait>,
) -> Result<(), Error> {
    use crate::scheduler::Wait;
    let state = match wait {
        Some(Wait::Monitor(_)) => peer::BLOCKED,
        Some(Wait::Object(_)) if e.scheduler.has_deadline(e.current_tid) => peer::TIMED_WAITING,
        Some(Wait::Object(_)) => peer::WAITING,
        None => peer::NATIVE,
        _ => return Ok(()),
    };
    let thread = e
        .jni_state
        .environments
        .get(&e.current_tid)
        .ok_or_else(|| Error::JniContext("monitor transition without ART thread".into()))?
        .thread();
    e.write(thread + 3, &[state])
}

// ART Thread::ShortDump inside ScopedObjectAccess.
pub(crate) fn monitor_thread(e: &Engine, id: u32) -> Result<Vec<u16>, Error> {
    let Some((&tid, record)) = e.jni_state.environments.iter().find(|(_, r)| r.id == id) else {
        return Ok("unnamed".encode_utf16().collect());
    };
    let state = if tid == e.current_tid {
        "Runnable"
    } else {
        match e.read(record.thread() + 3, 1)?[0] {
            peer::NATIVE => "Native",
            peer::BLOCKED => "Blocked",
            peer::TIMED_WAITING => "TimedWaiting",
            peer::WAITING => "Waiting",
            _ => return Err(Error::JniContext("unmodeled ART thread state".into())),
        }
    };
    let native = record.thread();
    let peer = record
        .java_peer
        .map_or_else(|| "0".to_string(), |p| format!("{p:#x}"));
    let mut text: Vec<_> =
        format!("Thread[{id},tid={tid},{state},Thread*={native:#x},peer={peer},\"")
            .encode_utf16()
            .collect();
    if let Some(name) = record.cached_name {
        text.extend_from_slice(&crate::strings::contents(e, name)?);
    } else {
        text.extend("null".encode_utf16());
    }
    text.extend("\"]".encode_utf16());
    Ok(text)
}

pub(crate) fn thin_lock_id(e: &Engine) -> Result<u32, Error> {
    let record = e
        .jni_state
        .environments
        .get(&e.current_tid)
        .ok_or_else(|| Error::JniContext("monitor operation without JNIEnv".into()))?;
    record.validate(e)?;
    Ok(record.id)
}

pub(crate) fn is_attached(e: &Engine) -> bool {
    e.jni_state.environments.contains_key(&e.current_tid)
}
pub(crate) fn validate_env(e: &Engine) -> Result<(), Error> {
    let record = e
        .jni_state
        .environments
        .get(&e.current_tid)
        .ok_or_else(|| Error::JniContext("unattached JNI thread".into()))?;
    if record.env != e.reg(0)? {
        return Err(Error::JniContext(
            "JNIEnv does not belong to the active attached thread".into(),
        ));
    }
    record.validate(e)
}
fn status(e: &mut Engine, value: i32) -> Result<(), Error> {
    e.set_ret(u64::from(value as u32))
}
fn valid_vm(e: &Engine) -> Result<(), Error> {
    if e.jvm == 0 || e.reg(0)? != e.jvm {
        return Err(Error::JniContext("unknown JavaVM pointer".into()));
    }
    Ok(())
}
// Android 16 ART java_vm_ext.cc:67-69. Only GetEnv also accepts 1.1.
pub(crate) fn valid_jni_version(version: u32) -> bool {
    matches!(version, 0x0001_0002 | 0x0001_0004 | 0x0001_0006)
}
// Android 16 jni.h JavaVMAttachArgs (LP64). A bad version must not
// read either pointer or touch the caller's output, even across a page end.
#[derive(PartialEq, Eq)]
struct AttachArgs {
    name: Option<Vec<u16>>,
    group: Option<u64>,
}

fn attach_args(e: &mut Engine, pointer: u64) -> Result<Option<AttachArgs>, Error> {
    if pointer == 0 {
        return Ok(Some(AttachArgs {
            name: None,
            group: None,
        }));
    }
    let version = u32::from_le_bytes(e.read(pointer, 4)?.try_into().unwrap());
    if !valid_jni_version(version) {
        return Ok(None);
    }
    let tail = pointer
        .checked_add(8)
        .ok_or_else(|| Error::JniContext("attach args overflow".into()))?;
    let pointers = e.read(tail, 16)?;
    let name = u64::from_le_bytes(pointers[..8].try_into().unwrap());
    let group = u64::from_le_bytes(pointers[8..].try_into().unwrap());
    let group = if group == 0 {
        None
    } else {
        let object = e.jni_state.refs.resolve_global(group)?;
        if !crate::java::is_thread_group(e, object)? {
            return Err(Error::InvalidJavaObject(
                "attach group is not a constructed ThreadGroup".into(),
            ));
        }
        Some(object)
    };
    let name = if name == 0 {
        None
    } else {
        let bytes = crate::strings::c_bytes(e, name)?;
        Some(
            droidvm_apk::mutf8::decode_with_limit(&bytes, crate::strings::MAX_UNITS)
                .map_err(|_| Error::InvalidJavaString("invalid JNI attach name".into()))?,
        )
    };
    Ok(Some(AttachArgs { name, group }))
}

fn attach_native(
    e: &mut Engine,
    slot: u32,
    out: u64,
    args: Option<&AttachArgs>,
) -> Result<(), Error> {
    if main_peer(e).is_none() || !crate::pthread::running_child(e)? {
        return Err(Error::UnsupportedJvm(slot));
    }
    let resume = e
        .jni_state
        .environments
        .get(&e.current_tid)
        .and_then(|r| r.attaching);
    let group = if let Some(pending) = resume {
        if pending.daemon != (slot == 7) {
            return Err(Error::JniContext("changed attach mode on retry".into()));
        }
        if let Some(lock) = e.scheduler.monitor_retry() {
            if lock != pending.waiting_on {
                return Err(Error::JniContext("attach lock mismatch".into()));
            }
            monitor_state(e, None)?;
        }
        // A different guest thread may have unmapped or protected the
        // destination while this constructor waited for a monitor.
        if let Err(err) = crate::libc_memory::access(e, out, 8, true) {
            let record = e.jni_state.environments[&e.current_tid];
            record.preflight_release(e)?;
            if !crate::java::monitor::contended(e, pending.waiting_on)? {
                e.scheduler.poll_timers()?;
                e.scheduler.reserve_wakes(2)?;
                e.scheduler.release_monitor(pending.waiting_on)?;
            }
            record.release(e)?;
            e.jni_state.environments.remove(&e.current_tid);
            pending.discard(e)?;
            return Err(err);
        }
        pending.group
    } else {
        crate::libc_memory::access(e, out, 8, true)?;
        crate::java::attach_group(e, args.and_then(|a| a.group))?
    };
    let daemon = slot == 7;
    let index = e.jni_state.next_peer;
    let checkpoint = e.objects.next;
    let (env, _) = install_env_with_mode(e, daemon)?;
    let record = e.jni_state.environments[&e.current_tid];
    let result = crate::java::attach_peer(
        e,
        record.thread(),
        group,
        args.and_then(|a| a.name.as_deref()),
        daemon,
        resume,
    );
    let (peer, name) = match result {
        Ok(crate::java::Attachment::Ready(peer, name)) => (peer, name),
        Ok(crate::java::Attachment::Blocked(pending)) => {
            e.jni_state
                .environments
                .get_mut(&e.current_tid)
                .unwrap()
                .attaching = Some(pending);
            return Err(Error::MonitorBlocked(pending.waiting_on));
        }
        // Thread::Attach clears the constructor exception before unregister.
        // addUnstarted rejected the destroyed group before insertion. The
        // fresh lock has no waiters and nativePeer has not been assigned.
        Err(Error::UncaughtJavaException { object })
            if super::pending(e) == Some(object)
                && crate::java::pending_exception_class(e)
                    == Some("java/lang/IllegalThreadStateException") =>
        {
            e.jni_state.pending_exceptions.remove(&e.current_tid);
            record.release(e)?;
            e.jni_state.refs.release_thread(e.current_tid);
            e.jni_state.environments.remove(&e.current_tid);
            e.write_u64(out, 0)?;
            return status(e, -1);
        }
        Err(error) => {
            record.release(e)?;
            e.jni_state.environments.remove(&e.current_tid);
            // A suspended constructor already exposed its native identity.
            // Only reclaim the unpublished tail after both cleanups succeeded.
            // Published addresses remain retired permanently on normal detach.
            if resume.is_none()
                && e.objects.next == checkpoint
                && e.jni_state.next_peer == index + 1
            {
                e.jni_state.next_peer = index;
            }
            return Err(error);
        }
    };
    let record = e.jni_state.environments.get_mut(&e.current_tid).unwrap();
    record.attaching = None;
    record.java_peer = Some(peer);
    record.cached_name = Some(name);
    e.write_u64(out, env)?;
    status(e, 0)
}

fn detach_current(e: &mut Engine) -> Result<(), Error> {
    let pending = super::pending(e).is_some();
    let record = e.jni_state.environments[&e.current_tid];
    // A bare JNIEnv has no Thread.dispatchUncaughtException receiver.
    e.jni_state
        .refs
        .check_detach(e.current_tid, pending && record.java_peer.is_none())?;
    record.preflight_release(e)?;
    if let Some(Detach::Group(lock) | Detach::Join(lock)) = record.detach {
        if let Some(retry) = e.scheduler.monitor_retry() {
            if retry != lock {
                return Err(Error::JniContext("detach lock mismatch".into()));
            }
            monitor_state(e, None)?;
        }
    }
    let phase = match record.detach {
        None => crate::java::monitor::detach(e, record.java_peer.is_some())?,
        Some(Detach::Group(_)) => Some(crate::java::terminate_peer(e)?),
        Some(join) => Some(join),
    };
    e.jni_state
        .environments
        .get_mut(&e.current_tid)
        .unwrap()
        .detach = phase;
    match phase {
        Some(Detach::Group(group)) => return Err(Error::MonitorBlocked(group)),
        Some(Detach::Join(lock)) => crate::java::monitor::notify_joiners(e, lock)?,
        None => {}
    }
    record.release(e)?;
    e.jni_state.refs.release_thread(e.current_tid);
    e.jni_state.environments.remove(&e.current_tid);
    Ok(())
}

/// Handle the `JavaVM` ABI. Unimplemented lifecycle operations never claim `JNI_OK`.
pub fn jvm_call(e: &mut Engine, slot: u32) -> Result<(), Error> {
    if !matches!(slot, 3..=7) {
        return Err(Error::UnsupportedJvm(slot));
    }
    let vm = e.reg(0)?;
    let out = e.arg(0)?;
    if vm == 0 || (matches!(slot, 4 | 6 | 7) && out == 0) {
        return status(e, -1);
    }
    let attached = e.jni_state.environments.get(&e.current_tid).map(|r| r.env);
    if slot == JVM_GET_ENV && attached.is_none() {
        e.write_u64(out, 0)?;
        return status(e, -2);
    }
    if slot == 5 && attached.is_none() {
        return status(e, -1);
    }
    valid_vm(e)?;
    if e.jni_state
        .environments
        .get(&e.current_tid)
        .is_some_and(|r| r.attaching.is_some())
    {
        if !matches!(slot, 4 | 7) {
            return Err(Error::JniContext("incomplete thread attachment".into()));
        }
        return attach_native(e, slot, out, None);
    }
    match slot {
        JVM_GET_ENV => {
            let version = e.arg(1)? as u32;
            // ART's default JNI handler specially accepts 1.1; Attach does not.
            if !valid_jni_version(version) && version != 0x0001_0001 {
                return status(e, -3);
            }
            e.write_u64(out, attached.expect("detached case returned above"))?;
            status(e, 0)
        }
        5 if e.current_tid != e.process_id => {
            if e.jni_state.environments[&e.current_tid].java_started {
                return Err(Error::GuestAbort(
                    "cannot detach a Java-started thread".into(),
                ));
            }
            detach_current(e)?;
            status(e, 0)
        }
        4 | 7 => {
            if let Some(env) = attached {
                e.write_u64(out, env)?;
                return status(e, 0); // Already attached: ignore raw args/version/daemon request.
            }
            let Some(args) = attach_args(e, e.arg(1)?)? else {
                return status(e, -3);
            };
            attach_native(e, slot, out, Some(&args))
        }
        _ => Err(Error::UnsupportedJvm(slot)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};
    use unicorn_engine::{uc_error, unicorn_const::Prot};
    fn fixture() -> (Engine, u64, u64, u64) {
        let mut e = Engine::new().unwrap();
        let (vm, _) = install_jvm(&mut e).unwrap();
        let (env, _) = install_env(&mut e).unwrap();
        let out = e.alloc_data(24, 8).unwrap();
        e.write(out, &[0xcc; 24]).unwrap();
        (e, vm, env, out)
    }
    fn invoke(e: &mut Engine, slot: u32, vm: u64, out: u64, arg: u64) -> Result<u64, Error> {
        for (r, v) in [
            (RegisterARM64::X0, vm),
            (RegisterARM64::X1, out),
            (RegisterARM64::X2, arg),
        ] {
            e.uc.reg_write(r, v).unwrap();
        }
        jvm_call(e, slot)?;
        e.reg(0)
    }
    #[test]
    fn vm_and_env_are_stable_reserved_slots_are_null_and_managed_threads_share_only_the_table() {
        let mut e = Engine::new().unwrap();
        assert!(matches!(install_env(&mut e), Err(Error::JniContext(_))));
        let (vm, vm_hooks) = install_jvm(&mut e).unwrap();
        let (env, hooks) = install_env(&mut e).unwrap();
        assert_eq!(vm_hooks.len(), 5);
        assert_eq!(e.read(e.read_u64(vm).unwrap(), 24).unwrap(), [0; 24]);
        assert_eq!(e.read(e.read_u64(env).unwrap(), 32).unwrap(), [0; 32]);
        let cursors = (e.next_code, e.next_data);
        assert_eq!(install_jvm(&mut e).unwrap(), (vm, vm_hooks));
        assert_eq!(install_env(&mut e).unwrap(), (env, hooks.clone()));
        assert_eq!((e.next_code, e.next_data), cursors);
        crate::tls::install_test_context(&mut e, 2);
        let (other, other_hooks) = install_env(&mut e).unwrap(); // Explicit VM-managed fixture.
        assert_ne!(other, env);
        assert_eq!(e.read_u64(other).unwrap(), e.read_u64(env).unwrap());
        assert_eq!(other_hooks, hooks);
        assert_eq!(install_jvm(&mut e).unwrap().0, vm);
    }
    #[test]
    fn get_env_uses_android_versions_and_exact_output_width_and_preserves_output_on_bad_version() {
        let (mut e, vm, env, out) = fixture();
        for version in [
            0x0001_0001,
            0x0001_0002,
            0x0001_0004,
            0x0001_0006,
            0xdead_beef_0001_0006,
        ] {
            assert_eq!(invoke(&mut e, 6, vm, out + 4, version).unwrap(), 0);
            assert_eq!(e.read_u64(out + 4).unwrap(), env);
            assert_eq!(e.read(out, 4).unwrap(), [0xcc; 4]);
            assert_eq!(e.read(out + 12, 12).unwrap(), [0xcc; 12]);
        }
        e.write(out, &[0xcc; 24]).unwrap();
        for version in [0, 0x0001_0003, 0x0001_0008, u64::MAX] {
            assert_eq!(
                invoke(&mut e, 6, vm, out + 4, version).unwrap(),
                0xffff_fffd
            );
            assert_eq!(e.read(out, 24).unwrap(), [0xcc; 24]);
        }
        assert_eq!(invoke(&mut e, 6, 0, out, 0x0001_0006).unwrap(), 0xffff_ffff);
        assert_eq!(invoke(&mut e, 6, vm, 0, 0x0001_0006).unwrap(), 0xffff_ffff);
    }
    #[test]
    fn native_unattached_thread_get_env_clears_output_before_version_check_and_cannot_use_main_env()
    {
        let (mut e, vm, env, out) = fixture();
        crate::tls::install_test_context(&mut e, 2);
        assert!(!is_attached(&e));
        assert_eq!(
            invoke(&mut e, 6, vm, out, 0x0001_0008).unwrap(),
            0xffff_fffe
        );
        assert_eq!(e.read_u64(out).unwrap(), 0);
        assert_eq!(e.read(out + 8, 16).unwrap(), [0xcc; 16]);
        e.uc.reg_write(RegisterARM64::X0, env).unwrap();
        assert!(matches!(validate_env(&e), Err(Error::JniContext(_))));
        assert_eq!(invoke(&mut e, 5, vm, 0, 0).unwrap(), 0xffff_ffff);
        assert!(!is_attached(&e));
    }
    #[test]
    fn already_attached_attach_ignores_args_but_new_attach_and_runtime_teardown_never_fake_success()
    {
        let (mut e, vm, env, out) = fixture();
        for slot in [4, 7] {
            assert_eq!(invoke(&mut e, slot, vm, out, u64::MAX).unwrap(), 0);
            assert_eq!(e.read_u64(out).unwrap(), env);
        }
        for slot in [3, 5] {
            assert!(
                matches!(invoke(&mut e, slot, vm, 0, 0), Err(Error::UnsupportedJvm(n)) if n==slot)
            );
            assert!(is_attached(&e));
        }
        crate::tls::install_test_context(&mut e, 2);
        let args = e.alloc_data(24, 8).unwrap();
        for slot in [4, 7] {
            e.write(out, &[0xcc; 24]).unwrap();
            e.write_u32(args, 0x0001_0001).unwrap();
            assert_eq!(invoke(&mut e, slot, vm, out, args).unwrap(), 0xffff_fffd);
            e.write_u32(args, 0x0001_0006).unwrap();
            assert!(
                matches!(invoke(&mut e, slot, vm, out, args), Err(Error::UnsupportedJvm(n)) if n==slot)
            );
            assert!(
                matches!(invoke(&mut e, slot, vm, out, 0), Err(Error::UnsupportedJvm(n)) if n==slot)
            );
            assert_eq!(e.read(out, 24).unwrap(), [0xcc; 24]);
            assert!(!is_attached(&e));
        }
    }
    #[test]
    fn secondary_detach_expires_the_environment_and_locals_but_not_global_refs() {
        let (mut e, vm, main, out) = fixture();
        let leader = e.current_tid;
        let tp = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap();
        crate::tls::install_test_context(&mut e, 2);
        let (child, _) = install_env(&mut e).unwrap();
        let object = e.new_string("thread").unwrap();
        let reference = |e: &mut Engine, slot| {
            e.set_ret(child).unwrap();
            e.uc.reg_write(RegisterARM64::X1, object).unwrap();
            super::super::call(e, slot).unwrap();
            e.reg(0).unwrap()
        };
        let local = reference(&mut e, 25);
        let global = reference(&mut e, 21);
        assert_eq!(invoke(&mut e, 5, vm, 0, 0).unwrap(), 0);
        assert!(!is_attached(&e));
        assert_eq!(invoke(&mut e, 5, vm, 0, 0).unwrap(), u64::from(u32::MAX));
        assert_eq!(invoke(&mut e, 6, vm, out, 0x10006).unwrap(), 0xffff_fffe);
        assert_eq!(e.read_u64(out).unwrap(), 0);
        let (new, _) = install_env(&mut e).unwrap();
        assert_ne!(new, child);
        e.set_ret(child).unwrap();
        assert!(validate_env(&e).is_err());
        assert!(crate::jni::resolve_reference(&e, local).is_err());
        assert_eq!(crate::jni::resolve_reference(&e, global).unwrap(), object);
        e.current_tid = leader;
        e.uc.reg_write(RegisterARM64::TPIDR_EL0, tp).unwrap();
        assert_eq!(invoke(&mut e, 6, vm, out, 0x10006).unwrap(), 0);
        assert_eq!(e.read_u64(out).unwrap(), main);
        assert_eq!(crate::jni::resolve_reference(&e, global).unwrap(), object);
    }

    #[test]
    fn unframed_guest_object_results_are_local_and_expire_on_detach() {
        let (mut e, vm, main, _) = fixture();
        crate::tls::install_test_context(&mut e, 2);
        let (child, _) = install_env(&mut e).unwrap();
        let guest = |e: &mut Engine, env, slot, arg| -> Result<u64, Error> {
            e.set_ret(env)?;
            e.uc.reg_write(RegisterARM64::X1, arg)?;
            crate::jni::guest_call(e, slot)?;
            e.reg(0)
        };
        assert!(guest(&mut e, main, 176, 3).is_err());
        let array = guest(&mut e, child, 176, 3).unwrap();
        let id = crate::jni::resolve_reference(&e, array).unwrap();
        assert_ne!(id, array);
        assert_eq!(guest(&mut e, child, 171, array).unwrap(), 3);
        let first = guest(&mut e, child, 31, array).unwrap();
        let second = guest(&mut e, child, 31, array).unwrap();
        assert_ne!(first, second);
        let class = crate::jni::resolve_reference(&e, second).unwrap();
        assert_eq!(crate::jni::resolve_reference(&e, first).unwrap(), class);
        guest(&mut e, child, 23, first).unwrap();
        assert!(crate::jni::resolve_reference(&e, first).is_err());
        assert_eq!(crate::jni::resolve_reference(&e, second).unwrap(), class);
        assert_eq!(invoke(&mut e, 5, vm, 0, 0).unwrap(), 0);
        assert!(guest(&mut e, child, 4, 0).is_err());
        for expired in [array, second] {
            assert!(crate::jni::resolve_reference(&e, expired).is_err());
        }
    }

    #[test]
    fn secondary_detach_cannot_discard_native_frames_or_pending_exceptions() {
        let (mut e, vm, _, out) = fixture();
        crate::tls::install_test_context(&mut e, 2);
        let (child, _) = install_env(&mut e).unwrap();
        crate::jni::native_frame(&mut e, |e| {
            assert!(matches!(invoke(e, 5, vm, 0, 0), Err(Error::GuestAbort(_))));
            assert!(is_attached(e));
            Ok(())
        })
        .unwrap();
        let class = e.intern_class("java/lang/NoSuchMethodError").unwrap();
        e.set_ret(child).unwrap();
        e.uc.reg_write(RegisterARM64::X1, class).unwrap();
        e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
        crate::jni::call(&mut e, 14).unwrap();
        let exception = crate::jni::pending(&e).unwrap();
        assert!(matches!(
            invoke(&mut e, 5, vm, 0, 0),
            Err(Error::JniContext(_))
        ));
        assert_eq!(crate::jni::pending(&e), Some(exception));
        assert_eq!(invoke(&mut e, 6, vm, out, 0x10006).unwrap(), 0);
        assert_eq!(e.read_u64(out).unwrap(), child);
        crate::jni::call(&mut e, 17).unwrap();
        assert_eq!(invoke(&mut e, 5, vm, 0, 0).unwrap(), 0);
    }

    #[test]
    fn attach_decodes_pointer_fields_after_version_and_preserves_utf16_units() {
        let (mut e, vm, _, out) = fixture();
        let address = e.alloc_data(24, 8).unwrap();
        let text = e.alloc_data(32, 8).unwrap();
        let units = [0, 0xd800, 0x4e2d, 0xd83d, 0xde00];
        let mut bytes = droidvm_apk::mutf8::encode(&units);
        bytes.push(0);
        e.write(text, &bytes).unwrap();
        e.write_u32(address, 0x10006).unwrap();
        e.write_u32(address + 4, u32::MAX).unwrap();
        e.write_u64(address + 8, text).unwrap();
        e.write_u64(address + 16, 0).unwrap();
        crate::tls::install_test_context(&mut e, 2);
        let args = attach_args(&mut e, address).unwrap().unwrap();
        assert_eq!(args.name.as_deref(), Some(units.as_slice()));
        assert_eq!(args.group, None);
        e.write(text, &[0]).unwrap();
        assert_eq!(
            attach_args(&mut e, address).unwrap().unwrap().name,
            Some(vec![])
        );
        e.write_u64(address + 8, 0).unwrap();
        assert!(attach_args(&mut e, address).unwrap() == attach_args(&mut e, 0).unwrap());
        e.write_u64(address + 16, u64::MAX).unwrap();
        for slot in [4, 7] {
            assert!(matches!(
                invoke(&mut e, slot, vm, out, address),
                Err(Error::InvalidJavaObject(_))
            ));
            assert_eq!(e.read(out, 24).unwrap(), [0xcc; 24]);
            assert!(!is_attached(&e));
        }
    }

    #[test]
    fn attach_requires_a_live_global_thread_group_across_threads() {
        let (mut e, vm, env, out) = fixture();
        let class = e.intern_class("java/lang/ThreadGroup").unwrap();
        let id = crate::java::test_main_group(&mut e);
        let call = |e: &mut Engine, slot, first, second| {
            e.set_ret(env).unwrap();
            e.uc.reg_write(RegisterARM64::X1, first).unwrap();
            e.uc.reg_write(RegisterARM64::X2, second).unwrap();
            crate::jni::guest_call(e, slot).unwrap();
            e.reg(0).unwrap()
        };
        let local = call(&mut e, 25, id, 0);
        let global = call(&mut e, 21, local, 0);
        let expired = call(&mut e, 21, local, 0);
        call(&mut e, 22, expired, 0);
        let wrong = call(&mut e, 21, class, 0);
        let args = e.alloc_data(24, 8).unwrap();
        e.write_u32(args, 0x10006).unwrap();
        e.write_u64(args + 8, 0).unwrap();
        crate::tls::install_test_context(&mut e, 2);
        for bad in [local, id, expired, wrong] {
            e.write_u64(args + 16, bad).unwrap();
            assert!(matches!(
                invoke(&mut e, 4, vm, out, args),
                Err(Error::InvalidJavaObject(_))
            ));
            assert_eq!(e.read(out, 24).unwrap(), [0xcc; 24]);
            assert!(!is_attached(&e));
        }
        e.write_u64(args + 16, global).unwrap();
        assert_eq!(attach_args(&mut e, args).unwrap().unwrap().group, Some(id));
    }

    #[test]
    fn attach_bad_version_precedes_unreadable_pointer_fields() {
        let (mut e, vm, _, out) = fixture();
        crate::tls::install_test_context(&mut e, 2);
        let page = 0x7900_0000;
        e.uc.mem_map(page, crate::PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        let args = page + crate::PAGE - 8;
        for slot in [4, 7] {
            e.write_u32(args, 0x10001).unwrap();
            assert_eq!(invoke(&mut e, slot, vm, out, args).unwrap(), 0xffff_fffd);
            e.write_u32(args, 0x10004).unwrap();
            assert!(matches!(
                invoke(&mut e, slot, vm, out, args),
                Err(Error::Unicorn(uc_error::READ_UNMAPPED))
            ));
            assert_eq!(e.read(out, 24).unwrap(), [0xcc; 24]);
            assert!(!is_attached(&e));
        }
    }

    #[test]
    fn invalid_vm_environment_and_protected_outputs_are_explicit_errors() {
        let (mut e, vm, env, out) = fixture();
        assert!(matches!(
            invoke(&mut e, 6, vm + 8, out, 0x0001_0006),
            Err(Error::JniContext(_))
        ));
        e.uc.reg_write(RegisterARM64::X0, vm).unwrap();
        assert!(matches!(validate_env(&e), Err(Error::JniContext(_))));
        e.uc.reg_write(RegisterARM64::X0, env).unwrap();
        validate_env(&e).unwrap();
        let page = 0x7900_0000;
        e.uc.mem_map(page, crate::PAGE, Prot::READ).unwrap();
        assert!(matches!(
            invoke(&mut e, 6, vm, page, 0x0001_0006),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        // Bad version does not dereference a non-NULL output pointer.
        assert_eq!(invoke(&mut e, 6, vm, u64::MAX, 0).unwrap(), 0xffff_fffd);
        crate::tls::install_test_context(&mut e, 2);
        assert!(matches!(
            invoke(&mut e, 6, vm, page, 0x0001_0006),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        for slot in [0, 1, 2, 8] {
            assert!(
                matches!(invoke(&mut e, slot, vm, out, 0), Err(Error::UnsupportedJvm(n)) if n==slot)
            );
        }
    }
    #[test]
    fn cached_native_env_and_function_pointer_work_across_managed_invocations_without_reallocation()
    {
        let (mut e, vm, env, _) = fixture();
        let function = e.read_u64(e.read_u64(env).unwrap() + 4 * 8).unwrap();
        e.uc.reg_write(RegisterARM64::X20, function).unwrap();
        e.uc.reg_write(RegisterARM64::X21, env).unwrap();
        let base = e
            .words_stub(&[
                0xa9bf_7bfd,
                0xaa15_03e0,
                0xd63f_0280,
                0xaa00_03f3,
                0xd280_00c0,
                0xf2a0_0020,
                0xa8c1_7bfd,
                0xd65f_03c0,
            ])
            .unwrap();
        e.export("JNI_OnLoad", base);
        let module = Module {
            name: "cached-env.so".into(),
            base,
            size: 32,
        };
        let cursors = (e.next_code, e.next_data);
        for _ in 0..2 {
            e.run_onload(&module).unwrap();
            assert_eq!(e.uc.reg_read(RegisterARM64::X19).unwrap(), 0x0001_0006);
            assert_eq!(e.jvm, vm);
            assert_eq!(e.jni_state.environments[&1].env, env);
            assert_eq!((e.next_code, e.next_data), cursors);
        }
    }
}
