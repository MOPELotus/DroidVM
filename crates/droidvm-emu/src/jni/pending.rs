//! Per-thread pending exceptions. Android 16 ART, `runtime/jni/jni_internal.cc`
//! lines 780–823. Pending exceptions keep VM identities independently
//! of the local references returned to native callers by `ExceptionOccurred`.
use crate::{Engine, Error};

pub(super) struct Exception {
    object: u64,
    registration: Option<crate::RegistrationFailure>,
}

pub(crate) fn registration_failure(e: &Engine) -> Option<crate::RegistrationFailure> {
    e.jni_state
        .pending_exceptions
        .get(&e.current_tid)
        .and_then(|ex| ex.registration)
}

pub(crate) fn pending(e: &Engine) -> Option<u64> {
    e.jni_state
        .pending_exceptions
        .get(&e.current_tid)
        .map(|ex| ex.object)
}

// The Java boundary validates that this handle denotes a constructed
// Throwable. Host execution failures must never be converted here.
#[cfg(test)]
fn raise(e: &mut Engine, throwable: u64) -> Result<(), Error> {
    raise_with_origin(e, throwable, None)
}

pub(super) fn raise_with_origin(
    e: &mut Engine,
    throwable: u64,
    registration: Option<crate::RegistrationFailure>,
) -> Result<(), Error> {
    if throwable == 0 {
        return Err(Error::JniContext("null pending exception".into()));
    }
    let exceptions = &mut e.jni_state.pending_exceptions;
    if exceptions.contains_key(&e.current_tid) {
        return Err(Error::JniContext(
            "current thread already has a pending exception".into(),
        ));
    }
    exceptions.try_reserve(1).map_err(|_| {
        Error::Allocation("JNI pending exception registry allocation failed".into())
    })?;
    exceptions.insert(
        e.current_tid,
        Exception {
            object: throwable,
            registration,
        },
    );
    Ok(())
}

// Only the Java-to-native return boundary consumes a pending exception.
// Direct host calls keep the exception and registration diagnostics intact.
pub(crate) fn managed_return<T>(
    e: &mut Engine,
    tid: u32,
    result: Result<T, Error>,
) -> Result<T, Error> {
    if e.current_tid != tid {
        return Err(Error::JniContext(
            "native return on a different managed thread".into(),
        ));
    }
    match &result {
        Err(Error::UncaughtJavaException { object }) => {
            if pending(e) != Some(*object) {
                return Err(Error::JniContext(
                    "native return exception identity mismatch".into(),
                ));
            }
            e.jni_state.pending_exceptions.remove(&tid);
        }
        Ok(_) if pending(e).is_some() => {
            return Err(Error::JniContext(
                "native success with a pending exception".into(),
            ))
        }
        _ => {}
    }
    result
}

// ART Thread::HandleUncaughtExceptions clears the pending root before
// managed dispatch. Restore it on host failure, including its origin.
pub(crate) fn dispatch_uncaught(e: &mut Engine, prefix: String) -> Result<(), Error> {
    let tid = e.current_tid;
    let original = e
        .jni_state
        .pending_exceptions
        .remove(&tid)
        .ok_or_else(|| Error::JniContext("missing uncaught exception".into()))?;
    if let Err(err) = crate::java::describe_uncaught(e, original.object, prefix) {
        e.jni_state.pending_exceptions.insert(tid, original);
        return Err(err);
    }
    Ok(())
}

