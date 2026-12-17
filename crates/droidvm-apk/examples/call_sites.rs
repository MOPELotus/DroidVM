//! Read-only DEX call-site scanner for every top-level DEX of an APK.
//!
//! Usage:
//!   `call_sites` APK <owner-class-descriptor> <method-name> <descriptor>
//!   `call_sites` APK --field <owner-class-descriptor> <field-name> <descriptor>
//!   `call_sites` APK --linear <owner-class-descriptor> <method-name> <descriptor>
//!
//! The default mode reports every `invoke-*` instruction whose method id
//! resolves to the requested (owner, name, descriptor) triple. `--field`
//! reports every `sput-*` instruction that writes the requested field id.
//! Instruction boundaries come from the DEX instruction length table, so an
//! operand code unit that happens to look like an opcode cannot produce a
//! false positive. Methods without code (abstract / native) are skipped.
//! `--linear` disables instruction decoding and scans every code unit, which
//! over-reports operand bytes but must never find a site the decoder missed.
use droidvm_apk::dex::{Dex, MemberReference};
use std::{collections::HashMap, fs::File, io::Read};

const MAX_DEX: u64 = 128 * 1024 * 1024;

/// 35c / 3rc invoke kinds, plus the 45cc / 4rcc polymorphic forms.
const INVOKE_OPS: [u8; 12] = [
    0x6e, 0x6f, 0x70, 0x71, 0x72, // invoke-virtual/super/direct/static/interface
    0x74, 0x75, 0x76, 0x77, 0x78, // the same five in /range form
    0xfa, 0xfb, // invoke-polymorphic[/range]: BBBB is still a method id
];

/// 21c static field writes. DEX has no `sput-* /range` form.
const SPUT_OPS: [u8; 7] = [0x67, 0x68, 0x69, 0x6a, 0x6b, 0x6c, 0x6d];

fn op_name(op: u8) -> &'static str {
    match op {
        0x67 => "sput",
        0x68 => "sput-wide",
        0x69 => "sput-object",
        0x6a => "sput-boolean",
        0x6b => "sput-byte",
        0x6c => "sput-char",
        0x6d => "sput-short",
        0x6e => "invoke-virtual",
        0x6f => "invoke-super",
        0x70 => "invoke-direct",
        0x71 => "invoke-static",
        0x72 => "invoke-interface",
        0x74 => "invoke-virtual/range",
        0x75 => "invoke-super/range",
        0x76 => "invoke-direct/range",
        0x77 => "invoke-static/range",
        0x78 => "invoke-interface/range",
        0xfa => "invoke-polymorphic",
        0xfb => "invoke-polymorphic/range",
        _ => "unknown",
    }
}

fn wanted(op: u8, field_mode: bool) -> bool {
    if field_mode {
        SPUT_OPS.contains(&op)
    } else {
        INVOKE_OPS.contains(&op)
    }
}

/// Length of the instruction starting at `pc`, in 16-bit code units.
/// `None` means an unused opcode or a payload that runs past the code item.
fn instruction_units(units: &[u16], pc: usize) -> Option<usize> {
    let unit = *units.get(pc)?;
    let op = (unit & 0xff) as u8;
    let len = if op == 0x00 {
        match unit >> 8 {
            0x0000 => 1, // nop
            0x0001 => {
                // packed-switch-payload: ident, size, first_key, size * int targets
                let size = usize::from(*units.get(pc + 1)?);
                4_usize.checked_add(size.checked_mul(2)?)?
            }
            0x0002 => {
                // sparse-switch-payload: ident, size, size * int keys, size * int targets
                let size = usize::from(*units.get(pc + 1)?);
                2_usize.checked_add(size.checked_mul(4)?)?
            }
            0x0003 => {
                // fill-array-data-payload: ident, element_width, uint size, data
                let width = usize::from(*units.get(pc + 1)?);
                let low = u32::from(*units.get(pc + 2)?);
                let high = u32::from(*units.get(pc + 3)?);
                let bytes = usize::try_from(low | (high << 16))
                    .ok()?
                    .checked_mul(width)?;
                4_usize.checked_add(bytes.div_ceil(2))?
            }
            _ => return None,
        }
    } else {
        match op {
            0x01
            | 0x04
            | 0x07
            | 0x0a..=0x12
            | 0x1d
            | 0x1e
            | 0x21
            | 0x27
            | 0x28
            | 0x7b..=0x8f
            | 0xb0..=0xcf => 1,
            0x02
            | 0x05
            | 0x08
            | 0x13
            | 0x15
            | 0x16
            | 0x19
            | 0x1a
            | 0x1c
            | 0x1f
            | 0x20
            | 0x22
            | 0x23
            | 0x29
            | 0x2d..=0x3d
            | 0x44..=0x6d
            | 0x90..=0xaf
            | 0xd0..=0xe2
            | 0xfe
            | 0xff => 2,
            0x03
            | 0x06
            | 0x09
            | 0x14
            | 0x17
            | 0x1b
            | 0x24..=0x26
            | 0x2a..=0x2c
            | 0x6e..=0x72
            | 0x74..=0x78
            | 0xfc
            | 0xfd => 3,
            0xfa | 0xfb => 4, // 45cc / 4rcc
            0x18 => 5,        // const-wide
            // 0x3e..=0x43, 0x73, 0x79, 0x7a and 0xe3..=0xf9 are unused.
            _ => return None,
        }
    };
    pc.checked_add(len)
        .filter(|end| *end <= units.len())
        .map(|_| len)
}

