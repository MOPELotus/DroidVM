//! Android 16 bionic `linker_soinfo.cpp`, `call_function` and `call_constructors`.
//! Execution is scoped to explicit library loads on a managed VM thread.
use crate::{elf::Plan, execution, Engine, Error, Module, RegisterARM64};
use goblin::elf::{program_header::PT_LOAD, Elf};
use std::ops::Range;

const BUDGET: usize = 20_000_000;

#[derive(Clone, Copy)]
enum State {
    Pending,
    Running,
    Complete,
    Failed,
}

#[derive(Clone, Copy)]
enum JniLoad {
    Pending,
    Running,
    Complete,
    Rejected,
    Interrupted,
}

pub(crate) enum Rejection {
    Returned(u32),
    Previous,
}

pub(crate) struct Image {
    plan: Plan,
    base: u64,
    segments: Vec<Range<u64>>,
    pub(crate) file_code: crate::elf::CodePages,
    onload: Option<u64>,
    state: State,
    digest: [u8; 32],
    jni_load: JniLoad,
}

impl Image {
    #[cfg(test)]
    pub(crate) fn synthetic(base: u64, size: u64, file_code: crate::elf::CodePages) -> Self {
        Self {
            plan: Plan::default(),
            base,
            segments: std::iter::once(base..base + size).collect(),
            file_code,
            onload: None,
            state: State::Pending,
            digest: [0; 32],
            jni_load: JniLoad::Pending,
        }
    }

    pub(crate) fn new(
        plan: Plan,
        elf: &Elf<'_>,
        base: u64,
        file_code: crate::elf::CodePages,
        digest: [u8; 32],
    ) -> Self {
        let segments = elf
            .program_headers
            .iter()
            .filter(|ph| ph.p_type == PT_LOAD)
            .map(|ph| base + ph.p_vaddr..base + ph.p_vaddr + ph.p_memsz)
            .collect();
        Self {
            plan,
            base,
            segments,
            file_code,
            onload: None,
            state: State::Pending,
            digest,
            jni_load: JniLoad::Pending,
        }
    }

    pub(super) fn executable(&self, address: u64) -> bool {
        // Use the final page mapping, not the union of original PF_X spans.
        // BSS and file padding belong to no verified instruction range.
        address
            .checked_sub(self.base)
            .is_some_and(|offset| self.file_code.instruction(offset))
    }

    pub(crate) fn set_onload(&mut self, address: u64) -> Result<(), Error> {
        if !self.executable(address) || self.onload.is_some_and(|pc| pc != address) {
            return Err(Error::Elf("invalid or ambiguous JNI_OnLoad export".into()));
        }
        self.onload = Some(address);
        Ok(())
    }
}

impl Engine {
    // Android 16 linker.cpp, find_containing_library. Tagged globals and BSS
    // belong to the DSO, but padding mapped by page rounding does not.
    pub(crate) fn containing_library(&self, tagged_address: u64) -> Option<u64> {
        let address = tagged_address & 0x00ff_ffff_ffff_ffff;
        self.modules.iter().find_map(|module| {
            if address < module.base || address - module.base >= module.size {
                return None;
            }
            let image = self.startup.get(&module.base)?;
            image
                .segments
                .iter()
                .any(|segment| segment.contains(&address))
                .then_some(module.base)
        })
    }

    /// Map an ELF image against the already loaded dependency scope, then
    /// execute its initializers. JNI entry is a separate VM operation.
    pub fn load_library(&mut self, name: &str, bytes: &[u8]) -> Result<Module, Error> {
        let input = crate::elf::Input::new(self, name, bytes)?;
        self.start_image(input)
    }

    // Single APK loader. Only reuse an unambiguous mapping of the same
    // verified bytes, including when a dependency was opened earlier.
    pub(super) fn start_once(&mut self, input: crate::elf::Input<'_>) -> Result<Module, Error> {
        self.require_idle_execution()?;
        let mut existing = self.modules.iter().filter(|m| m.name == input.name());
        let Some(module) = existing.next().cloned() else {
            return self.start_image(input);
        };
        if existing.next().is_some()
            || self
                .startup
                .get(&module.base)
                .is_none_or(|image| image.digest != input.digest())
        {
            return Err(Error::Elf("ambiguous or replaced library image".into()));
        }
        self.run_constructors(&module)?;
        Ok(module)
    }

