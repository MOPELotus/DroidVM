//! Static Android 16 preference defaults. Presentation attributes do not
//! affect stored values. Unknown constructors and theme-dependent values fail.
use super::Error;
use droidvm_apk::resources::{XmlAttribute, XmlElement};
use std::collections::HashSet;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Value {
    Text(String),
    Boolean(bool),
}

fn unsupported(reason: &str) -> Error {
    Error::JavaLinkingUnavailable(format!("preference defaults: {reason}"))
}

// TypedArray.java:263–282 and TypedValue.java:778–809.
fn text(
    attr: &XmlAttribute,
    resolve: &mut impl FnMut(u32) -> Result<String, Error>,
) -> Result<String, Error> {
    match attr.kind {
        1 if attr.data != 0 => resolve(attr.data),
        3 => attr
            .text
            .clone()
            .ok_or_else(|| unsupported("missing string")),
        0x10 => Ok((attr.data as i32).to_string()),
        0x11 => Ok(format!("0x{:x}", attr.data)),
        0x12 => Ok((attr.data != 0).to_string()),
        _ => Err(unsupported("unsupported text coercion")),
    }
}

// TypedArray.java:385–405 and XmlUtils.java:287–301.
fn boolean(attr: &XmlAttribute) -> Result<bool, Error> {
    match attr.kind {
        0x10..=0x1f => Ok(attr.data != 0),
        3 => Ok(matches!(attr.text.as_deref(), Some("1" | "true" | "TRUE"))),
        _ => Err(unsupported("unsupported boolean")),
    }
}

pub(super) fn read(
    nodes: &[XmlElement],
    mut resolve: impl FnMut(u32) -> Result<String, Error>,
) -> Result<Vec<(String, Value)>, Error> {
    let mut keys = HashSet::new();
    let mut values = Vec::new();
    let mut max_depth = 0;
    for (index, node) in nodes.iter().enumerate() {
        let tag = node
            .name
            .strip_prefix("android.preference.")
            .unwrap_or(&node.name);
        if (index == 0 && tag != "PreferenceScreen")
            || (index != 0 && node.depth == 0)
            || node.depth > max_depth
        {
            return Err(unsupported("unexpected preference hierarchy"));
        }
        let container = matches!(tag, "PreferenceScreen" | "PreferenceCategory");
        max_depth = node.depth + usize::from(container);
        if !container
            && !matches!(
                tag,
                "Preference" | "ListPreference" | "EditTextPreference" | "CheckBoxPreference"
            )
        {
            return Err(unsupported("unknown preference constructor"));
        }
        let mut key = None;
        let mut default = None;
        let mut persistent = true;
        for attr in &node.attributes {
            if attr.namespace.as_deref() != Some("http://schemas.android.com/apk/res/android") {
                return Err(unsupported("non-framework attribute"));
            }
            match (attr.name.as_str(), attr.id) {
                ("key", Some(0x0101_01e8)) => key = Some(text(attr, &mut resolve)?),
                ("defaultValue", Some(0x0101_01ed)) => default = Some(attr),
                ("persistent", Some(0x0101_000d)) => persistent = boolean(attr)?,
                ("title", Some(0x0101_01e1)) => {}
                ("entries", Some(0x0101_00b2)) | ("entryValues", Some(0x0101_01f8))
                    if tag == "ListPreference" => {}
                ("inputType", Some(0x0101_0220)) if tag == "EditTextPreference" => {}
                _ => return Err(unsupported("unrecognized attribute or wrong resource id")),
            }
        }
        let Some(name) = key.filter(|s| persistent && !s.is_empty()) else {
            continue;
        };
        if !keys.insert(name.clone()) {
            return Err(unsupported("duplicate persistent key"));
        }
        let Some(attr) = default else { continue };
        // ListPreference.java:298–305, EditTextPreference.java:172–179,
        // TwoStatePreference.java:190–197.
        let value = match tag {
            "ListPreference" | "EditTextPreference" => Value::Text(text(attr, &mut resolve)?),
            "CheckBoxPreference" => Value::Boolean(boolean(attr)?),
            _ => return Err(unsupported("default on non-value preference")),
        };
        values.push((name, value));
    }
    if nodes.is_empty() {
        return Err(unsupported("empty preference document"));
    }
    Ok(values)
}
