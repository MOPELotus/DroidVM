//! Android 16 BroadcastController.java:149,296–614,1930–1937, ReceiverList.java:71–80,
//! BroadcastFilter.java:59–77,133–154 and IntentFilter.java:3220–3287.
//! One installed, non-instant app, one live process and action-only filters
//! with default priority. No cross-user access, sticky delivery or broadcasts.
use super::{receiver_flags, FlagError};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub mod launcher;
#[cfg(test)]
mod tests;

const LIMIT: usize = 1000;

/// The caller must obtain this identity from the running application and its
/// attached application thread, independently of the registration arguments.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Process {
    pub uid: u32,
    pub pid: u32,
    pub thread: u64,
    pub package: Arc<[u16]>,
}

/// Snapshot of action keys with pending sticky broadcasts. Both sets are
/// required. A match needs full Intent matching and queueing, not just keys.
#[derive(Clone, Debug)]
pub struct StickyActions {
    pub all_users: HashSet<Arc<[u16]>>,
    pub current_user: HashSet<Arc<[u16]>>,
}

/// Client request. The dispatcher is an `IIntentReceiver` Binder identity.
#[derive(Clone, Debug)]
pub struct Request {
    pub dispatcher: u64,
    pub user_id: u32,
    pub filter: Filter,
}

/// Registration metadata copied across the service boundary. Permissions
/// are stored for future delivery checks, never treated as grants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Filter {
    pub actions: Vec<Arc<[u16]>>,
    pub receiver_id: Arc<[u16]>,
    pub feature: Option<Arc<[u16]>>,
    pub permission: Option<Arc<[u16]>>,
    pub flags: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failure {
    InvalidProcess,
    CallerMismatch,
    CrossUser,
    UnsupportedFilter,
    Flags(FlagError),
    StickyMatchRequired,
    Limit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Registration {
    Added,
    Duplicate,
}

/// Per-process receiver lists and the action index used by the resolver.
/// A new table represents an explicitly fresh process with no receivers.
#[derive(Clone, Debug)]
pub struct Registry {
    process: Process,
    require_explicit: bool,
    sticky: StickyActions,
    receivers: HashMap<u64, Vec<Filter>>,
    index: HashMap<Arc<[u16]>, Vec<(u64, usize)>>,
}

impl Registry {
    pub fn new(
        process: Process,
        require_explicit: bool,
        sticky: StickyActions,
    ) -> Result<Self, Failure> {
        if process.thread == 0
            || process.pid == 0
            || process.pid > i32::MAX as u32
            || process.package.is_empty()
            || process.uid > i32::MAX as u32
            || !(10_000..=19_999).contains(&(process.uid % 100_000))
        {
            return Err(Failure::InvalidProcess);
        }
        Ok(Self {
            process,
            require_explicit,
            sticky,
            receivers: HashMap::new(),
            index: HashMap::new(),
        })
    }

    pub fn process(&self) -> &Process {
        &self.process
    }

    pub fn receiver_count(&self) -> usize {
        self.receivers.len()
    }

    /// Filters indexed by the exact UTF-16 action. This is not a permission
    /// check or a list of authorized recipients.
    pub fn filters(&self, action: &[u16]) -> impl Iterator<Item = (u64, &Filter)> {
        self.index
            .get(action)
            .into_iter()
            .flatten()
            .map(|&(binder, index)| (binder, &self.receivers[&binder][index]))
    }

    /// The supplied process includes the caller's current UID and PID, and
    /// the application token and package from this specific Binder call.
    pub fn register(
        &mut self,
        caller: &Process,
        request: Request,
    ) -> Result<Registration, Failure> {
        if caller != &self.process {
            return Err(Failure::CallerMismatch);
        }
        if request.user_id != caller.uid / 100_000 {
            return Err(Failure::CrossUser);
        }
        let Request {
            dispatcher,
            mut filter,
            ..
        } = request;
        let actions = &filter.actions;
        if dispatcher == 0
            || filter.receiver_id.is_empty()
            || actions.is_empty()
            || actions.iter().collect::<HashSet<_>>().len() != actions.len()
        {
            return Err(Failure::UnsupportedFilter);
        }
        // Only protected broadcasts from the pinned framework inventory can
        // proceed without a second package-manager source.
        filter.flags = receiver_flags(actions, filter.flags, true, self.require_explicit, |_| None)
            .map_err(Failure::Flags)?;
        if actions
            .iter()
            .any(|a| self.sticky.all_users.contains(a) || self.sticky.current_user.contains(a))
        {
            return Err(Failure::StickyMatchRequired);
        }
        if let Some(list) = self.receivers.get(&dispatcher) {
            if list.iter().any(|old| {
                old.actions.len() == actions.len()
                    && actions.iter().all(|a| old.actions.contains(a))
            }) {
                return Ok(Registration::Duplicate);
            }
        } else if self.receivers.len() >= LIMIT {
            return Err(Failure::Limit);
        }
        let list = self.receivers.entry(dispatcher).or_default();
        for action in actions {
            self.index
                .entry(action.clone())
                .or_default()
                .push((dispatcher, list.len()));
        }
        list.push(filter);
        Ok(Registration::Added)
    }
}
