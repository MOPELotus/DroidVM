//! Android 16 `UserHandle.java` lines 47, 241–248, 286–292 and 401–403,
//! and `Process.java` lines 291–297. The guest UID is scoped to the engine.
use crate::{Engine, Error};

const PER_USER_RANGE: u32 = 100_000;
const APPLICATION_IDS: std::ops::RangeInclusive<u32> = 10_000..=19_999;

impl Engine {
    /// Bind the primary group of a guest process without credential transitions.
    pub fn configure_application_gid(&mut self, gid: u32) -> Result<(), Error> {
        if self.application_gid.is_some() || gid == u32::MAX {
            return Err(Error::DeviceProfile(
                "invalid or duplicate application GID".into(),
            ));
        }
        self.application_gid = Some(gid);
        Ok(())
    }

    /// Bind a regular Android application UID once for the guest process.
    pub fn configure_application_uid(&mut self, uid: u32) -> Result<(), Error> {
        if self.application_uid.is_some() {
            return Err(Error::DeviceProfile("application UID already bound".into()));
        }
        // UserHandle.isApp accepts a positive Java int and checks its app ID.
        if i32::try_from(uid).is_err() || !APPLICATION_IDS.contains(&(uid % PER_USER_RANGE)) {
            return Err(Error::DeviceProfile("invalid application UID".into()));
        }
        self.application_uid = Some(uid);
        Ok(())
    }

    /// Android user number for this installation, if explicitly configured.
    pub fn application_user_id(&self) -> Option<i32> {
        self.application_uid
            .map(|uid| (uid / PER_USER_RANGE) as i32)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regular_app_ids_are_scoped_to_their_android_user() {
        for (uid, user) in [(10_000, 0), (19_999, 0), (1_010_000, 10), (1_019_999, 10)] {
            let mut e = Engine::new().unwrap();
            assert_eq!(e.application_user_id(), None);
            e.configure_application_uid(uid).unwrap();
            assert_eq!(e.application_uid, Some(uid));
            assert_eq!(e.application_user_id(), Some(user));
        }
    }

    #[test]
    fn invalid_uids_leave_the_binding_available_but_it_cannot_be_replaced() {
        let mut e = Engine::new().unwrap();
        // 2_147_510_000 has a regular app ID but exceeds the Java int range.
        for uid in [
            0,
            9_999,
            20_000,
            99_000,
            1_009_999,
            1_020_000,
            2_147_510_000,
            u32::MAX,
        ] {
            assert!(matches!(
                e.configure_application_uid(uid),
                Err(Error::DeviceProfile(_))
            ));
            assert_eq!(e.application_user_id(), None);
        }
        e.configure_application_uid(1_010_001).unwrap();
        for uid in [1_010_001, 10_001] {
            assert!(matches!(
                e.configure_application_uid(uid),
                Err(Error::DeviceProfile(_))
            ));
            assert_eq!(e.application_uid, Some(1_010_001));
            assert_eq!(e.application_user_id(), Some(10));
        }
    }
}
