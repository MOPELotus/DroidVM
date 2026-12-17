//! Android 16 public-final.xml attribute IDs. Only typed, literal SDK levels.
use super::{invalid, string, text_value, u16_at, u32_at, walk, ApkError};
use crate::ApplicationVersion;

fn validate(attr: &[u8], pool: &[String]) -> Result<(), ApkError> {
    if string(pool, u32_at(attr, 0)?)? != "http://schemas.android.com/apk/res/android"
        || u16_at(attr, 12)? != 8
        || attr[14] != 0
    {
        return Err(invalid("版本属性命名空间或值头无效"));
    }
    Ok(())
}

pub(crate) fn parse(data: &[u8]) -> Result<ApplicationVersion, ApkError> {
    let mut sdk_seen = false;
    let mut numbers = [None; 5];
    let mut codename = None;
    walk(data, true, |depth, element, attrs| {
        let sdk = match (depth, element) {
            (0, "manifest") => false,
            (1, "uses-sdk") if !sdk_seen => {
                sdk_seen = true;
                true
            }
            (1, "uses-sdk") => return Err(invalid("重复的 uses-sdk 元素")),
            _ => return Ok(()),
        };
        attrs.each(|name, id, attr| {
            if !sdk && (name == "compileSdkVersionCodename" || id == Some(0x0101_0573)) {
                validate(attr, attrs.pool)?;
                if codename.is_some()
                    || name != "compileSdkVersionCodename"
                    || id != Some(0x0101_0573)
                    || attr[15] != 3
                {
                    return Err(invalid("编译 SDK 代号无效"));
                }
                let value = string(attrs.pool, u32_at(attr, 16)?)?;
                if value.contains('\0') || text_value(attr, attrs.pool)? != value {
                    return Err(invalid("编译 SDK 代号字符串不一致"));
                }
                codename = Some(value.to_owned());
                return Ok(());
            }
            for (index, (key, resource)) in [
                ("versionCode", 0x0101_021b),
                ("versionCodeMajor", 0x0101_0576),
                ("compileSdkVersion", 0x0101_0572),
                ("minSdkVersion", 0x0101_020c),
                ("targetSdkVersion", 0x0101_0270),
            ]
            .into_iter()
            .enumerate()
            {
                if sdk != (index >= 3) || (key != name && id != Some(resource)) {
                    continue;
                }
                validate(attr, attrs.pool)?;
                if numbers[index].is_some()
                    || key != name
                    || id != Some(resource)
                    || !matches!(attr[15], 0x10 | 0x11)
                {
                    return Err(invalid("重复或无效的版本属性"));
                }
                let value = u32_at(attr, 16)?;
                if index >= 2 && !(1..=i32::MAX as u32).contains(&value) {
                    return Err(invalid("SDK 级别超出范围"));
                }
                numbers[index] = Some(value);
                break;
            }
            Ok(())
        })
    })?;
    let [Some(code), major, compile_sdk, Some(min_sdk), Some(target_sdk)] = numbers else {
        return Err(invalid("缺少版本号或显式 SDK 级别"));
    };
    Ok(ApplicationVersion {
        min_sdk,
        target_sdk,
        compile_sdk,
        compile_codename: codename,
        long_version_code: (u64::from(major.unwrap_or(0)) << 32) | u64::from(code),
    })
}
