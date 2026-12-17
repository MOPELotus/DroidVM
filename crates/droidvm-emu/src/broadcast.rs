//! Android 16 BroadcastController.java:296–614. Process-local registration
//! for protected actions and standalone export flag validation.
pub mod registry;
use serde::Deserialize;
use std::sync::{Arc, LazyLock};

// Context.java:775–795.
pub const RECEIVER_VISIBLE_TO_INSTANT_APPS: u32 = 1;
pub const RECEIVER_EXPORTED: u32 = 2;
pub const RECEIVER_NOT_EXPORTED: u32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlagError {
    /// Index in the filter's action snapshot lacking a package manager answer.
    MissingProtection(usize),
    /// `IllegalArgumentException` for both export flags.
    ConflictingExport,
    /// `IllegalArgumentException` when the compatibility change is enabled.
    VisibleButNotExported,
    /// `SecurityException` for a missing required export choice.
    ExplicitExportRequired,
}

struct Framework {
    actions: Vec<Vec<u16>>,
    prefixes: Vec<Vec<u16>>,
}

static FRAMEWORK: LazyLock<Framework> = LazyLock::new(|| {
    #[derive(Deserialize)]
    struct Profile {
        schema: u32,
        actions: Vec<String>,
        prefixes: Vec<String>,
    }
    let profile: Profile = serde_json::from_str(include_str!(
        "../../../profiles/android-36/protected-broadcasts.json"
    ))
    .expect("fixed protected broadcast profile");
    assert_eq!(profile.schema, 1);
    let encode = |v: Vec<String>| {
        v.into_iter()
            .map(|name| name.encode_utf16().collect())
            .collect()
    };
    Framework {
        actions: encode(profile.actions),
        prefixes: encode(profile.prefixes),
    }
});

// PackageManagerService.java:5526–5540 accepts four prefixes as well as
// exact names from the set populated by installed system packages.
fn framework_protected(action: &[u16]) -> bool {
    FRAMEWORK
        .prefixes
        .iter()
        .any(|prefix| action.starts_with(prefix))
        || FRAMEWORK
            .actions
            .binary_search_by(|a| a.as_slice().cmp(action))
            .is_ok()
}

/// Determine the effective flags from a filter action snapshot. The caller
/// supplies the current UID's compatibility change 161145287 (normally enabled
/// for target SDK 34+) and the package manager's answer for actions outside
/// the framework baseline. Return None for an unavailable guest declaration
/// set. A null receiver is a sticky query.
pub fn receiver_flags(
    actions: &[Arc<[u16]>],
    flags: u32,
    has_receiver: bool,
    require_explicit: bool,
    mut other_protected: impl FnMut(&[u16]) -> Option<bool>,
) -> Result<u32, FlagError> {
    let mut only_protected = true;
    for (i, action) in actions.iter().enumerate() {
        if !framework_protected(action)
            && !other_protected(action).ok_or(FlagError::MissingProtection(i))?
        {
            only_protected = false;
            break;
        }
    }
    let exported = flags & RECEIVER_EXPORTED != 0;
    let private = flags & RECEIVER_NOT_EXPORTED != 0;
    if exported && private {
        return Err(FlagError::ConflictingExport);
    }
    if require_explicit && private && flags & RECEIVER_VISIBLE_TO_INSTANT_APPS != 0 {
        return Err(FlagError::VisibleButNotExported);
    }
    if !only_protected && has_receiver && require_explicit && !exported && !private {
        return Err(FlagError::ExplicitExportRequired);
    }
    Ok(if private {
        flags
    } else {
        flags | RECEIVER_EXPORTED
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn units(text: &str) -> Arc<[u16]> {
        text.encode_utf16().collect()
    }
    #[test]
    fn framework_actions_and_prefixes_are_known_without_a_package_snapshot() {
        assert_eq!(FRAMEWORK.actions.len(), 676);
        assert!(FRAMEWORK.actions.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(FRAMEWORK.prefixes.len(), 4);
        let actions = [
            units("android.intent.action.CONFIGURATION_CHANGED"),
            units("android.intent.action.LOCALE_CHANGED"),
            units("android.net.netmon.lingerExpired.123"),
        ];
        for snapshot in [&actions[..], &[][..]] {
            assert_eq!(
                receiver_flags(snapshot, 0, true, true, |_| panic!()),
                Ok(RECEIVER_EXPORTED)
            );
        }
        assert_eq!(receiver_flags(&actions, 4, true, true, |_| None), Ok(4));
        assert_eq!(receiver_flags(&actions, 1, true, true, |_| None), Ok(3));
        assert_eq!(
            receiver_flags(&actions, 6, true, true, |_| None),
            Err(FlagError::ConflictingExport)
        );
        assert_eq!(
            receiver_flags(&actions, 5, true, true, |_| None),
            Err(FlagError::VisibleButNotExported)
        );
        assert_eq!(receiver_flags(&actions, 5, true, false, |_| None), Ok(5));
    }

    #[test]
    fn missing_package_state_differs_from_protected_and_unprotected_answers() {
        let actions = [
            units("android.intent.action.LOCALE_CHANGED"),
            units("android.intent.action.LOCALE_CHANGED.extra"),
        ];
        let check = |answer| {
            receiver_flags(&actions, 0, true, true, |name| {
                assert_eq!(name, actions[1].as_ref());
                answer
            })
        };
        assert_eq!(check(None), Err(FlagError::MissingProtection(1)));
        assert_eq!(check(Some(true)), Ok(2));
        assert_eq!(check(Some(false)), Err(FlagError::ExplicitExportRequired));
    }

    #[test]
    fn unprotected_queries_and_legacy_callers_default_to_exported() {
        let actions = [units("com.example.A"), units("com.example.B")];
        for (has_receiver, require_explicit) in [(false, true), (true, false), (false, false)] {
            let result = receiver_flags(&actions, 0x100, has_receiver, require_explicit, |name| {
                assert_eq!(name, actions[0].as_ref());
                Some(false)
            });
            assert_eq!(result, Ok(0x102));
        }
        for flags in [2, 3, 4] {
            assert_eq!(
                receiver_flags(&actions, flags, true, true, |_| Some(false)),
                Ok(flags)
            );
        }
    }
}
