//! Cooperative Java threads have real bionic state but no native entry PC.
//! Only a top-level host boundary can enter a fresh managed continuation.
use super::{lifecycle, Attributes, Context, Engine, Error};
use crate::{jni, pthread_attr};

pub(super) struct Task {
    tid: u32,
    record: u64,
    peer: u64,
    context: Context,
    outcome: Option<Result<(), Error>>,
}

impl Task {
    fn select<T>(
        &mut self,
        e: &mut Engine,
        f: impl FnOnce(&mut Engine, &mut Self) -> Result<T, Error>,
    ) -> Result<T, Error> {
        let parent = e.uc.context_init()?;
        let tid = e.current_tid;
        e.uc.context_restore(&self.context)?;
        e.current_tid = self.tid;
        let result = f(e, self);
        e.current_tid = tid;
        e.uc.context_restore(&parent)?;
        result
    }

    fn resume(&mut self, e: &mut Engine) -> Result<(), Error> {
        if self.outcome.is_none() {
            // A blocked join notification resumes detach only. Keep the
            // original guest result even across a failed cleanup attempt.
            self.outcome = Some(match crate::java::run_thread(e, self.peer) {
                Err(Error::UncaughtJavaException { object }) => jni::raise(e, object),
                result => result,
            });
        }
        jni::unbind_java_thread(e)?;
        lifecycle::exit_managed(e, self.record)?;
        self.outcome.take().expect("completed Java thread")
    }
}

pub(crate) fn create(
    e: &mut Engine,
    peer: u64,
    stack_size: u64,
    daemon: bool,
) -> Result<(), Error> {
    e.require_idle_execution()?;
    if stack_size != 0 {
        return Err(Error::Scheduler(
            "custom Java stack size unavailable".into(),
        ));
    }
    super::install(e)?;
    let unavailable = || Error::Scheduler("Java pthread allocation unavailable".into());
    e.pthreads
        .managed
        .try_reserve(1)
        .map_err(|_| unavailable())?;
    let mut attr = Attributes::load(e, 0)?;
    attr.flags |= pthread_attr::DETACHED;
    // Android 16 ART thread.cc FixStackSize, arm64 implicit checks,
    // default -Xss=0 and no sanitizer.
    attr.size = 1024 * 1024 + 2 * 8192;
    let mut task = super::spawn(e, attr, None, 0, peer, |_, tid, record, context| {
        Ok(Task {
            tid,
            record,
            peer,
            context,
            outcome: None,
        })
    })?
    .ok_or_else(unavailable)?;
    task.select(e, |e, child| {
        if let Err(error) = super::start(e) {
            e.signal_masks.remove(child.tid);
            e.thread_names.remove(child.tid);
            lifecycle::reap(e, child.record)?;
            return Err(error);
        }
        let prepared =
            e.uc.context_save(&mut child.context)
                .map_err(Error::from)
                .and_then(|()| jni::bind_java_thread(e, child.peer, daemon));
        if prepared.is_err() {
            lifecycle::exit_managed(e, child.record)?;
        }
        prepared
    })?;
    e.pthreads.managed.push_back(task);
    Ok(())
}

impl Engine {
    /// Number of Java-started threads awaiting a managed scheduling boundary.
    pub fn pending_java_threads(&self) -> usize {
        self.pthreads.managed.len()
    }

    /// Run up to `limit` queued Java threads in start order, including new
    /// children up to that bound. Each runs to completion without preemption.
    ///
    /// # Errors
    /// Returns the first execution or cleanup failure. A blocked detach can
    /// resume after the owning monitor has been released.
    pub fn run_pending_java_threads(&mut self, limit: usize) -> Result<usize, Error> {
        self.require_idle_execution()?;
        self.java_methods.check_thread_switch()?;
        for i in 0..limit {
            let Some(mut task) = self.pthreads.managed.pop_front() else {
                return Ok(i);
            };
            let result = task.select(self, |e, child| child.resume(e));
            if matches!(result, Err(Error::MonitorBlocked(_)))
                && self.pthreads.children.contains_key(&task.record)
            {
                self.pthreads.managed.push_front(task);
            }
            result?;
        }
        Ok(limit)
    }
}
