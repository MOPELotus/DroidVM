//! ELF 加载与重定位（AArch64 共享库，仅所需子集）。

mod initializers;
mod pages;
mod relocations;
use crate::{startup::Image, Engine, Error, Module};
use goblin::elf::reloc::{
    R_AARCH64_ABS64, R_AARCH64_GLOB_DAT, R_AARCH64_JUMP_SLOT, R_AARCH64_NONE, R_AARCH64_RELATIVE,
};
use goblin::elf::sym::{
    STB_GLOBAL, STB_LOCAL, STB_WEAK, STT_FUNC, STT_NOTYPE, STT_OBJECT, STT_SECTION, STT_TLS,
    STV_DEFAULT, STV_PROTECTED,
};
use goblin::elf::Elf;
pub(crate) use initializers::Plan;
pub(crate) use pages::CodePages;
use sha2::{Digest, Sha256};

/// 把一条共享库映射进 guest 并把全部重定位落到桩/自有符号上。
pub fn load(engine: &mut Engine, name: &str, bytes: &[u8]) -> Result<(), Error> {
    let input = Input::new(engine, name, bytes)?;
    map(engine, input)
}

// Accept one filename, including embedded dots in the stem. The ZIP lookup
// still compares the exact spelling, including the case of the extension.
pub(crate) fn validate_library_name(name: &str) -> Result<(), Error> {
    if name.contains(['/', '\\', '\0'])
        || !name
            .rsplit_once('.')
            .is_some_and(|(stem, ext)| !stem.is_empty() && ext.eq_ignore_ascii_case("so"))
    {
        return Err(Error::DeviceProfile(
            "runtime library name is not a bare .so file".into(),
        ));
    }
    Ok(())
}

// Checks precede ELF parsing and refer to the same immutable bytes that
// will be mapped. Unconfigured engines can still run synthetic fixtures.
pub(super) struct Input<'a> {
    name: &'a str,
    bytes: &'a [u8],
}

impl<'a> Input<'a> {
    // A separately supplied system library has its own caller-pinned digest.
    // Never relax the APK entry checks for app-provided images.
    pub(super) fn sqlite(bytes: &'a [u8], expected: &[u8; 32]) -> Result<Self, Error> {
        const NAME: &str = "libdroidvm_sqlite.so";
        if &<[u8; 32]>::from(Sha256::digest(bytes)) != expected {
            return Err(Error::Elf("SQLite library SHA-256 mismatch".into()));
        }
        let elf = Elf::parse(bytes).map_err(|e| Error::Elf(e.to_string()))?;
        if elf.soname != Some(NAME) {
            return Err(Error::Elf("unexpected SQLite SONAME".into()));
        }
        Ok(Self { name: NAME, bytes })
    }

    pub(super) fn new(engine: &Engine, name: &'a str, bytes: &'a [u8]) -> Result<Self, Error> {
        engine.java_methods.verify_library(name, bytes)?;
        Ok(Self { name, bytes })
    }

    pub(super) fn name(&self) -> &str {
        self.name
    }

    pub(super) fn digest(&self) -> [u8; 32] {
        Sha256::digest(self.bytes).into()
    }

    // Only this profile dependency has an APK-backed implementation.
    // Keep the low-level map operation free of implicit constructor calls.
    pub(super) fn load_dependencies(&self, engine: &mut Engine) -> Result<(), Error> {
        const NDK: &str = "libndk_compat.so";
        if self.name != "libc++_shared.so" {
            return Ok(());
        }
        let runtime = Elf::parse(self.bytes).map_err(|e| Error::Elf(e.to_string()))?;
        if !runtime.libraries.contains(&NDK) {
            return Ok(());
        }
        let Some(bytes) = engine.java_methods.ndk_compat()? else {
            return Ok(());
        };
        let dependency = Elf::parse(&bytes).map_err(|e| Error::Elf(e.to_string()))?;
        if dependency.soname != Some(NDK) {
            return Err(Error::Elf("unexpected NDK compatibility SONAME".into()));
        }
        engine.start_once(Input {
            name: NDK,
            bytes: &bytes,
        })?;
        Ok(())
    }
}

