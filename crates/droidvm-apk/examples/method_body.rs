//! Dump one DEX method body as raw code units plus resolved references.
//! Usage: method_body APK DEX-entry class-descriptor method-name descriptor
use droidvm_apk::dex::Dex;
use std::{fs::File, io::Read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() != 5 {
        return Err("usage: method_body APK DEX class method descriptor".into());
    }
    let input = File::open(&args[0])?;
    let mut archive = droidvm_apk::open_unique(input)?;
    let mut bytes = Vec::new();
    archive
        .by_name(&args[1])?
        .take(128 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    let dex = Dex::parse(&bytes)?;
    let class = dex.class(&args[2])?.ok_or("class not found")?;
    let method = class
        .methods
        .iter()
        .find(|m| m.name == args[3] && m.descriptor == args[4])
        .ok_or("method not found")?;
    println!(
        "{} {}{} flags=0x{:04x}",
        class.name, method.name, method.descriptor, method.access_flags
    );
    let Some(code) = &method.code else {
        println!("  no code");
        return Ok(());
    };
    println!(
        "  registers={} ins={} outs={} tries={} units={}",
        code.registers,
        code.incoming,
        code.outgoing,
        code.tries,
        code.units.len()
    );
    for (pc, unit) in code.units.iter().enumerate() {
        let op = unit & 0xff;
        print!("  {:04x}: {:04x}  op=0x{:02x}", pc, unit, op);
        // 21c / 22c / 31i / 35c / 3rc carry a 16-bit index in the next unit
        if matches!(op, 0x60..=0x6d | 0x6e..=0x72 | 0x52..=0x6d | 0x1a..=0x1b | 0x1f | 0x20 | 0x22 | 0x23)
            && pc + 1 < code.units.len()
        {
            let idx = code.units[pc + 1];
            print!("  idx={idx}");
            if matches!(op, 0x6e..=0x72) {
                if let Ok(r) = dex.method_reference(usize::from(idx)) {
                    print!("  -> {}.{}{}", r.owner, r.name, r.descriptor);
                }
            } else if matches!(op, 0x60..=0x6d) {
                if let Ok(r) = dex.field_reference(usize::from(idx)) {
                    print!("  -> {}.{}:{}", r.owner, r.name, r.descriptor);
                }
            } else if matches!(op, 0x1a..=0x1b) {
                if let Ok(d) = dex.type_descriptor(usize::from(idx)) {
                    print!("  -> {d}");
                }
            }
        }
        println!();
    }
    Ok(())
}
