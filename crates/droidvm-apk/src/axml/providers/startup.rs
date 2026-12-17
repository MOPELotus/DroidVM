//! Android 16 ContentProviderHelper.java:1246–1316 queries providers before
//! binding an ordinary installed application. The caller supplies the package
//! of the only APK under its UID, with no user component overrides.
use super::{
    declarations, invalid, string, u16_at, u32_at, ApkError, Attributes, BTreeSet, ProviderEntry,
};
use std::cmp::Reverse;

pub(super) fn check_identity(attrs: &Attributes<'_>, package: &str) -> Result<(), ApkError> {
    // FrameworkParsingPackageUtils.java:58–102. Limit this API to regular APKs.
    if package.len() > 223
        || !package.contains('.')
        || package.split('.').any(|part| {
            !part.starts_with(|c: char| c.is_ascii_alphabetic())
                || !part.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
        })
    {
        return Err(invalid("invalid provider package"));
    }
    let mut seen = false;
    attrs.each(|name, id, a| {
        if name == "sharedUserId" || id == Some(0x0101_000b) {
            return Err(invalid(
                "shared UID provider startup requires other packages",
            ));
        }
        if name == "split" {
            return Err(invalid("split provider startup unsupported"));
        }
        if name == "package" {
            if seen
                || u32_at(a, 0)? != u32::MAX
                || id.unwrap_or_default() != 0
                || u16_at(a, 12)? != 8
                || a[14] != 0
                || a[15] != 3
                || string(attrs.pool, u32_at(a, 16)?)? != package
                || super::super::text_value(a, attrs.pool)? != package
            {
                return Err(invalid("duplicate or mismatched provider package"));
            }
            seen = true;
        }
        Ok(())
    })?;
    if !seen {
        return Err(invalid("missing provider package"));
    }
    Ok(())
}

fn hash(name: &str) -> i32 {
    name.encode_utf16()
        .fold(0i32, |h, c| h.wrapping_mul(31).wrapping_add(i32::from(c)))
}

pub(crate) fn select(data: &[u8], package: &str) -> Result<Vec<ProviderEntry>, ApkError> {
    let entries = declarations(data, Some(package))?;
    Ok(order(entries, package))
}

fn order(entries: Vec<ProviderEntry>, package: &str) -> Vec<ProviderEntry> {
    // ParsingUtils.java:59–75, ComponentResolver.java:298–303,1351–1357.
    // First definition wins even when the component is disabled or remote.
    let mut seen = BTreeSet::new();
    let mut chosen = Vec::new();
    let package_hash = hash(package);
    for (position, mut entry) in entries.into_iter().enumerate() {
        if entry.name.starts_with('.') {
            entry.name.insert_str(0, package);
        } else if !entry.name.contains('.') {
            entry.name = format!("{package}.{}", entry.name);
        }
        // ComponentParseUtils.java:84–105,119–145; ComponentResolverBase.java:194–234;
        // PackageUserStateUtils.java:143–182. A colon suffix denotes another
        // process. multiprocess affects later canRunHere (ContentProviderRecord.java:
        // 122–125), not the initial process-name match.
        if !seen.insert(entry.name.clone())
            || !entry.enabled
            || entry.process.as_deref().is_some_and(|p| p != package)
        {
            continue;
        }
        // ComponentResolver.java:1533 stores components in ArrayMap. Insertion
        // appends equal hashes (ArrayMap.java:140–176,576–585). The resolver
        // traverses in reverse index order. ComputerEngine.java:378–382,4900–4938
        // then performs a stable descending initOrder sort. ComponentName.java:
        // 329–331 uses signed Java int addition, including overflow.
        let component = package_hash.wrapping_add(hash(&entry.name));
        chosen.push((Reverse((entry.init_order, component, position)), entry));
    }
    chosen.sort_unstable_by_key(|(key, _)| *key);
    chosen.into_iter().map(|(_, p)| p).collect()
}