pub(super) fn map(engine: &mut Engine, Input { name, bytes }: Input<'_>) -> Result<(), Error> {
    engine.require_idle_execution()?;
    let elf = Elf::parse(bytes).map_err(|e| Error::Elf(e.to_string()))?;
    let span = validate_image(&elf, bytes.len())?;
    relocations::validate(&elf)?;
    let base = engine.module_base(span)?;
    let plan = initializers::parse(&elf, base)?;
    let (mut pages, file_code) = pages::Layout::build(&elf, bytes, span)?;
    let mut image = Image::new(plan, &elf, base, file_code, Sha256::digest(bytes).into());
    if std::env::var_os("DROIDVM_TRACE").is_some() {
        eprintln!("map {name} base={base:#x} span={span:#x}");
    }
    let module = Module {
        name: name.to_owned(),
        base,
        size: span,
    };
    let mut relocs = 0_u32;
    for rel in elf
        .dynrelas
        .iter()
        .chain(elf.pltrelocs.iter())
        .filter(|r| r.r_type != R_AARCH64_NONE)
    {
        let addend = rel
            .r_addend
            .ok_or_else(|| Error::Elf("missing AArch64 RELA addend".into()))?
            as u64;
        let value = match rel.r_type {
            R_AARCH64_RELATIVE => base.wrapping_add(addend),
            R_AARCH64_ABS64 | R_AARCH64_GLOB_DAT | R_AARCH64_JUMP_SLOT => {
                let sym = elf.dynsyms.get(rel.r_sym).ok_or_else(|| {
                    Error::Elf(format!("invalid relocation symbol {}", rel.r_sym))
                })?;
                let sym_name = elf
                    .dynstrtab
                    .get_at(sym.st_name)
                    .ok_or_else(|| Error::Elf("invalid symbol name index".into()))?;
                let addr = resolve_symbol(engine, &sym, sym_name, base, span)?;
                addr.wrapping_add(addend)
            }
            other => return Err(Error::Elf(format!("{name}: 未处理的重定位 {other}"))),
        };
        pages.relocate(rel.r_offset, value)?;
        relocs += 1;
    }
    let mut exports = Vec::new();
    for sym in &elf.dynsyms {
        use goblin::elf::section_header::SHN_UNDEF;
        if sym.st_shndx != SHN_UNDEF as usize
            && matches!(sym.st_bind(), STB_GLOBAL | STB_WEAK)
            && matches!(sym.st_visibility(), STV_DEFAULT | STV_PROTECTED)
            && sym.st_type() != STT_TLS
        {
            if let Some(symbol_name) = elf.dynstrtab.get_at(sym.st_name).filter(|s| !s.is_empty()) {
                let address = defined_address(&sym, base, span)?;
                if symbol_name == "JNI_OnLoad" {
                    image.set_onload(address)?;
                }
                exports.push((symbol_name, address));
            }
        }
    }
    let mut address_symbols = Vec::new();
    for sym in &elf.dynsyms {
        if sym.st_shndx != 0 && sym.st_type() != STT_TLS {
            if let Some(name) = elf.dynstrtab.get_at(sym.st_name).filter(|s| !s.is_empty()) {
                address_symbols.push((
                    name.to_owned(),
                    defined_address(&sym, base, span)?,
                    sym.st_size,
                ));
            }
        }
    }
    pages.install(engine, base)?;
    for (name, address) in exports {
        engine.publish_linked_symbol(name, address);
    }
    engine.push_module(module)?;
    engine.dl_symbols.insert(base, address_symbols);
    engine.startup.insert(base, image);
    if std::env::var_os("DROIDVM_TRACE").is_some() {
        eprintln!("relocs={relocs}");
    }
    let _ = relocs;
    Ok(())
}