pub(super) fn call(e: &mut Engine, slot: u32) -> Result<(), Error> {
    match slot {
        15 => e.set_ret(pending(e).unwrap_or(0)),
        // ART clears the exception while executing printStackTrace, then
        // restores the original identity. Propagate VM failures after restore.
        16 => {
            let tid = e.current_tid;
            let Some(original) = e.jni_state.pending_exceptions.remove(&tid) else {
                return Ok(());
            };
            let result = crate::java::describe_exception(e, original.object);
            e.jni_state.pending_exceptions.insert(tid, original);
            result
        }
        17 => {
            e.jni_state.pending_exceptions.remove(&e.current_tid);
            Ok(())
        }
        228 => e.set_ret(u64::from(pending(e).is_some())),
        _ => Err(Error::UnsupportedJni(slot)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{jni, tls, RegisterARM64};

    fn attached() -> (Engine, u64) {
        let mut e = Engine::new().unwrap();
        jni::install_jvm(&mut e).unwrap();
        let (env, _) = jni::install_env(&mut e).unwrap();
        (e, env)
    }

    fn invoke(e: &mut Engine, env: u64, slot: u32) -> u64 {
        e.set_ret(env).unwrap();
        jni::validate_env(e).unwrap();
        jni::call(e, slot).unwrap();
        e.reg(0).unwrap()
    }

    fn check(e: &mut Engine, env: u64, expected: Option<u64>) {
        let cursor = e.objects.next;
        for _ in 0..2 {
            assert_eq!(invoke(e, env, 228), u64::from(expected.is_some()));
            assert_eq!(invoke(e, env, 15), expected.unwrap_or(0));
            assert_eq!(pending(e), expected);
        }
        assert_eq!(e.objects.next, cursor);
    }

    #[test]
    fn managed_return_only_transfers_the_matching_throwable_once() {
        let (mut e, env) = attached();
        let tid = e.current_tid;
        let object = e.new_object(0).unwrap();
        let thrown = |object| Err::<(), _>(Error::UncaughtJavaException { object });
        raise(&mut e, object).unwrap();
        for (thread, result) in [
            (tid + 1, thrown(object)),
            (tid, thrown(object + 1)),
            (tid, Ok(())),
        ] {
            assert!(matches!(
                managed_return(&mut e, thread, result),
                Err(Error::JniContext(_))
            ));
            check(&mut e, env, Some(object));
        }
        assert!(matches!(
            managed_return::<()>(&mut e, tid, Err(Error::Timeout(5))),
            Err(Error::Timeout(5))
        ));
        check(&mut e, env, Some(object));
        assert!(
            matches!(managed_return(&mut e,tid,thrown(object)),Err(Error::UncaughtJavaException{object:id}) if id==object)
        );
        check(&mut e, env, None);
        assert!(managed_return(&mut e, tid, thrown(object)).is_err());
        managed_return(&mut e, tid, Ok(())).unwrap();
    }

    #[test]
    fn queries_preserve_identity_and_clear_is_idempotent() {
        let (mut e, env) = attached();
        // The state layer receives opaque, already validated VM identities.
        let object = e.new_object(0).unwrap();
        check(&mut e, env, None);
        raise(&mut e, object).unwrap();
        check(&mut e, env, Some(object));
        invoke(&mut e, env, 17);
        check(&mut e, env, None);
        invoke(&mut e, env, 17);
        check(&mut e, env, None);
        raise(&mut e, object).unwrap();
        check(&mut e, env, Some(object));
        assert_eq!(e.unknown_slots, Vec::<u32>::new());
    }

    #[test]
    fn null_replacement_and_unsupported_operations_leave_state_unchanged() {
        let (mut e, env) = attached();
        let first = e.new_object(0).unwrap();
        let second = e.new_object(0).unwrap();
        assert!(matches!(raise(&mut e, 0), Err(Error::JniContext(_))));
        check(&mut e, env, None);
        raise(&mut e, first).unwrap();
        for candidate in [0, first, second] {
            assert!(matches!(
                raise(&mut e, candidate),
                Err(Error::JniContext(_))
            ));
            check(&mut e, env, Some(first));
        }
        assert!(matches!(call(&mut e, 14), Err(Error::UnsupportedJni(14))));
        check(&mut e, env, Some(first));
        invoke(&mut e, env, 17);
        raise(&mut e, second).unwrap();
        check(&mut e, env, Some(second));
    }

    #[test]
    fn managed_threads_share_the_table_but_clear_only_their_own_exception() {
        let (mut e, main_env) = attached();
        let main_tid = e.current_tid;
        let main_tp = e.uc.reg_read(RegisterARM64::TPIDR_EL0).unwrap();
        let first = e.new_object(0).unwrap();
        let second = e.new_object(0).unwrap();
        let reason = Some(crate::RegistrationFailure::NullSignature);
        raise_with_origin(&mut e, first, reason).unwrap();
        assert_eq!(e.pending_registration_failure(), reason);

        let (_, child_tp) = tls::install_test_context(&mut e, 2);
        let (child_env, _) = jni::install_env(&mut e).unwrap();
        assert_ne!(main_env, child_env);
        assert_eq!(
            e.read_u64(main_env).unwrap(),
            e.read_u64(child_env).unwrap()
        );
        check(&mut e, child_env, None);
        raise(&mut e, second).unwrap();
        check(&mut e, child_env, Some(second));
        assert_eq!(e.pending_registration_failure(), None);

        e.current_tid = main_tid;
        e.uc.reg_write(RegisterARM64::TPIDR_EL0, main_tp).unwrap();
        check(&mut e, main_env, Some(first));
        assert_eq!(e.pending_registration_failure(), reason);
        invoke(&mut e, main_env, 17);
        assert_eq!(e.pending_registration_failure(), None);
        check(&mut e, main_env, None);

        e.current_tid = 2;
        e.uc.reg_write(RegisterARM64::TPIDR_EL0, child_tp).unwrap();
        check(&mut e, child_env, Some(second));
        invoke(&mut e, child_env, 17);
        check(&mut e, child_env, None);
        assert!(e.jni_state.pending_exceptions.is_empty());
    }
}
