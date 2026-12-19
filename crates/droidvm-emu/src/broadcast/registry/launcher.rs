//! Local subscriptions for Android 16 LauncherAppsService.java:191–206,
//! 316–335,444–459,604–619. The two system receivers target the background
//! handler for all users. Matching does not dispatch events.
use super::{receiver_flags, Process, Registry};
use crate::Error;
use std::{collections::BTreeMap, sync::Arc};

const REMOVED: &str = "android.intent.action.PACKAGE_REMOVED_INTERNAL";
const QUERY: &str = "android.intent.action.QUERY_PACKAGE_RESTART";
const ALL: i32 = -1;
const SYSTEM_UID: u32 = 1000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cookie {
    pub user: u32,
    pub package: Arc<[u16]>,
    pub pid: u32,
    pub uid: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Receiver {
    pub action: &'static str,
    pub scheme: &'static str,
    pub user: i32,
    pub priority: i32,
    pub flags: u32,
}

// PackageMonitorCallbackHelper.java:64–68. This is the package manager
// callback's RegisterUser cookie, distinct from an app's BroadcastCookie.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Monitor {
    pub user: i32,
    pub uid: u32,
}

#[derive(Clone, Debug)]
pub struct Subscriptions {
    restart_query_disabled: bool,
    receivers: BTreeMap<&'static str, Receiver>,
    monitor: Option<Monitor>,
    listeners: BTreeMap<u64, Cookie>,
}

impl Subscriptions {
    pub(crate) fn new(restart_query_disabled: bool) -> Self {
        Self {
            restart_query_disabled,
            receivers: BTreeMap::new(),
            monitor: None,
            listeners: BTreeMap::new(),
        }
    }

    pub fn receiver(&self, action: &str, scheme: &str) -> Option<&Receiver> {
        self.receivers
            .get(action)
            .filter(|receiver| receiver.scheme == scheme)
    }
    pub fn monitor(&self) -> Option<&Monitor> {
        self.monitor.as_ref()
    }
    pub fn listeners(&self) -> impl ExactSizeIterator<Item = (u64, &Cookie)> {
        self.listeners.iter().map(|(id, cookie)| (*id, cookie))
    }

    // BroadcastController.java:380–395,475–511. The snapshots describe
    // USER_ALL and the app's user. system_server needs the system user's set.
    fn add_receiver(
        &mut self,
        registry: &Registry,
        action: &'static str,
        priority: i32,
    ) -> Result<(), Error> {
        if registry.process.uid >= 100_000 {
            return Err(Error::JavaLinkingUnavailable(
                "launcher watchers require system-user sticky actions".into(),
            ));
        }
        let key: Arc<[u16]> = action.encode_utf16().collect();
        if registry.sticky.all_users.contains(&key) || registry.sticky.current_user.contains(&key) {
            return Err(Error::JavaLinkingUnavailable(
                "launcher watcher requires sticky Intent matching".into(),
            ));
        }
        let flags =
            receiver_flags(&[key], 0, true, registry.require_explicit, |_| None).map_err(|_| {
                Error::JavaLinkingUnavailable("launcher watcher requires a protected action".into())
            })?;
        self.receivers.insert(
            action,
            Receiver {
                action,
                scheme: "package",
                user: ALL,
                priority,
                flags,
            },
        );
        Ok(())
    }

    // PackageMonitor.java:73–96,114–137. Identity is cleared before
    // installing this monitor, so its PM entry belongs to the system UID.
    fn watch(&mut self, registry: &Registry) -> Result<(), Error> {
        self.add_receiver(registry, REMOVED, 0)?;
        if !self.restart_query_disabled {
            self.add_receiver(registry, QUERY, 1000)?;
        }
        self.monitor = Some(Monitor {
            user: ALL,
            uid: SYSTEM_UID,
        });
        Ok(())
    }

    // One verified installed package. A different name requires the missing
    // per-user PackageManager lookup (including uninstalled packages).
    pub(crate) fn register(
        &mut self,
        registry: &Registry,
        caller: &Process,
        package: Arc<[u16]>,
        listener: u64,
    ) -> Result<(), Error> {
        if caller != registry.process() || listener == 0 {
            return Err(Error::InvalidJavaObject(
                "invalid launcher caller or listener".into(),
            ));
        }
        if package != caller.package {
            return Err(Error::JavaLinkingUnavailable(
                "LauncherAppsService.verifyCallingPackage requires another package UID".into(),
            ));
        }
        if self.listeners.is_empty() {
            self.watch(registry)?;
        }
        // RemoteCallbackList.java:441–456,479–489, Binder.java:1283–1291.
        // Local linkToDeath/unlinkToDeath need no driver state. Replacement is
        // by Binder identity and registration never invokes the listener.
        self.listeners.insert(
            listener,
            Cookie {
                user: caller.uid / 100_000,
                package,
                pid: caller.pid,
                uid: caller.uid,
            },
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::broadcast::registry::StickyActions;
    fn registry() -> Registry {
        let process = Process {
            uid: 10052,
            pid: 37,
            thread: 1,
            package: "example.app".encode_utf16().collect(),
        };
        Registry::new(
            process,
            true,
            StickyActions {
                all_users: std::collections::HashSet::new(),
                current_user: std::collections::HashSet::new(),
            },
        )
        .unwrap()
    }
    #[test]
    fn first_listener_installs_watchers_and_repeated_identity_replaces_the_cookie() {
        let registry = registry();
        let caller = registry.process();
        for disabled in [false, true] {
            let mut subscriptions = Subscriptions::new(disabled);
            assert!(subscriptions.monitor().is_none());
            for id in [78, 78, 89] {
                subscriptions
                    .register(&registry, caller, caller.package.clone(), id)
                    .unwrap();
            }
            let receiver = subscriptions.receiver(REMOVED, "package").unwrap();
            assert_eq!(
                (receiver.user, receiver.priority, receiver.flags),
                (-1, 0, crate::broadcast::RECEIVER_EXPORTED)
            );
            assert!(subscriptions.receiver(REMOVED, "file").is_none());
            assert_eq!(
                subscriptions.receiver(QUERY, "package").map(|r| r.priority),
                (!disabled).then_some(1000)
            );
            assert_eq!(
                subscriptions.monitor(),
                Some(&Monitor {
                    user: -1,
                    uid: 1000
                })
            );
            assert_eq!(subscriptions.listeners().len(), 2);
            assert_eq!(
                subscriptions.listeners().next(),
                Some((
                    78,
                    &Cookie {
                        user: 0,
                        package: caller.package.clone(),
                        pid: 37,
                        uid: 10052
                    }
                ))
            );
        }
    }
    #[test]
    fn caller_and_sticky_checks_precede_subscription() {
        let mut registry = registry();
        let mut caller = registry.process().clone();
        let mut subscriptions = Subscriptions::new(false);
        caller.pid += 1;
        assert!(subscriptions
            .register(&registry, &caller, caller.package.clone(), 78)
            .is_err());
        caller.pid -= 1;
        assert!(subscriptions
            .register(&registry, &caller, "other".encode_utf16().collect(), 78)
            .is_err());
        assert!(subscriptions.receivers.is_empty());
        registry
            .sticky
            .current_user
            .insert(QUERY.encode_utf16().collect());
        assert!(subscriptions
            .register(&registry, &caller, caller.package.clone(), 78)
            .is_err());
        assert!(subscriptions.receiver(REMOVED, "package").is_some());
        assert!(subscriptions.monitor().is_none());
        assert_eq!(subscriptions.listeners().len(), 0);
    }
}
