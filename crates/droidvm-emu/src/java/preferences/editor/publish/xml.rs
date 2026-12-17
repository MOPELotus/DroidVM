//! XmlUtils.java:403–410,472–489,856–906. `HashMap` iteration order is unspecified.
//! Sort by UTF-16 keys for deterministic snapshots, preserving null keys.
use super::{strings, unsupported, Engine, Entries, Error, Preference};
use std::fmt::Write;

fn escape(out: &mut String, units: &[u16]) -> Result<(), Error> {
    for unit in char::decode_utf16(units.iter().copied()) {
        // Stop growing as soon as Writable::create must reject the file.
        // An over-limit prefix is never passed off as a successful write.
        if out.len() > droidvm_fs::MAX_WRITABLE_FILE {
            break;
        }
        match unit.map_err(|_| unsupported("unpaired XML surrogate"))? {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\t' => out.push_str("&#9;"),
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => {
                return Err(unsupported("invalid XML character"))
            }
            c => out.push(c),
        }
    }
    Ok(())
}

pub(super) fn encode(e: &Engine, values: &Entries<u64>) -> Result<Vec<u8>, Error> {
    let mut out = String::from("<?xml version='1.0' encoding='utf-8' standalone='yes' ?>\n");
    if values.is_empty() {
        out.push_str("<map />\n");
        return Ok(out.into_bytes());
    }
    out.push_str("<map>\n");
    let mut sorted: Vec<_> = values.iter().collect();
    sorted.sort_unstable_by_key(|(k, _)| *k);
    for (key, value) in sorted {
        if out.len() > droidvm_fs::MAX_WRITABLE_FILE {
            break;
        }
        out.push_str(match value {
            Preference::String(_) => "    <string",
            Preference::StringSet(_) => "    <set",
            Preference::FloatBits(_) => "    <float",
            Preference::Int(_) => "    <int",
            Preference::Long(_) => "    <long",
            Preference::Boolean(_) => "    <boolean",
        });
        if let Some(key) = key {
            out.push_str(" name=\"");
            escape(&mut out, key)?;
            out.push('"');
        }
        match value {
            // XmlUtils.java:559–579,930–931. Set elements have no name.
            Preference::StringSet(id) => {
                let members = crate::java::bytecode::hash_set::snapshot::elements(e, *id)?;
                if members.is_empty() {
                    out.push_str(" />\n");
                    continue;
                }
                out.push_str(">\n");
                for member in members {
                    if out.len() > droidvm_fs::MAX_WRITABLE_FILE {
                        break;
                    }
                    out.push_str("        <string>");
                    escape(&mut out, &strings::contents(e, member)?)?;
                    out.push_str("</string>\n");
                }
                out.push_str("    </set>\n");
            }
            Preference::String(id) => {
                out.push('>');
                escape(&mut out, &strings::contents(e, *id)?)?;
                out.push_str("</string>\n");
            }
            // XmlUtils.java:108–111,885–892 delegates to Float.toString.
            Preference::FloatBits(bits) => {
                let value = crate::java::bytecode::jni_static::string_value::float_text(*bits);
                writeln!(out, " value=\"{value}\" />").unwrap();
            }
            // XmlUtils.java:871–884 writes a signed decimal value.
            Preference::Int(v) => writeln!(out, " value=\"{v}\" />").unwrap(),
            Preference::Long(v) => writeln!(out, " value=\"{v}\" />").unwrap(),
            Preference::Boolean(v) => writeln!(out, " value=\"{v}\" />").unwrap(),
        }
    }
    out.push_str("</map>\n");
    Ok(out.into_bytes())
}
