//! Read the guest's current ELF64 environ cell without creating imports.
use crate::{strings, Engine, Error};

// Bound a lookup even when guest pointers repeatedly alias the same string.
const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: usize = 2 * 1024 * 1024;

pub(super) fn lookup(e: &Engine, key: &str) -> Result<Option<String>, Error> {
    let Some(&cell) = e.imports.get("environ") else {
        return Ok(None);
    };
    if key.is_empty() || key.contains(['=', '\0']) {
        return Ok(None);
    }
    let mut slot = e.read_u64(cell)?;
    if slot == 0 {
        return Ok(None);
    }
    let mut remaining = MAX_BYTES;
    for _ in 0..MAX_ENTRIES {
        let pointer = e.read_u64(slot)?;
        if pointer == 0 {
            return Ok(None);
        }
        let entry = strings::c_bytes(e, pointer)?;
        remaining = remaining
            .checked_sub(entry.len() + 1)
            .ok_or_else(|| Error::Allocation("guest environment byte budget exceeded".into()))?;
        if let Some(value) = entry
            .strip_prefix(key.as_bytes())
            .and_then(|suffix| suffix.strip_prefix(b"="))
        {
            let value = std::str::from_utf8(value).map_err(|_| {
                Error::InvalidJavaString("invalid UTF-8 in guest environment value".into())
            })?;
            return Ok(Some(value.to_owned()));
        }
        slot = slot
            .checked_add(8)
            .ok_or_else(|| Error::Allocation("guest environment pointer overflow".into()))?;
    }
    if e.read_u64(slot)? != 0 {
        return Err(Error::Allocation(
            "guest environment entry limit exceeded".into(),
        ));
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PAGE;
    use unicorn_engine::{uc_error, unicorn_const::Prot};

    fn install(e: &mut Engine, entries: &[&[u8]]) -> u64 {
        let cell = e.data_import("__environ").unwrap();
        let table = e.alloc_data((entries.len() as u64 + 1) * 8, 8).unwrap();
        for (i, bytes) in entries.iter().enumerate() {
            let pointer = e.alloc_data(bytes.len() as u64 + 1, 8).unwrap();
            e.write(pointer, bytes).unwrap();
            e.write(pointer + bytes.len() as u64, &[0]).unwrap();
            e.write_u64(table + i as u64 * 8, pointer).unwrap();
        }
        e.write_u64(table + entries.len() as u64 * 8, 0).unwrap();
        e.write_u64(cell, table).unwrap();
        table
    }

    #[test]
    fn follows_the_current_guest_table_and_never_falls_back_to_host_variables() {
        let mut e = Engine::new().unwrap();
        assert_eq!(lookup(&e, "PATH").unwrap(), None);
        assert!(!e.imports.contains_key("environ"));
        let cell = e.data_import("environ").unwrap();
        assert_eq!(lookup(&e, "PATH").unwrap(), None);
        install(&mut e, &[b"PATH=/guest/bin"]);
        assert_eq!(lookup(&e, "PATH").unwrap().as_deref(), Some("/guest/bin"));
        install(&mut e, &[b"PATH="]);
        assert_eq!(lookup(&e, "PATH").unwrap().as_deref(), Some(""));
        e.write_u64(cell, 0).unwrap();
        assert_eq!(lookup(&e, "PATH").unwrap(), None);
    }

    #[test]
    fn matches_the_first_exact_byte_key_and_decodes_only_its_value() {
        let mut e = Engine::new().unwrap();
        install(
            &mut e,
            &[
                b"ROOT_SUFFIX=other",
                b"ROOT",
                b"\xff=ignored",
                b"OTHER=\xff",
                "ROOT=/缓存/a=b".as_bytes(),
                b"ROOT=later",
            ],
        );
        assert_eq!(lookup(&e, "ROOT").unwrap().as_deref(), Some("/缓存/a=b"));
        for key in ["root", "ROOT=/缓存/a", "ROOT\0", ""] {
            assert_eq!(lookup(&e, key).unwrap(), None);
        }
        assert!(matches!(
            lookup(&e, "OTHER"),
            Err(Error::InvalidJavaString(_))
        ));
    }

    #[test]
    fn stops_at_page_end_and_propagates_bad_entry_and_table_addresses() {
        let mut e = Engine::new().unwrap();
        let table = install(&mut e, &[]);
        let page = 0x7900_0000;
        e.uc.mem_map(page, PAGE, Prot::READ | Prot::WRITE).unwrap();
        let tail = page + PAGE - 4;
        e.write(tail, b"K=v\0").unwrap();
        e.write_u64(table, tail).unwrap();
        assert_eq!(lookup(&e, "K").unwrap().as_deref(), Some("v"));
        e.write(tail + 3, b"x").unwrap();
        assert!(matches!(
            lookup(&e, "K"),
            Err(Error::Unicorn(uc_error::READ_UNMAPPED))
        ));
        e.write_u64(table, u64::MAX).unwrap();
        assert!(lookup(&e, "K").is_err());
        let cell = e.data_import("environ").unwrap();
        e.write_u64(cell, u64::MAX - 3).unwrap();
        assert!(lookup(&e, "K").is_err());
    }

    #[test]
    fn repeated_pointers_cannot_exceed_the_table_or_byte_budget() {
        let mut e = Engine::new().unwrap();
        let cell = e.data_import("environ").unwrap();
        let short = e.alloc_data(8, 8).unwrap();
        e.write(short, b"A=1\0").unwrap();
        let table = e.alloc_data((MAX_ENTRIES as u64 + 1) * 8, 8).unwrap();
        e.write_u64(cell, table).unwrap();
        e.write(table, &short.to_le_bytes().repeat(MAX_ENTRIES))
            .unwrap();
        let sentinel = table + MAX_ENTRIES as u64 * 8;
        e.write_u64(sentinel, 0).unwrap();
        assert_eq!(lookup(&e, "B").unwrap(), None);
        e.write_u64(sentinel, short).unwrap();
        assert!(matches!(lookup(&e, "B"), Err(Error::Allocation(_))));

        let large = e.alloc_data(PAGE, PAGE).unwrap();
        e.write(large, &vec![b'x'; PAGE as usize - 1]).unwrap();
        e.write(large + PAGE - 1, &[0]).unwrap();
        let count = MAX_BYTES / PAGE as usize + 1;
        e.write(table, &large.to_le_bytes().repeat(count)).unwrap();
        e.write_u64(table + count as u64 * 8, 0).unwrap();
        assert!(matches!(lookup(&e, "B"), Err(Error::Allocation(_))));
    }
}
