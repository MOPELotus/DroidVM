//! Resource-valued application attributes. IDs follow Android 16 public-final.xml.
use super::{application_attributes, invalid, string, u16_at, u32_at};
use crate::{
    resources::{ApplicationMetadata, ApplicationResources},
    ApkError,
};

pub(crate) fn parse(data: &[u8]) -> Result<ApplicationMetadata, ApkError> {
    let mut refs = ApplicationResources::default();
    let mut label = None;
    let mut backup = None;
    let mut allowed = None;
    application_attributes(data, |name, id, attr, pool| {
        // Android 16 ParsingPackageUtils.java:2010–2015,2051–2095,2395.
        if name == "allowBackup" || id == Some(0x0101_0280) {
            if allowed.is_some()
                || name != "allowBackup"
                || id != Some(0x0101_0280)
                || string(pool, u32_at(attr, 0)?)? != "http://schemas.android.com/apk/res/android"
                || u16_at(attr, 12)? != 8
                || attr[14] != 0
                || attr[15] != 0x12
            {
                return Err(invalid("重复或无效的 android:allowBackup"));
            }
            allowed = Some(u32_at(attr, 16)? != 0);
            return Ok(());
        }
        for (key, expected, slot) in [
            ("theme", 0x0101_0000, &mut refs.theme),
            ("label", 0x0101_0001, &mut refs.label),
            ("icon", 0x0101_0002, &mut refs.icon),
            ("roundIcon", 0x0101_052c, &mut refs.round_icon),
            ("fullBackupContent", 0x0101_04eb, &mut refs.full_backup),
            (
                "networkSecurityConfig",
                0x0101_0527,
                &mut refs.network_security,
            ),
            (
                "dataExtractionRules",
                0x0101_063e,
                &mut refs.data_extraction,
            ),
        ] {
            if name != key && id != Some(expected) {
                continue;
            }
            if *slot != 0
                || name != key
                || id != Some(expected)
                || string(pool, u32_at(attr, 0)?)? != "http://schemas.android.com/apk/res/android"
                || u16_at(attr, 12)? != 8
                || attr[14] != 0
                || (key == "label" && label.is_some())
                || (key == "fullBackupContent" && backup.is_some())
            {
                return Err(invalid("应用资源属性重复或不是直接编译资源引用"));
            }
            let value = u32_at(attr, 16)?;
            match (key, attr[15]) {
                ("label", 3) => {
                    let text = string(pool, value)?;
                    if text.contains('\0') || super::text_value(attr, pool)? != text {
                        return Err(invalid("应用标签字符串无效或不一致"));
                    }
                    label = Some(text.to_owned());
                }
                ("fullBackupContent", 0x12) => backup = Some(value != 0),
                (_, 1) if value != 0 && u32_at(attr, 8)? == u32::MAX => *slot = value,
                _ => return Err(invalid("应用资源属性类型无效")),
            }
            break;
        }
        Ok(())
    })?;
    Ok(ApplicationMetadata {
        resources: refs,
        non_localized_label: label,
        full_backup_content: if allowed == Some(false) {
            0
        } else if backup == Some(false) {
            -1
        } else {
            refs.full_backup as i32
        },
    })
}

// Android 16 ResourceTypes.h:304–323. A framework reference in another
// component does not require an application resource package. Dynamic
// references cannot be checked without the package's library mapping.
pub(crate) fn require_no_local_references(data: &[u8], package: &str) -> Result<(), ApkError> {
    let mut found = false;
    super::walk(data, true, |depth, _, attrs| {
        let pool = attrs.pool;
        attrs.each(|name, _, attr| {
            let ty = attr[15];
            let value = u32_at(attr, 16)?;
            if depth == 0 && name == "package" && u32_at(attr, 0)? == u32::MAX {
                if found || ty != 3 || string(pool, value)? != package {
                    return Err(invalid("清单包名重复或类型不符"));
                }
                found = true;
            }
            if matches!(ty, 7 | 8) || (matches!(ty, 1 | 2) && value != 0 && value >> 24 != 1) {
                return Err(invalid("空资源表无法解析清单的资源引用"));
            }
            Ok(())
        })
    })?;
    if !found {
        return Err(invalid("缺少清单包名"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::require_no_local_references;

    #[test]
    fn empty_table_checks_identity_and_references_even_on_other_attributes() {
        const NONE: u32 = u32::MAX;
        const PACKAGE: [u32; 5] = [NONE, 1, NONE, 0x0300_0008, 2];
        let manifest = |extra: [u32; 5]| {
            let mut xml = vec![3, 0, 8, 0, 0, 0, 0, 0];
            xml.extend(super::super::pool_tests::pool(
                0x100,
                &[0, 11, 21, 27],
                b"\x08\x08manifest\0\x07\x07package\0\x03\x03a.b\0\x05\x05other\0\0",
                false,
            ));
            let mut words = vec![0x0010_0102, 76, 1, NONE, NONE, 0, 0x0014_0014, 2, 0];
            words.extend(PACKAGE);
            words.extend(extra);
            words.extend([0x0010_0103, 24, 1, NONE, NONE, 0]);
            xml.extend(words.into_iter().flat_map(u32::to_le_bytes));
            let size = xml.len() as u32;
            xml[4..8].copy_from_slice(&size.to_le_bytes());
            xml
        };
        let system = manifest([NONE, 3, NONE, 0x0100_0008, 0x0104_000a]);
        require_no_local_references(&system, "a.b").unwrap();
        assert!(require_no_local_references(&system, "a.c").is_err());
        assert!(require_no_local_references(&manifest(PACKAGE), "a.b").is_err());
        for ty in [1, 2, 7, 8] {
            let xml = manifest([NONE, 3, NONE, ty << 24 | 8, 0x7f01_0000]);
            assert!(require_no_local_references(&xml, "a.b").is_err());
        }
    }
}
