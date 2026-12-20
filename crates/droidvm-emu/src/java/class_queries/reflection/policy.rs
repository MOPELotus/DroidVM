//! Android 16 application-domain reflection. A profile describes storage,
//! while the release member list determines visibility to an app.
use crate::{Engine, Error};
use std::{collections::HashMap, sync::OnceLock};

fn flags(signature: &str) -> Option<&'static str> {
    static FIELDS: OnceLock<HashMap<&str, &str>> = OnceLock::new();
    FIELDS
        .get_or_init(|| {
            include_str!("../../../../../../profiles/android-36/field-policy.tsv")
                .lines()
                .filter_map(|line| line.split_once('\t'))
                .collect()
        })
        .get(signature)
        .copied()
}

pub(super) fn visible(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    let signature = format!("L{owner};->{name}:{descriptor}");
    let unknown = || {
        Error::JavaLinkingUnavailable(format!(
            "missing bootstrap reflection policy for {signature}"
        ))
    };
    let flags = flags(&signature).ok_or_else(unknown)?;
    let has = |flag| flags.split(',').any(|v| v == flag);
    if has("sdk") {
        return Ok(true);
    }
    if has("blocked") || has("test-api") {
        return Ok(false);
    }
    if has("unsupported") {
        return Ok(true);
    }
    let max = [
        ("max-target-o", 27),
        ("max-target-p", 28),
        ("max-target-q", 29),
        ("max-target-r", 30),
    ]
    .into_iter()
    .find_map(|(flag, limit)| has(flag).then_some(limit))
    .ok_or_else(unknown)?;
    let target = e
        .java_methods
        .archive
        .as_ref()
        .ok_or_else(|| Error::DeviceProfile(format!("missing APK target SDK for {signature}")))?
        .application_version()?
        .target_sdk;
    Ok(target <= max)
}