// Validate every segment before reserving memory or publishing any exports.
fn validate_image(elf: &Elf<'_>, file_len: usize) -> Result<u64, Error> {
    use goblin::elf::{header, program_header::PT_LOAD};
    if !elf.is_64
        || !elf.little_endian
        || elf.header.e_machine != header::EM_AARCH64
        || elf.header.e_type != header::ET_DYN
    {
        return Err(Error::Elf(
            "expected little-endian ELF64 AArch64 shared object".into(),
        ));
    }
    if elf
        .program_headers
        .iter()
        .any(|ph| ph.p_type == goblin::elf::program_header::PT_TLS)
    {
        // Native bionic_tls storage is not ELF TLS. Even a TLS image without TLS
        // relocations needs a module ID/template and per-thread initialization.
        return Err(Error::Elf(
            "ELF PT_TLS initialization is not implemented".into(),
        ));
    }
    let mut span = 0;
    for ph in elf.program_headers.iter().filter(|ph| ph.p_type == PT_LOAD) {
        let file_end = ph
            .p_offset
            .checked_add(ph.p_filesz)
            .filter(|end| *end <= file_len as u64)
            .ok_or_else(|| Error::Elf("PT_LOAD file range exceeds input".into()))?;
        let _ = file_end;
        if ph.p_filesz > ph.p_memsz {
            return Err(Error::Elf("PT_LOAD file size exceeds memory size".into()));
        }
        let memory_end = ph
            .p_vaddr
            .checked_add(ph.p_memsz)
            .ok_or_else(|| Error::Elf("PT_LOAD memory range overflow".into()))?;
        if ph.p_align > 1
            && (!ph.p_align.is_power_of_two()
                || ph.p_vaddr % ph.p_align != ph.p_offset % ph.p_align)
        {
            return Err(Error::Elf("invalid PT_LOAD alignment".into()));
        }
        span = span.max(memory_end);
    }
    if span == 0 {
        return Err(Error::Elf("no nonempty loadable segments".into()));
    }
    Ok(span)
}

fn defined_address(sym: &goblin::elf::sym::Sym, base: u64, span: u64) -> Result<u64, Error> {
    use goblin::elf::section_header::{SHN_ABS, SHN_LORESERVE};
    if !matches!(
        sym.st_type(),
        STT_NOTYPE | STT_FUNC | STT_OBJECT | STT_SECTION
    ) {
        return Err(Error::Elf("unsupported defined symbol type".into()));
    }
    if sym.st_shndx == SHN_ABS as usize {
        return Ok(sym.st_value);
    }
    if sym.st_shndx >= SHN_LORESERVE as usize
        || sym.st_value > span
        || sym.st_size > span - sym.st_value
    {
        return Err(Error::Elf(
            "symbol definition outside module or unsupported section".into(),
        ));
    }
    base.checked_add(sym.st_value)
        .ok_or_else(|| Error::Elf("symbol address overflow".into()))
}

fn resolve_symbol(
    engine: &mut Engine,
    sym: &goblin::elf::sym::Sym,
    name: &str,
    base: u64,
    span: u64,
) -> Result<u64, Error> {
    use goblin::elf::section_header::SHN_UNDEF;
    if sym.st_type() == STT_TLS {
        return Err(Error::Elf(format!(
            "TLS symbol {name} requires TLS relocation support"
        )));
    }
    let defined = sym.st_shndx != SHN_UNDEF as usize;
    if defined && (sym.st_bind() == STB_LOCAL || sym.st_visibility() != STV_DEFAULT) {
        return defined_address(sym, base, span);
    }
    if let Some(address) = engine.linked_symbols.get(name) {
        return Ok(*address);
    }
    if defined {
        return defined_address(sym, base, span);
    }
    if sym.st_bind() == STB_WEAK {
        return Ok(0);
    }
    if sym.st_bind() != STB_GLOBAL || sym.st_visibility() != STV_DEFAULT || name.is_empty() {
        return Err(Error::Elf(format!("invalid undefined symbol {name}")));
    }
    match sym.st_type() {
        STT_FUNC | STT_NOTYPE => engine.import_stub(name),
        STT_OBJECT if matches!(name, "environ" | "__environ") || crate::stdio::is_data(name) => {
            engine.data_import(name)
        }
        STT_OBJECT => Err(Error::UnsupportedImport(format!("data symbol {name}"))),
        _ => Err(Error::Elf(format!("unsupported symbol type for {name}"))),
    }
}