    /// Load a library for this VM's single class loader. Unlike explicit
    /// `run_onload`, repeated requests use the first JNI initialization result.
    pub fn load_jni_library(&mut self, name: &str, bytes: &[u8]) -> Result<Module, Error> {
        let input = crate::elf::Input::new(self, name, bytes)?;
        self.load_jni_input(input, false)
    }

    pub(super) fn load_jni_input(
        &mut self,
        input: crate::elf::Input<'_>,
        require_entry: bool,
    ) -> Result<Module, Error> {
        self.load_jni_report(input, require_entry, &mut None)
    }

    pub(crate) fn load_jni_report(
        &mut self,
        input: crate::elf::Input<'_>,
        require_entry: bool,
        rejection: &mut Option<Rejection>,
    ) -> Result<Module, Error> {
        *rejection = None;
        if crate::jni::pending(self).is_some() {
            return Err(Error::JniContext(
                "library request with pending exception".into(),
            ));
        }
        if self.current_tid != self.process_id && !crate::jni::is_attached(self) {
            return Err(Error::JniContext("unattached native library load".into()));
        }
        let module = self.start_once(input)?;
        let image = self
            .startup
            .get_mut(&module.base)
            .expect("started ELF image");
        if image.onload.is_none() {
            // ART java_vm_ext.cc:1119-1123 permits plain libraries. The
            // registration profile independently requires both JNI entries.
            return if require_entry {
                Err(Error::NoOnLoad)
            } else {
                Ok(module)
            };
        }
        match image.jni_load {
            JniLoad::Complete => return Ok(module),
            JniLoad::Rejected => {
                *rejection = Some(Rejection::Previous);
                return Err(Error::OnLoadFailed);
            }
            JniLoad::Interrupted => return Err(Error::OnLoadFailed),
            JniLoad::Running => {
                return Err(Error::JniContext("concurrent JNI library request".into()))
            }
            JniLoad::Pending => image.jni_load = JniLoad::Running,
        }
        let mut version = None;
        let result = self.invoke_onload(&module, BUDGET, &mut version);
        // ART records the version verdict independently of an outstanding
        // Java exception. Never replay a partially executed native entry.
        let accepted = result.is_ok()
            || (matches!(result, Err(Error::UncaughtJavaException { .. }))
                && version.is_some_and(crate::jni::valid_jni_version));
        let image = self
            .startup
            .get_mut(&module.base)
            .expect("started ELF image");
        image.jni_load = if accepted {
            JniLoad::Complete
        } else if let Some(v) = version.filter(|&v| !crate::jni::valid_jni_version(v)) {
            *rejection = Some(Rejection::Returned(v));
            JniLoad::Rejected
        } else {
            JniLoad::Interrupted
        };
        result?;
        Ok(module)
    }

    pub(super) fn start_image(&mut self, input: crate::elf::Input<'_>) -> Result<Module, Error> {
        self.require_idle_execution()?;
        input.load_dependencies(self)?;
        crate::elf::map(self, input)?;
        let module = self
            .modules
            .last()
            .cloned()
            .ok_or_else(|| Error::Elf("missing mapped image".into()))?;
        self.run_constructors(&module)?;
        Ok(module)
    }

    pub(super) fn on_load_address(&mut self, module: &Module) -> Result<u64, Error> {
        if self.startup.contains_key(&module.base) {
            self.run_constructors(module)?;
            return self.startup[&module.base].onload.ok_or(Error::NoOnLoad);
        }
        // Synthetic guest programs can be installed without a dynamic table.
        self.find_symbol("JNI_OnLoad")
            .filter(|&pc| pc >= module.base && pc - module.base < module.size)
            .ok_or(Error::NoOnLoad)
    }

    fn run_constructors(&mut self, module: &Module) -> Result<(), Error> {
        self.require_idle_execution()?;
        if self.current_tid != self.process_id && !crate::jni::is_attached(self) {
            return Err(Error::JniContext("unattached native library load".into()));
        }
        let image = self
            .startup
            .get_mut(&module.base)
            .ok_or_else(|| Error::Elf("missing initializer metadata".into()))?;
        match image.state {
            State::Complete => return Ok(()),
            State::Failed => {
                return Err(Error::Elf("previous library initialization failed".into()))
            }
            State::Running => return Err(Error::Elf("recursive constructor entry".into())),
            State::Pending => {}
        }
        let plan = image.plan.clone();
        image.state = State::Running;
        let result = if plan == Plan::default() {
            Ok(())
        } else {
            self.with_execution(BUDGET, |e, hooks| {
                if let Some(init) = plan.init {
                    e.call_constructor(hooks, init)?;
                }
                if let Some((start, count)) = plan.array {
                    for index in 0..count {
                        let address = e.read_u64(start + index as u64 * 8)?;
                        e.call_constructor(hooks, address)?;
                    }
                }
                Ok(())
            })
        };
        self.startup.get_mut(&module.base).unwrap().state = if result.is_ok() {
            State::Complete
        } else {
            State::Failed
        };
        result
    }

