//! Stop-only guest execution hook: global budget, quantum and import interception.
use crate::{scheduler, Engine, Error};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};
use unicorn_engine::UcHookId;

pub(crate) enum Stop {
    Slot(u64, u32),
    Interrupt(u32),
    Abort(String),
    Import(String),
    Host(u64, String),
    Budget,
    Quantum,
    Start,
    CleanupReturn,
    Resume(u64),
}
pub(crate) struct Hooks {
    id: UcHookId,
    interrupt: UcHookId,
    pending: Rc<RefCell<Option<Stop>>>,
    ready: Rc<Cell<bool>>,
    pub(crate) gate: scheduler::ResumeGate,
}
impl Hooks {
    pub(crate) fn set_ready(&self, ready: bool) {
        self.ready.set(ready);
    }
    pub(crate) fn take(&self) -> Option<Stop> {
        self.pending.borrow_mut().take()
    }
    pub(crate) fn remove(self, e: &mut Engine) -> Result<(), Error> {
        let interrupt = e.uc.remove_hook(self.interrupt);
        let code = e.uc.remove_hook(self.id);
        interrupt?;
        code?;
        Ok(())
    }
    pub(crate) fn install(
        e: &mut Engine,
        slots: HashMap<u64, u32>,
        budget: usize,
    ) -> Result<Self, Error> {
        let child_entry = e.pthreads.entry;
        let cleanup_return = e.pthreads.cleanup_return;
        let fatal = e.fatal_imports();
        let unsupported = e.unsupported_imports.clone();
        let host_imports = e.host_imports.clone();
        let pending = Rc::new(RefCell::new(None));
        let hook_pending = Rc::clone(&pending);
        let ready = Rc::new(Cell::new(false));
        let hook_ready = Rc::clone(&ready);
        let gate = scheduler::ResumeGate::default();
        let hook_gate = gate.clone();
        let mut count = 0_usize;
        let mut quantum_count = 0_usize;
        let mut trace = std::env::var_os("DROIDVM_TRACE_BUDGET")
            .filter(|v| v == "1")
            .map(|_| {
                (
                    HashMap::<u64, u64>::new(),
                    std::collections::VecDeque::<u64>::with_capacity(60),
                )
            });
        // No host dispatch/nested emulation under the Unicorn mutable borrow.
        let id = e.uc.add_code_hook(1, 0, move |uc, address, _| {
            // Internal CLREX neither changes guest registers nor consumes guest budget.
            // Resume is a stop before the private BRK; it is never imported or returned from.
            match hook_gate.event(address) {
                scheduler::ResumeEvent::ClearExclusive => return,
                scheduler::ResumeEvent::Resume(target) => {
                    quantum_count = 0;
                    *hook_pending.borrow_mut() = Some(Stop::Resume(target));
                    let _ = uc.emu_stop();
                    return;
                }
                scheduler::ResumeEvent::Guest => {}
            }
            let quantum = hook_ready.get() && quantum_count >= scheduler::QUANTUM;
            if let Some((hits, recent)) = &mut trace {
                if count >= budget {
                    let mut top: Vec<_> = hits.iter().map(|(&pc, &n)| (pc, n)).collect();
                    top.sort_unstable_by_key(|&(pc, n)| (std::cmp::Reverse(n), pc));
                    top.truncate(30);
                    let _ = std::panic::catch_unwind(|| {
                        eprintln!("BUDGET {count} next={address:#x}");
                        for (pc, n) in &top {
                            eprintln!("top {pc:#x} {n}");
                        }
                        eprintln!("recent {recent:x?}");
                    });
                } else if !quantum {
                    *hits.entry(address).or_default() += 1;
                    if recent.len() == 60 {
                        recent.pop_front();
                    }
                    recent.push_back(address);
                }
            }
            let stop = if count >= budget {
                Some(Stop::Budget)
            } else if quantum {
                quantum_count = 0;
                Some(Stop::Quantum)
            } else if cleanup_return != 0 && address == cleanup_return {
                Some(Stop::CleanupReturn)
            } else if child_entry != 0 && address == child_entry {
                Some(Stop::Start)
            } else if let Some(name) = unsupported.get(&address) {
                Some(Stop::Import(name.clone()))
            } else if let Some(name) = host_imports.get(&address) {
                Some(Stop::Host(address, name.clone()))
            } else if let Some(name) = fatal.get(&address) {
                Some(Stop::Abort(name.clone()))
            } else {
                slots.get(&address).map(|slot| Stop::Slot(address, *slot))
            };
            if !matches!(stop, Some(Stop::Quantum | Stop::Budget)) {
                count += 1;
                quantum_count += 1;
            }
            if let Some(stop) = stop {
                *hook_pending.borrow_mut() = Some(stop);
                let _ = uc.emu_stop();
            }
        })?;
        // Stop outside the callback before decoding or handling any trap.
        let interrupts = Rc::clone(&pending);
        let interrupt = match e.uc.add_intr_hook(move |uc, number| {
            *interrupts.borrow_mut() = Some(Stop::Interrupt(number));
            let _ = uc.emu_stop();
        }) {
            Ok(hook) => hook,
            Err(err) => {
                e.uc.remove_hook(id)?;
                return Err(err.into());
            }
        };
        Ok(Self {
            id,
            interrupt,
            pending,
            ready,
            gate,
        })
    }
}