/// Walk real instruction boundaries. `false` means the walk desynchronised at
/// an opcode or payload this table cannot size; the caller then rescans.
fn walk(
    units: &[u16],
    visit: &mut impl FnMut(usize, u16),
    unknown: &mut HashMap<u16, usize>,
) -> bool {
    let mut pc = 0;
    while pc < units.len() {
        let Some(len) = instruction_units(units, pc) else {
            *unknown.entry(units[pc]).or_default() += 1;
            return false;
        };
        visit(pc, units[pc]);
        pc += len;
    }
    true
}

/// Every wanted opcode at every code unit, used only when `walk` fails.
fn linear(units: &[u16], visit: &mut impl FnMut(usize, u16)) {
    for (pc, unit) in units.iter().enumerate() {
        visit(pc, *unit);
    }
}

/// `true` when method/field id `index` resolves to the requested member.
fn matches(
    dex: &Dex<'_>,
    target: &MemberReference,
    field_mode: bool,
    method_id: Option<u16>,
    cache: &mut HashMap<u16, bool>,
    index: u16,
) -> bool {
    if let (false, Some(id)) = (field_mode, method_id) {
        return index == id;
    }
    if let Some(hit) = cache.get(&index) {
        return *hit;
    }
    let resolved = if field_mode {
        dex.field_reference(usize::from(index))
    } else {
        dex.method_reference(usize::from(index))
    };
    let hit = resolved.is_ok_and(|reference| {
        reference.owner == target.owner
            && reference.name == target.name
            && reference.descriptor == target.descriptor
    });
    cache.insert(index, hit);
    hit
}

fn natural_key(name: &str) -> (String, u64) {
    match name.find(|c: char| c.is_ascii_digit()) {
        Some(position) => {
            let (head, rest) = name.split_at(position);
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            (head.to_owned(), digits.parse().unwrap_or(u64::MAX))
        }
        None => (name.to_owned(), 0),
    }
}

struct Site {
    dex: String,
    class: String,
    method: String,
    descriptor: String,
    pc: usize,
    op: u8,
    index: u16,
}

