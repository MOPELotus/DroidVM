//! Android 16 core/java/Android.bp messagequeue-gen and
//! CombinedMessageQueue/MessageQueue.java:131–196. Selection only.
//! No native queue or event loop is allocated by this module.
mod native;
use crate::{Engine, Error};
pub(crate) use native::Queues;

/// Framework source selected by the device build. Combined is the AOSP
/// fallback, but a vendor build can explicitly select either other source.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueBuild {
    Legacy,
    Concurrent,
    Combined {
        force_legacy: Option<bool>,
        force_concurrent: Option<bool>,
        /// Result of the conditional Robolectric class lookup, if performed.
        robolectric_present: Option<bool>,
    },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueMode {
    Legacy,
    Concurrent,
}

fn missing(name: &str) -> Error {
    Error::DeviceProfile(format!("missing MessageQueue input: {name}"))
}

impl Engine {
    /// Resolve the initial queue mode for a normal app process. A confirmed
    /// null process name is distinct from an unavailable observation.
    pub fn configure_queue_mode(
        &mut self,
        build: QueueBuild,
        process_name: Option<Option<&str>>,
    ) -> Result<QueueMode, Error> {
        if self.queue_selection.is_some() {
            return Err(Error::DeviceProfile(
                "MessageQueue mode already bound".into(),
            ));
        }
        let mode = match build {
            QueueBuild::Legacy => QueueMode::Legacy,
            QueueBuild::Concurrent => QueueMode::Concurrent,
            QueueBuild::Combined {
                force_legacy,
                force_concurrent,
                robolectric_present,
            } => {
                if force_legacy.ok_or_else(|| missing("messageQueueForceLegacy"))? {
                    QueueMode::Legacy
                } else if force_concurrent.ok_or_else(|| missing("forceConcurrentMessageQueue"))?
                    && !robolectric_present.ok_or_else(|| missing("Robolectric lookup"))?
                {
                    QueueMode::Concurrent
                } else {
                    self.normal_app_mode(process_name.ok_or_else(|| missing("process name"))?)?
                }
            }
        };
        if matches!(build, QueueBuild::Combined { .. }) {
            self.install_combined_queue()?;
        }
        self.queue_selection = Some((build, mode));
        Ok(mode)
    }
    fn normal_app_mode(&self, process: Option<&str>) -> Result<QueueMode, Error> {
        let Some(name) = process else {
            return Ok(QueueMode::Legacy);
        };
        // configure_application_uid validates that UserHandle.isCore is false.
        self.application_uid
            .ok_or_else(|| missing("application UID"))?;
        Ok(
            if name == "com.android.systemui" || name.starts_with("com.android.systemui:") {
                QueueMode::Concurrent
            } else {
                QueueMode::Legacy
            },
        )
    }
    pub fn queue_mode(&self) -> Option<QueueMode> {
        self.queue_selection.map(|(_, mode)| mode)
    }
    pub fn queue_build(&self) -> Option<QueueBuild> {
        self.queue_selection.map(|(build, _)| build)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn combined(legacy: Option<bool>, force: Option<bool>, lookup: Option<bool>) -> QueueBuild {
        QueueBuild::Combined {
            force_legacy: legacy,
            force_concurrent: force,
            robolectric_present: lookup,
        }
    }
    #[test]
    fn selection_only_requires_observed_inputs_for_reached_branches() {
        let mut e = Engine::new().unwrap();
        for build in [
            combined(None, Some(true), Some(false)),
            combined(Some(false), None, None),
            combined(Some(false), Some(true), None),
            combined(Some(false), Some(true), Some(true)),
        ] {
            assert!(e.configure_queue_mode(build, None).is_err());
            assert_eq!(e.queue_mode(), None);
        }
        let auto = combined(Some(false), Some(false), None);
        assert!(e
            .configure_queue_mode(auto, Some(Some("org.example")))
            .is_err());
        assert_eq!(
            e.configure_queue_mode(auto, Some(None)).unwrap(),
            QueueMode::Legacy
        );
        assert!(e
            .configure_queue_mode(QueueBuild::Concurrent, None)
            .is_err());
        assert_eq!(e.queue_mode(), Some(QueueMode::Legacy));
        assert_eq!(e.queue_build(), Some(auto));
    }
    #[test]
    fn build_selection_and_force_legacy_precede_process_lookup() {
        for (build, expected) in [
            (QueueBuild::Legacy, QueueMode::Legacy),
            (QueueBuild::Concurrent, QueueMode::Concurrent),
            (combined(Some(true), Some(true), None), QueueMode::Legacy),
            (
                combined(Some(false), Some(true), Some(false)),
                QueueMode::Concurrent,
            ),
        ] {
            let mut e = Engine::new().unwrap();
            assert_eq!(e.configure_queue_mode(build, None).unwrap(), expected);
        }
    }
    #[test]
    fn normal_app_process_names_match_only_the_system_ui_namespace() {
        for (name, mode) in [
            ("org.example", QueueMode::Legacy),
            ("com.android.systemui", QueueMode::Concurrent),
            ("com.android.systemui:worker", QueueMode::Concurrent),
            ("com.android.systemui.fake", QueueMode::Legacy),
        ] {
            let mut e = Engine::new().unwrap();
            e.configure_application_uid(1_010_001).unwrap();
            assert_eq!(
                e.configure_queue_mode(
                    combined(Some(false), Some(true), Some(true)),
                    Some(Some(name))
                )
                .unwrap(),
                mode
            );
        }
    }
}
