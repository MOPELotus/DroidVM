//! Android 16 bionic `libdl` entry points for the guest.
//!
//! Only the process-global scope is modeled. This VM hosts a single guest
//! process, and the guest resolves its one dynamic symbol through
//! `dlsym(RTLD_DEFAULT, ...)`, so a handle is the global scope and a named
//! library handle is not something this engine hands out.
//!
//! Source: bionic android-16.0.0_r1/libdl/libdl.cpp and `linker` `dlfcn.cpp`.
use crate::{Engine, Error};

/// `RTLD_DEFAULT` is the null handle on Android.
const RTLD_DEFAULT: u64 = 0;
const RTLD_LAZY: u32 = 1;
const RTLD_NOW: u32 = 2;
const RTLD_NOLOAD: u32 = 4;
const RTLD_GLOBAL: u32 = 0x100;
const RTLD_LOCAL: u32 = 0;
/// Every flag `dlopen` accepts. `RTLD_LAZY` and `RTLD_NOW` cannot combine.
const KNOWN_FLAGS: u32 = RTLD_LAZY | RTLD_NOW | RTLD_NOLOAD | RTLD_GLOBAL | RTLD_LOCAL;

/// The dynamic symbols a guest may resolve through `dlsym`.
///
/// Each name maps to an import stub this engine already implements, so the
/// address the guest caches is a real callable entry rather than a fabricated
/// pointer. A name outside this set is reported through `dlerror` and answers
/// null, exactly as bionic does for an unresolved symbol.
const RESOLVABLE: &[&str] = &["__system_property_get"];

pub(crate) fn supports(name: &str) -> bool {
    matches!(name, "dlopen" | "dlsym" | "dlclose" | "dlerror" | "dladdr")
}

/// Record the pending `dlerror` message, or clear it.
///
/// bionic keeps the text in thread-local storage until the next `dlerror` on
/// the same thread. One buffer per engine is the faithful shape for a guest
/// that reads it on the thread that raised it.
fn set_error(engine: &mut Engine, message: Option<String>) -> Result<(), Error> {
    let buffer = engine.dl_error_buffer()?;
    match message {
        Some(text) => {
            engine.write(buffer, text.as_bytes())?;
            engine.write_u32(buffer + text.len() as u64, 0)?;
            engine.dl_error_pending = true;
        }
        None => engine.dl_error_pending = false,
    }
    Ok(())
}

/// `void *dlopen(const char *filename, int flags)`
fn dlopen(engine: &mut Engine) -> Result<(), Error> {
    let pointer = engine.reg(0)?;
    let flags = engine.reg(1)? as u32;
    if flags & !KNOWN_FLAGS != 0 || (flags & RTLD_LAZY != 0 && flags & RTLD_NOW != 0) {
        set_error(engine, Some("invalid flags for dlopen".into()))?;
        return engine.set_ret(0);
    }
    // A null name opens the global scope, which already holds every symbol
    // this process loaded.
    if pointer == 0 {
        return engine.set_ret(RTLD_DEFAULT);
    }
    let name = engine.read_cstr(pointer)?;
    if name.is_empty() {
        set_error(engine, Some("invalid library name".into()))?;
        return engine.set_ret(0);
    }
    // Loading a library this VM does not have is a real failure. Handing back a
    // fabricated handle would let the guest resolve addresses that do not exist.

    set_error(engine, Some(format!("library not found: {name}")))?;
    engine.set_ret(0)
}

/// `void *dlsym(void *handle, const char *symbol)`
fn dlsym(engine: &mut Engine) -> Result<(), Error> {
    let handle = engine.reg(0)?;
    let pointer = engine.reg(1)?;
    if handle != RTLD_DEFAULT {
        set_error(engine, Some("invalid handle for dlsym".into()))?;
        return engine.set_ret(0);
    }
    if pointer == 0 {
        set_error(engine, Some("invalid symbol name".into()))?;
        return engine.set_ret(0);
    }
    let name = engine.read_cstr(pointer)?;
    if name.is_empty() {
        set_error(engine, Some("invalid symbol name".into()))?;
        return engine.set_ret(0);
    }

    if !RESOLVABLE.contains(&name.as_str()) {
        set_error(engine, Some(format!("symbol not found: {name}")))?;
        return engine.set_ret(0);
    }
    // The import stub is a real host-dispatched entry, so the guest can call
    // the cached pointer through `blr`.
    let address = engine.import_stub(&name)?;
    engine.set_ret(address)
}

/// `int dlclose(void *handle)`
fn dlclose(engine: &mut Engine) -> Result<(), Error> {
    let handle = engine.reg(0)?;
    if handle != RTLD_DEFAULT {
        set_error(engine, Some("invalid handle for dlclose".into()))?;
        return engine.set_ret(0);
    }
    engine.set_ret(0)
}

