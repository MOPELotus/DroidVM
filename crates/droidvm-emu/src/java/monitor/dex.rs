//! Explicit DEX monitor instructions. One stack per interpreter invocation,
//! sharing the ART ownership word with JNI but never consuming JNI roots.
use super::{enter, exit, jni, publish, release_waiters, word, Engine, Error, OWNER};

#[derive(Default)]
pub(in crate::java) struct DexLocks(Vec<(usize, u64)>);

impl DexLocks {
    pub(in crate::java) fn acquire(
        &mut self,
        e: &mut Engine,
        depth: usize,
        object: u64,
    ) -> Result<(), Error> {
        let old = word(e, object)?;
        let id = jni::thin_lock_id(e)?;
        if old != 0 && old & OWNER != id {
            // Retrying the outer JNI call could replay earlier DEX side effects.
            return Err(Error::JavaLinkingUnavailable(
                "contended DEX monitor needs frame suspension".into(),
            ));
        }
        let next = enter(old, id)?;
        self.0
            .try_reserve(1)
            .map_err(|_| Error::Allocation("DEX monitor roots".into()))?;
        if old == 0 {
            e.jni_state
                .monitors
                .words
                .try_reserve(1)
                .map_err(|_| Error::Allocation("DEX monitor registry".into()))?;
        }
        self.0.push((depth, object));
        publish(e, object, next);
        Ok(())
    }

    pub(in crate::java) fn release(
        &mut self,
        e: &mut Engine,
        depth: usize,
        object: u64,
    ) -> Result<(), Error> {
        if self.0.last() != Some(&(depth, object)) {
            return Err(Error::InvalidJavaMethod(
                "unbalanced DEX monitor-exit".into(),
            ));
        }
        let old = word(e, object)?;
        let id = jni::thin_lock_id(e)?;
        if old & OWNER != id {
            return Err(Error::InvalidJavaMethod(
                "lost DEX monitor ownership".into(),
            ));
        }
        if old == id {
            release_waiters(&mut e.scheduler, object)?;
        }
        publish(e, object, exit(old, id));
        self.0.pop();
        Ok(())
    }

    pub(in crate::java) fn check_leave(&self, depth: usize) -> Result<(), Error> {
        if self.0.last().is_some_and(|&(owner, _)| owner >= depth) {
            return Err(Error::InvalidJavaMethod(
                "DEX frame left with a held monitor".into(),
            ));
        }
        Ok(())
    }

    pub(in crate::java) fn unwind(mut self, e: &mut Engine, cause: Error) -> Error {
        let mut first = None;
        let mut failed = 0;
        while let Some(&(depth, object)) = self.0.last() {
            if let Err(error) = self.release(e, depth, object) {
                // A failed release leaves this entry on the stack. Do not
                // force ownership changes, but still unwind independent locks.
                self.0.pop();
                first.get_or_insert((object, error));
                failed += 1;
            }
        }
        match first {
            None => cause,
            Some((object, cleanup)) => Error::DexMonitorCleanup {
                source: Box::new(cause),
                failed,
                object,
                cleanup: Box::new(cleanup),
            },
        }
    }
}

/// Model one synchronized managed method, keeping its lock separate
/// from explicit caller locks and from JNI `MonitorEnter` roots.
pub(in crate::java) fn synchronized<T>(
    e: &mut Engine,
    object: u64,
    body: impl FnOnce(&mut Engine) -> Result<T, Error>,
) -> Result<T, Error> {
    let mut locks = DexLocks::default();
    locks.acquire(e, 0, object)?;
    match body(e) {
        Ok(result) => {
            locks.release(e, 0, object)?;
            Ok(result)
        }
        Err(error) => Err(locks.unwind(e, error)),
    }
}

#[test]
fn synchronized_method_restores_recursive_depth_on_both_return_paths() {
    let mut e = Engine::new().unwrap();
    let object = jni::start_main(&mut e).unwrap();
    let id = jni::thin_lock_id(&e).unwrap();
    let result = synchronized(&mut e, object, |e| {
        assert_eq!(word(e, object)?, id);
        let inner: Result<(), Error> = synchronized(e, object, |e| {
            assert_eq!(word(e, object)?, id + super::REENTRY);
            Err(Error::InvalidJavaMethod("test".into()))
        });
        assert!(matches!(inner, Err(Error::InvalidJavaMethod(_))));
        assert_eq!(word(e, object)?, id);
        Ok(42)
    });
    assert_eq!(result.unwrap(), 42);
    assert_eq!(word(&e, object).unwrap(), 0);
}

#[test]
fn lost_ownership_does_not_hide_the_original_failure_or_strand_other_locks() {
    let mut e = Engine::new().unwrap();
    let intact = jni::start_main(&mut e).unwrap();
    let lost = e.new_string("lost").unwrap();
    let mut locks = DexLocks::default();
    locks.acquire(&mut e, 0, intact).unwrap();
    locks.acquire(&mut e, 1, lost).unwrap();
    locks.acquire(&mut e, 1, lost).unwrap();
    // Simulate inconsistent ownership in the VM registry.
    let foreign = jni::thin_lock_id(&e).unwrap() + 1;
    publish(&mut e, lost, foreign);
    let cause = Error::InvalidJavaMethod("original".into());
    let error = locks.unwind(&mut e, cause);
    let Error::DexMonitorCleanup {
        source,
        failed,
        object,
        cleanup,
    } = error
    else {
        panic!("missing monitor cleanup failure");
    };
    assert_eq!((failed, object), (2, lost));
    assert!(matches!(*source, Error::InvalidJavaMethod(s) if s == "original"));
    assert!(matches!(*cleanup, Error::InvalidJavaMethod(s) if s.contains("ownership")));
    assert_eq!(word(&e, lost).unwrap(), foreign);
    assert_eq!(word(&e, intact).unwrap(), 0);
}
