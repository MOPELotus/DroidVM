//! Print the string constant a DEX method loads by index.
//! Usage: `dex_string` APK DEX string-index
use droidvm_apk::dex::Dex;
use std::{fs::File, io::Read};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() < 3 {
        return Err("usage: dex_string APK DEX index...".into());
    }
    let input = File::open(&args[0])?;
    let mut archive = droidvm_apk::open_unique(input)?;
    let mut bytes = Vec::new();
    archive
        .by_name(&args[1])?
        .take(128 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)?;
    let dex = Dex::parse(&bytes)?;
    for index in &args[2..] {
        let index: usize = index.parse()?;
        match dex.string_units(index) {
            Ok(units) => println!("{index}: {}", String::from_utf16_lossy(&units)),
            Err(error) => println!("{index}: error {error}"),
        }
    }
    Ok(())
}
