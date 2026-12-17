//! Bionic C++ process/DSO destructor registration; guest finalization is not yet implemented.
use crate::{Engine, Error};
const MAX_ENTRIES: usize = 65536;
// Exact guest pointer values: callback function, callback argument, DSO cookie.
type Entry = (u64, u64, u64);
#[derive(Debug, Default)]
pub(crate) struct Store {
    entries: Vec<Entry>,
}
impl Store {
    fn register(&mut self, function: u64, argument: u64, dso: u64) -> bool {
        if function == 0
            || self.entries.len() >= MAX_ENTRIES
            || self.entries.try_reserve(1).is_err()
        {
            return false;
        }
        self.entries.push((function, argument, dso));
        true
    }
}
pub(crate) fn supports(name: &str) -> bool {
    matches!(name, "__cxa_atexit" | "__cxa_thread_atexit_impl")
}
pub(crate) fn call(engine: &mut Engine, name: &str) -> Result<(), Error> {
    if name == "__cxa_thread_atexit_impl" {
        return crate::pthread::cxx::register(engine);
    }
    if !supports(name) {
        return Err(Error::UnsupportedImport(name.into()));
    }
    let function = engine.reg(0)?;
    let argument = engine.reg(1)?;
    let dso = engine.reg(2)?;
    let success = engine.destructors.register(function, argument, dso);
    // C int result in w0: successful append returns 0; rejected registration returns -1.
    engine.set_ret(if success { 0 } else { u64::from(u32::MAX) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, RegisterARM64};
    fn register(engine: &mut Engine, function: u64, argument: u64, dso: u64) -> u64 {
        for (register, value) in [
            (RegisterARM64::X0, function),
            (RegisterARM64::X1, argument),
            (RegisterARM64::X2, dso),
        ] {
            engine.uc.reg_write(register, value).unwrap();
        }
        call(engine, "__cxa_atexit").unwrap();
        engine.reg(0).unwrap()
    }
    #[test]
    fn records_exact_callback_arguments_dso_order_and_duplicates_without_dereferencing_pointers() {
        let mut engine = Engine::new().unwrap();
        crate::clocks::set_errno(&mut engine, 77).unwrap();
        let cursor = engine.objects.next;
        let data = engine.next_data;
        for entry in [(0x1234, 0, 0), (u64::MAX, 0x5678, 0xabcd), (0x1234, 0, 0)] {
            assert_eq!(register(&mut engine, entry.0, entry.1, entry.2), 0);
        }
        assert_eq!(
            engine.destructors.entries,
            [(0x1234, 0, 0), (u64::MAX, 0x5678, 0xabcd), (0x1234, 0, 0)]
        );
        assert_eq!(engine.objects.next, cursor);
        assert_eq!(engine.next_data, data);
        assert_eq!(
            register(&mut engine, 0, 0xffff, 0xeeee),
            u64::from(u32::MAX)
        );
        assert_eq!(engine.destructors.entries.len(), 3);
        assert_eq!(
            engine
                .read(crate::clocks::errno_cell(&engine).unwrap(), 4)
                .unwrap(),
            77_u32.to_le_bytes()
        ); // null callback does not assign errno
    }
    #[test]
    fn resource_limit_rejects_new_registration_without_overwriting_existing_entries() {
        let mut store = Store::default();
        for index in 0..MAX_ENTRIES {
            assert!(store.register(1, index as u64, 2));
        }
        assert!(!store.register(3, 4, 5));
        assert!(!store.register(0, 4, 5));
        assert_eq!(store.entries.len(), MAX_ENTRIES);
        assert_eq!(store.entries[0], (1, 0, 2));
        assert_eq!(
            store.entries[MAX_ENTRIES - 1],
            (1, (MAX_ENTRIES - 1) as u64, 2)
        );
    }
    #[test]
    fn guest_import_records_once_per_call_and_does_not_run_or_drop_callbacks_between_onloads() {
        let mut engine = Engine::new().unwrap();
        let marker = engine.alloc_data(8, 8).unwrap();
        let callback = engine
            .words_stub(&[0x5280_00e1, 0xb900_0001, 0xd65f_03c0])
            .unwrap(); // mov w1,#7; str w1,[x0]; ret
        let import = engine.import_stub("__cxa_atexit").unwrap();
        for (register, value) in [
            (RegisterARM64::X19, callback),
            (RegisterARM64::X20, marker),
            (RegisterARM64::X21, marker + 4),
            (RegisterARM64::X22, import),
        ] {
            engine.uc.reg_write(register, value).unwrap();
        }
        let words = [
            0xa9bf_7bfd,
            0xaa13_03e0,
            0xaa14_03e1,
            0xaa15_03e2,
            0xd63f_02c0,
            0xd280_00c0,
            0xf2a0_0020,
            0xa8c1_7bfd,
            0xd65f_03c0,
        ];
        let base = engine.words_stub(&words).unwrap();
        engine.export("JNI_OnLoad", base);
        let module = Module {
            name: "atexit-test.so".into(),
            base,
            size: words.len() as u64 * 4,
        };
        engine.run_onload(&module).unwrap();
        assert_eq!(engine.destructors.entries, [(callback, marker, marker + 4)]);
        assert_eq!(engine.read(marker, 4).unwrap(), [0; 4]);
        engine.run_onload(&module).unwrap();
        assert_eq!(
            engine.destructors.entries,
            [
                (callback, marker, marker + 4),
                (callback, marker, marker + 4)
            ]
        );
        assert_eq!(engine.read(marker, 4).unwrap(), [0; 4]);
        for name in ["__cxa_finalize", "exit", "atexit"] {
            let address = engine.import_stub(name).unwrap();
            assert!(engine.unsupported_imports.contains_key(&address));
        }
        assert_eq!(engine.destructors.entries.len(), 2);
    }
}
