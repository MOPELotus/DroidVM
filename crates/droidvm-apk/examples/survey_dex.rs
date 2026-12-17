//! Read-only DEX survey: locate classes across every top-level DEX of an APK.
//! Usage: `survey_dex` APK class-descriptor...
use droidvm_apk::dex::Dex;
use std::{fs::File, io::Read};

fn flags(a: u32) -> String {
    const NAMES: [&str; 16] = [
        "public",
        "private",
        "protected",
        "static",
        "final",
        "synchronized",
        "volatile",
        "transient",
        "native",
        "interface",
        "abstract",
        "strict",
        "synthetic",
        "annotation",
        "enum",
        "unused",
    ];
    let picked: Vec<&str> = NAMES
        .iter()
        .enumerate()
        .filter(|(i, _)| a & (1 << i) != 0)
        .map(|(_, n)| *n)
        .collect();
    if picked.is_empty() {
        "-".into()
    } else {
        picked.join("|")
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() < 2 {
        return Err("usage: survey_dex APK class-descriptor...".into());
    }
    let targets = &args[1..];
    let input = File::open(&args[0])?;
    let mut archive = droidvm_apk::open_unique(input)?;
    let names: Vec<String> = archive
        .file_names()
        .filter(|n| n.as_bytes().ends_with(b".dex") && !n.contains('/'))
        .map(str::to_owned)
        .collect();
    let mut found: Vec<Option<(String, droidvm_apk::dex::Class)>> = vec![None; targets.len()];
    for entry_name in &names {
        let mut bytes = Vec::new();
        archive
            .by_name(entry_name)?
            .take(128 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)?;
        let Ok(dex) = Dex::parse(&bytes) else {
            continue;
        };
        for (slot, target) in found.iter_mut().zip(targets) {
            if slot.is_some() {
                continue;
            }
            if let Some(class) = dex.class(target)? {
                *slot = Some((entry_name.clone(), class));
            }
        }
    }
    for (target, slot) in targets.iter().zip(&found) {
        let Some((entry, class)) = slot else {
            println!("=== {target}: NOT FOUND in any top-level DEX");
            continue;
        };
        println!("=== {target}  [{entry}]");
        println!(
            "  access: 0x{:04x} ({})",
            class.access_flags,
            flags(class.access_flags)
        );
        println!("  super: {}", class.parent.as_deref().unwrap_or("-"));
        println!(
            "  interfaces: {}",
            if class.interfaces.is_empty() {
                "-".to_string()
            } else {
                class.interfaces.join(", ")
            }
        );
        for m in &class.methods {
            println!(
                "  method {} {} acc=0x{:04x} ({}) code={}",
                m.name,
                m.descriptor,
                m.access_flags,
                flags(m.access_flags),
                m.code.is_some()
            );
        }
        for f in &class.fields {
            println!(
                "  field  {}:{} acc=0x{:04x} ({}) static={}",
                f.name,
                f.descriptor,
                f.access_flags,
                flags(f.access_flags),
                f.is_static
            );
        }
    }
    Ok(())
}
