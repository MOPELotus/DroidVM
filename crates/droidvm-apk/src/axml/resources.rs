//! Resource-valued application attributes. IDs follow Android 16 public-final.xml.
use super::{application_attributes, invalid, string, u16_at, u32_at};
use crate::{resources::ApplicationResources, ApkError};

pub(crate) fn parse(data: &[u8]) -> Result<ApplicationResources, ApkError> {
    let mut refs = ApplicationResources::default();
    application_attributes(data, |name, id, attr, pool| {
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
                || u32_at(attr, 8)? != u32::MAX
                || u16_at(attr, 12)? != 8
                || attr[14] != 0
                || attr[15] != 1
                || u32_at(attr, 16)? == 0
            {
                return Err(invalid("应用资源属性重复或不是直接编译资源引用"));
            }
            *slot = u32_at(attr, 16)?;
            break;
        }
        Ok(())
    })?;
    Ok(refs)
}