/// `char *dlerror(void)`
fn dlerror(engine: &mut Engine) -> Result<(), Error> {
    if !engine.dl_error_pending {
        return engine.set_ret(0);
    }
    // bionic clears the pending message once it has been handed out.
    engine.dl_error_pending = false;
    let buffer = engine.dl_error_buffer()?;
    engine.set_ret(buffer)
}

// Android 16 linker.cpp: a miss does not set errno or dlerror.
fn dladdr(engine: &mut Engine) -> Result<(), Error> {
    let address = engine.reg(0)?;
    let info = engine.reg(1)?;
    crate::libc_memory::access(engine, info, 32, true)?;
    let Some(module) = engine
        .modules
        .iter()
        .find(|m| address >= m.base && address - m.base < m.size)
        .cloned()
    else {
        return engine.set_ret(0);
    };
    let path = if module.name.starts_with('/') {
        module.name.clone()
    } else {
        let paths: Vec<_> = engine
            .apk_library_roots
            .keys()
            .filter_map(|root| {
                let mut path = root.clone();
                path.push(b'/');
                path.extend_from_slice(module.name.as_bytes());
                engine
                    .mounts
                    .lookup(&path)
                    .and_then(Result::ok)
                    .map(|_| path)
            })
            .collect();
        if paths.len() != 1 {
            return Err(Error::DeviceProfile(
                "dladdr requires one real guest module path".into(),
            ));
        }
        String::from_utf8(paths[0].clone())
            .map_err(|_| Error::DeviceProfile("non-UTF8 module path".into()))?
    };
    let symbol = engine
        .dl_symbols
        .get(&module.base)
        .ok_or_else(|| Error::Elf("missing dladdr symbol metadata".into()))?
        .iter()
        .find(|(_, start, size)| address >= *start && address - *start < *size)
        .cloned();
    let fname = guest_string(engine, &path)?;
    let (sname, saddr) = match symbol {
        Some((name, start, _)) => (guest_string(engine, &name)?, start),
        None => (0, 0),
    };
    let mut bytes = Vec::with_capacity(32);
    for value in [fname, module.base, sname, saddr] {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    engine.write(info, &bytes)?;
    engine.set_ret(1)
}
fn guest_string(engine: &mut Engine, value: &str) -> Result<u64, Error> {
    let pointer = engine.alloc_data(value.len() as u64 + 1, 1)?;
    engine.write(pointer, value.as_bytes())?;
    engine.write(pointer + value.len() as u64, &[0])?;
    Ok(pointer)
}
pub(crate) fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    match name {
        "dladdr" => dladdr(engine),
        "dlopen" => dlopen(engine),
        "dlsym" => dlsym(engine),
        "dlclose" => dlclose(engine),
        "dlerror" => dlerror(engine),
        _ => Err(Error::UnsupportedImport(name.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invoke(engine: &mut Engine, name: &str, args: &[u64]) -> Result<u64, Error> {
        for (i, &value) in args.iter().enumerate() {
            engine.uc.reg_write(crate::reg_x(i as u32), value).unwrap();
        }
        call(engine, name)?;
        engine.reg(0)
    }

    fn text(engine: &mut Engine, value: &str) -> u64 {
        let address = engine.alloc_data(value.len() as u64 + 1, 1).unwrap();
        engine.write(address, value.as_bytes()).unwrap();
        engine.write_u32(address + value.len() as u64, 0).unwrap();
        address
    }

    fn message(engine: &Engine) -> String {
        let buffer = engine.dl_error.expect("dlerror buffer");
        let bytes = engine.read(buffer, 128).unwrap();
        let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
        String::from_utf8_lossy(&bytes[..end]).into_owned()
    }

    #[test]
    fn dlsym_resolves_the_property_getter_to_a_callable_import_stub() {
        let mut engine = Engine::new().unwrap();
        let symbol = text(&mut engine, "__system_property_get");
        let address = invoke(&mut engine, "dlsym", &[RTLD_DEFAULT, symbol]).unwrap();
        // A real stub, not a fabricated pointer: the guest calls it through blr.
        assert_ne!(address, 0);
        assert_eq!(
            address,
            engine.import_stub("__system_property_get").unwrap()
        );
        // A successful resolution leaves no pending error.
        assert_eq!(invoke(&mut engine, "dlerror", &[]).unwrap(), 0);
    }

    #[test]
    fn an_unresolved_symbol_answers_null_and_reports_through_dlerror() {
        let mut engine = Engine::new().unwrap();
        let symbol = text(&mut engine, "no_such_symbol");
        assert_eq!(
            invoke(&mut engine, "dlsym", &[RTLD_DEFAULT, symbol]).unwrap(),
            0
        );
        let reported = invoke(&mut engine, "dlerror", &[]).unwrap();
        assert_ne!(reported, 0);
        assert!(message(&engine).contains("no_such_symbol"));
        // bionic clears the message once it has been handed out.
        assert_eq!(invoke(&mut engine, "dlerror", &[]).unwrap(), 0);
    }

    #[test]
    fn a_non_default_handle_or_empty_name_never_resolves() {
        let mut engine = Engine::new().unwrap();
        let symbol = text(&mut engine, "__system_property_get");
        assert_eq!(invoke(&mut engine, "dlsym", &[1, symbol]).unwrap(), 0);
        assert!(message(&engine).contains("invalid handle"));
        assert_eq!(invoke(&mut engine, "dlsym", &[RTLD_DEFAULT, 0]).unwrap(), 0);
        assert!(message(&engine).contains("invalid symbol name"));
        let empty = text(&mut engine, "");
        assert_eq!(
            invoke(&mut engine, "dlsym", &[RTLD_DEFAULT, empty]).unwrap(),
            0
        );
    }

    #[test]
    fn dlopen_opens_the_global_scope_and_refuses_a_library_it_does_not_have() {
        let mut engine = Engine::new().unwrap();
        // A null name is the global scope every loaded module already shares.
        assert_eq!(
            invoke(&mut engine, "dlopen", &[0, u64::from(RTLD_NOW)]).unwrap(),
            0
        );
        assert_eq!(invoke(&mut engine, "dlerror", &[]).unwrap(), 0);

        let library = text(&mut engine, "libfoo.so");
        assert_eq!(
            invoke(&mut engine, "dlopen", &[library, u64::from(RTLD_NOW)]).unwrap(),
            0
        );
        assert!(message(&engine).contains("libfoo.so"));
    }

    #[test]
    fn dlopen_rejects_flags_bionic_does_not_accept() {
        let mut engine = Engine::new().unwrap();
        // RTLD_LAZY and RTLD_NOW are mutually exclusive binding modes.
        let both = u64::from(RTLD_LAZY | RTLD_NOW);
        assert_eq!(invoke(&mut engine, "dlopen", &[0, both]).unwrap(), 0);
        assert!(message(&engine).contains("invalid flags"));
        assert_eq!(invoke(&mut engine, "dlopen", &[0, 0x8000]).unwrap(), 0);
        assert!(message(&engine).contains("invalid flags"));
    }

    #[test]
    fn dlclose_accepts_the_global_scope_and_rejects_any_other_handle() {
        let mut engine = Engine::new().unwrap();
        assert_eq!(invoke(&mut engine, "dlclose", &[RTLD_DEFAULT]).unwrap(), 0);
        assert_eq!(invoke(&mut engine, "dlclose", &[7]).unwrap(), 0);
        assert!(message(&engine).contains("invalid handle"));
    }
}

#[cfg(test)]
mod address_tests {
    use super::*;
    fn run(e: &mut Engine, address: u64, info: u64) -> Result<u64, Error> {
        e.uc.reg_write(crate::reg_x(0), address).unwrap();
        e.uc.reg_write(crate::reg_x(1), info).unwrap();
        call(e, "dladdr")?;
        e.reg(0)
    }
    #[test]
    fn dladdr_writes_real_module_and_symbol_fields_and_handles_misses() {
        let mut e = Engine::new().unwrap();
        let base = e.alloc_data(64, 8).unwrap();
        let info = e.alloc_data(32, 8).unwrap();
        e.modules.push(crate::Module {
            name: "/guest/lib/test.so".into(),
            base,
            size: 64,
        });
        e.dl_symbols
            .insert(base, vec![("function".into(), base + 8, 8)]);
        assert_eq!(run(&mut e, base + 9, info).unwrap(), 1);
        let fields: Vec<_> = e
            .read(info, 32)
            .unwrap()
            .chunks_exact(8)
            .map(|b| u64::from_le_bytes(b.try_into().unwrap()))
            .collect();
        assert_eq!(e.read_cstr(fields[0]).unwrap(), "/guest/lib/test.so");
        assert_eq!(fields[1], base);
        assert_eq!(e.read_cstr(fields[2]).unwrap(), "function");
        assert_eq!(fields[3], base + 8);
        assert_eq!(run(&mut e, base + 30, info).unwrap(), 1);
        assert_eq!(e.read(info + 16, 16).unwrap(), [0; 16]);
        assert_eq!(run(&mut e, 1, info).unwrap(), 0);
        assert!(run(&mut e, base, 0).is_err());
        assert!(run(&mut e, base, u64::MAX).is_err());
        let stub = e.import_stub("dladdr").unwrap();
        assert_eq!(e.host_imports[&stub], "dladdr");
    }
}
