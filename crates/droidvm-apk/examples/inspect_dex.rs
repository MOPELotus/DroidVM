//! Read-only DEX inspection: APK, DEX entry, class descriptor.
use sha2::{Digest, Sha256};
use std::{fs::File, io::Read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 3 {
        return Err("usage: inspect_dex APK DEX-entry class-descriptor".into());
    }
    let mut input = File::open(&args[0])?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 8192];
    loop {
        let count = input.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    let mut archive = droidvm_apk::open_unique(input)?;
    let entry = archive.by_name(&args[1])?;
    if entry.size() > 128 * 1024 * 1024 {
        return Err("DEX exceeds inspection limit".into());
    }
    let mut bytes = Vec::new();
    entry.take(128 * 1024 * 1024 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > 128 * 1024 * 1024 {
        return Err("DEX exceeds read limit".into());
    }
    let class = droidvm_apk::dex::Dex::parse(&bytes)?
        .class(&args[2])?
        .ok_or("class not found")?;
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "apk_sha256": format!("{:x}", hash.finalize()), "dex": args[1],
            "dex_sha256": format!("{:x}", Sha256::digest(&bytes)), "class": class
        }))?
    );
    Ok(())
}