#[allow(clippy::too_many_lines)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Flags are accepted at any position so the APK path can stay first.
    let mut field_mode = false;
    let mut force_linear = false;
    let rest: Vec<String> = args
        .iter()
        .filter(|argument| match argument.as_str() {
            "--field" => {
                field_mode = true;
                false
            }
            "--linear" => {
                force_linear = true;
                false
            }
            _ => true,
        })
        .cloned()
        .collect();
    let rest = &rest[..];
    if rest.len() != 4 {
        return Err(
            "usage: call_sites APK [--field] <owner-class-descriptor> <member-name> <descriptor>"
                .into(),
        );
    }
    let target = MemberReference {
        owner: rest[1].clone(),
        name: rest[2].clone(),
        descriptor: rest[3].clone(),
    };
    println!(
        "target: {}.{}{} ({})",
        target.owner,
        target.name,
        target.descriptor,
        if field_mode {
            "sput-* writes"
        } else {
            "invoke-* call sites"
        }
    );

    let input = File::open(&rest[0])?;
    let mut archive = droidvm_apk::open_unique(input)?;
    let mut names: Vec<String> = archive
        .file_names()
        .filter(|name| {
            std::path::Path::new(name)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("dex"))
                && !name.contains('/')
        })
        .map(str::to_owned)
        .collect();
    names.sort_by_key(|name| natural_key(name));

    let mut sites: Vec<Site> = Vec::new();
    let mut classes = 0_usize;
    let mut failed_classes = 0_usize;
    let mut methods = 0_usize;
    let mut fallback_methods = 0_usize;
    let mut unknown: HashMap<u16, usize> = HashMap::new();

    for entry_name in &names {
        let mut bytes = Vec::new();
        {
            let file = archive.by_name(entry_name)?;
            if file.size() > MAX_DEX {
                println!("== {entry_name}: skipped, larger than {MAX_DEX} bytes");
                continue;
            }
            file.take(MAX_DEX + 1).read_to_end(&mut bytes)?;
        }
        if bytes.len() as u64 > MAX_DEX {
            println!("== {entry_name}: skipped, read limit exceeded");
            continue;
        }
        let Ok(dex) = Dex::parse(&bytes) else {
            println!("== {entry_name}: not a DEX this parser accepts");
            continue;
        };

        // Fast path: resolve the file-local id once, then compare integers.
        let (method_id, note) = if field_mode {
            (None, String::new())
        } else {
            match dex.method_index(&target) {
                Ok(Some(id)) => (Some(id as u16), format!("method_id=0x{id:04x}")),
                Ok(None) => (None, "method id absent from this DEX".to_owned()),
                Err(error) => (
                    None,
                    format!("method_index failed ({error}); resolving ids"),
                ),
            }
        };
        println!("== {entry_name}: {} classes, {note}", dex.class_count());
        if !field_mode && method_id.is_none() && note.starts_with("method id absent") {
            continue;
        }

        let mut cache: HashMap<u16, bool> = HashMap::new();
        for class_index in 0..dex.class_count() {
            let Ok(class) = dex.class_at(class_index) else {
                failed_classes += 1;
                continue;
            };
            classes += 1;
            for method in &class.methods {
                let Some(code) = &method.code else {
                    continue;
                };
                methods += 1;
                let units = &code.units;
                let push = |found: &mut Vec<(usize, u8, u16)>, pc: usize, unit: u16| {
                    let op = (unit & 0xff) as u8;
                    if wanted(op, field_mode) {
                        if let Some(index) = units.get(pc + 1) {
                            found.push((pc, op, *index));
                        }
                    }
                };
                let mut candidates: Vec<(usize, u8, u16)> = Vec::new();
                let aligned = !force_linear
                    && walk(
                        units,
                        &mut |pc, unit| push(&mut candidates, pc, unit),
                        &mut unknown,
                    );
                if !aligned {
                    // Boundaries desynchronised; rescan every code unit instead.
                    fallback_methods += 1;
                    candidates.clear();
                    linear(units, &mut |pc, unit| push(&mut candidates, pc, unit));
                }
                for (pc, op, index) in candidates {
                    if matches(&dex, &target, field_mode, method_id, &mut cache, index) {
                        sites.push(Site {
                            dex: entry_name.clone(),
                            class: class.name.clone(),
                            method: method.name.clone(),
                            descriptor: method.descriptor.clone(),
                            pc,
                            op,
                            index,
                        });
                    }
                }
            }
        }
    }

    sites.sort_by(|left, right| {
        natural_key(&left.dex)
            .cmp(&natural_key(&right.dex))
            .then(left.class.cmp(&right.class))
            .then(left.method.cmp(&right.method))
            .then(left.descriptor.cmp(&right.descriptor))
            .then(left.pc.cmp(&right.pc))
    });
    println!(
        "scanned {} DEX entries, {classes} classes ({failed_classes} undecodable), \
         {methods} methods with code, {fallback_methods} methods needing a linear rescan",
        names.len()
    );
    if force_linear {
        println!(
            "instruction table: disabled by --linear, every code unit was treated as an opcode"
        );
    } else if unknown.is_empty() {
        println!("instruction table: every code unit decoded, no rescan was needed");
    } else {
        let mut sorted: Vec<(u16, usize)> = unknown.into_iter().collect();
        sorted.sort_unstable();
        println!("instruction table: unsized code units {sorted:?}");
    }
    println!("total: {} call sites", sites.len());
    for site in &sites {
        println!(
            "[{}] {}.{}{}  pc=0x{:04x} ({} code units, byte 0x{:04x})  op=0x{:02x} {}  id=0x{:04x}",
            site.dex,
            site.class,
            site.method,
            site.descriptor,
            site.pc,
            site.pc,
            site.pc * 2,
            site.op,
            op_name(site.op),
            site.index
        );
    }
    Ok(())
}