    /// Supply argv[0] for a standalone guest before any library constructors run.
    /// Main-process profiles already supply their verified package name.
    pub fn configure_process_name(&mut self, name: &str) -> Result<(), Error> {
        if self.arguments.is_some()
            || self.process_name.is_some()
            || name.is_empty()
            || name.contains('\0')
        {
            return Err(Error::DeviceProfile(
                "invalid or already configured process name".into(),
            ));
        }
        self.process_name = Some(name.to_owned());
        Ok(())
    }

    pub(crate) fn process_arguments(&mut self) -> Result<[u64; 3], Error> {
        if self.process_name.is_none() {
            return Err(Error::Scheduler(
                "process arguments are not published".into(),
            ));
        }
        self.constructor_arguments()
    }

    fn constructor_arguments(&mut self) -> Result<[u64; 3], Error> {
        if let Some(values) = self.arguments {
            return Ok(values);
        }
        // Standalone ELF fixtures without an application have an empty argv.
        let name = self.process_name.clone();
        let text = if let Some(name) = name.as_deref() {
            let addr = self.alloc_data(name.len() as u64 + 1, 1)?;
            self.write(addr, name.as_bytes())?;
            self.write(addr + name.len() as u64, &[0])?;
            addr
        } else {
            0
        };
        let argv = self.alloc_data(16, 8)?;
        self.write_u64(argv, text)?;
        self.write_u64(argv + 8, 0)?;
        let environ = self.data_import("environ")?;
        let values = [u64::from(name.is_some()), argv, self.read_u64(environ)?];
        if let Some(name) = name {
            self.argument_span = Some((text, name.len() + 1));
            self.thread_names
                .initialize_process(self.process_id, name.as_bytes());
        }
        self.arguments = Some(values);
        Ok(values)
    }

    fn call_constructor(&mut self, hooks: &execution::Hooks, pc: u64) -> Result<(), Error> {
        if pc == 0 || pc == u64::MAX {
            return Ok(());
        }
        if !self.startup.values().any(|image| image.executable(pc)) {
            return Err(Error::Elf(format!("invalid initializer address {pc:#x}")));
        }
        if std::env::var_os("DROIDVM_TRACE").is_some() {
            eprintln!("constructor {}", self.locate(pc));
        }
        let [count, argv, envp] = self.constructor_arguments()?;
        self.uc.reg_write(RegisterARM64::X0, count)?;
        self.uc.reg_write(RegisterARM64::X1, argv)?;
        self.uc.reg_write(RegisterARM64::X2, envp)?;
        self.execute_entry(hooks, pc, BUDGET)?;
        self.check_guest_return(BUDGET)
    }
}

#[cfg(test)]
mod argument_tests {
    use super::*;

    #[test]
    fn guest_process_arguments_are_stable_and_keep_the_full_name() {
        let mut e = Engine::new().unwrap();
        assert!(e.process_arguments().is_err());
        assert!(e.configure_process_name("").is_err());
        assert!(e.configure_process_name("a\0b").is_err());
        let name = "org.example.process:worker";
        e.configure_process_name(name).unwrap();
        assert!(e.configure_process_name("other").is_err());
        let [count, argv, envp] = e.process_arguments().unwrap();
        assert_eq!(count, 1);
        assert_eq!(e.read_u64(argv + 8).unwrap(), 0);
        assert_eq!(e.read_cstr(e.read_u64(argv).unwrap()).unwrap(), name);
        assert_eq!(
            e.thread_names.bytes(e.process_id),
            Some(&name.as_bytes()[name.len() - 15..])
        );
        assert_eq!(e.process_arguments().unwrap(), [count, argv, envp]);
    }
    #[test]
    fn standalone_elf_constructors_without_a_name_have_no_application_argument() {
        let mut e = Engine::new().unwrap();
        let [count, argv, _] = e.constructor_arguments().unwrap();
        assert_eq!(count, 0);
        assert_eq!(e.read_u64(argv).unwrap(), 0);
        assert!(e.configure_process_name("late").is_err());
        assert!(e.process_arguments().is_err());
    }
}