#[cfg(test)]
mod symbol_tests {
    use super::*;
    use goblin::elf::{
        section_header::{SHN_ABS, SHN_UNDEF},
        sym::Sym,
    };

    fn symbol(binding: u8, kind: u8, section: usize, value: u64) -> Sym {
        Sym {
            st_info: (binding << 4) | kind,
            st_shndx: section,
            st_value: value,
            ..Sym::default()
        }
    }

    #[test]
    fn loaded_data_and_functions_resolve_to_existing_definitions() {
        let mut engine = Engine::new().unwrap();
        engine.publish_linked_symbol("function", 0x4000_0040);
        engine.publish_linked_symbol("data", 0x4000_0080);
        engine.publish_linked_symbol("function", 0x4100_0040);
        for (name, kind, expected) in [
            ("function", STT_FUNC, 0x4000_0040),
            ("data", STT_OBJECT, 0x4000_0080),
        ] {
            let sym = symbol(STB_GLOBAL, kind, SHN_UNDEF as usize, 0);
            assert_eq!(
                resolve_symbol(&mut engine, &sym, name, 0x4200_0000, 4096).unwrap(),
                expected
            );
            assert!(!engine.imports.contains_key(name));
        }
    }

    #[test]
    fn definitions_use_section_identity_instead_of_zero_value() {
        let mut engine = Engine::new().unwrap();
        let sym = symbol(STB_GLOBAL, STT_OBJECT, 1, 0);
        assert_eq!(
            resolve_symbol(&mut engine, &sym, "zero_offset", 0x4000_0000, 4096).unwrap(),
            0x4000_0000
        );
        let sym = symbol(STB_GLOBAL, STT_OBJECT, SHN_ABS as usize, 123);
        assert_eq!(
            resolve_symbol(&mut engine, &sym, "absolute", 0x4000_0000, 4096).unwrap(),
            123
        );
        let mut sym = symbol(STB_GLOBAL, STT_OBJECT, 1, 4090);
        sym.st_size = 8;
        assert!(resolve_symbol(&mut engine, &sym, "overflow", 0x4000_0000, 4096).is_err());
    }

    #[test]
    fn local_and_protected_definitions_are_not_preempted() {
        let mut engine = Engine::new().unwrap();
        engine.publish_linked_symbol("name", 0x4000_0010);
        let mut sym = symbol(STB_GLOBAL, STT_FUNC, 1, 32);
        assert_eq!(
            resolve_symbol(&mut engine, &sym, "name", 0x4100_0000, 4096).unwrap(),
            0x4000_0010
        );
        sym.st_other = STV_PROTECTED;
        assert_eq!(
            resolve_symbol(&mut engine, &sym, "name", 0x4100_0000, 4096).unwrap(),
            0x4100_0020
        );
        sym.st_other = STV_DEFAULT;
        sym.st_info = (STB_LOCAL << 4) | STT_FUNC;
        assert_eq!(
            resolve_symbol(&mut engine, &sym, "name", 0x4100_0000, 4096).unwrap(),
            0x4100_0020
        );
    }

    #[test]
    fn weak_undefined_is_null_but_unknown_data_and_tls_fail_closed() {
        let mut engine = Engine::new().unwrap();
        let sym = symbol(STB_WEAK, STT_FUNC, SHN_UNDEF as usize, 0);
        assert_eq!(
            resolve_symbol(&mut engine, &sym, "weak", 0x4000_0000, 4096).unwrap(),
            0
        );
        assert!(!engine.imports.contains_key("weak"));
        for kind in [STT_OBJECT, STT_TLS] {
            let sym = symbol(STB_GLOBAL, kind, SHN_UNDEF as usize, 0);
            assert!(resolve_symbol(&mut engine, &sym, "unsupported", 0x4000_0000, 4096).is_err());
            assert!(!engine.imports.contains_key("unsupported"));
        }
    }
}
