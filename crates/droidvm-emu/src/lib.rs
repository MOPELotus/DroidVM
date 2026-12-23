//! `ARM64` emulation core: ELF loading, `JNIEnv` dispatch and `JNI_OnLoad`.
//!
//! The JNI/DEX layer and the runtime environment are still incomplete; passing
//! a subset of the tests does not mean the runtime is usable end to end.
/// Create a service for a guest `ContextImpl`. A successful null reference
/// is distinct from a failed constructor and is retried on the next lookup.
pub type ServiceFactory = fn(&mut Engine, u64) -> Result<u64, Error>;

#[derive(Clone)]
enum CachedService {
    Factory(ServiceFactory),
    NotFound(std::sync::Arc<str>),
}

use std::collections::HashMap;
use std::fmt::Write as _;
use std::path::Path;

use unicorn_engine::unicorn_const::{Arch, Mode, Prot};
use unicorn_engine::{RegisterARM64, Unicorn};

mod application_uid;
mod message_queue;
pub use message_queue::{QueueBuild, QueueMode};
mod atexit;
mod auxv;
pub mod broadcast;
mod clocks;
mod cond_deadline;
mod condvar;
mod cxx_guard;
mod date_century;
pub mod date_pattern;
pub mod elf;
mod execution;
mod extra_stacks;
mod files;
mod guest_env;
mod heap;
mod java;
mod java_properties;
pub mod regex;
pub mod service_start;
pub use java::{
    dex_static_field_accesses, ApplicationContextInputs, ApplicationDirectories,
    HostCallbackResult, IpcCacheFlags, NativeArgument, NativeReturn, RunningAppProcess,
    SqliteDebugFlags,
};
pub use java_properties::{JavaPropertyOperation, JavaPropertyPlan, JavaStartupInputs};
pub use properties::Inet6Interface;
pub use syscall::FilesystemStatistics;
mod dl;
pub mod jni;
mod libc_memory;
mod libc_rand;
mod libc_strtol;
mod locale;
mod multibyte;
mod once;
mod palette;
#[cfg(test)]
mod palette_tests;
mod properties;
mod pthread;
mod pthread_attr;
mod pthread_cleanup;
mod random;
mod scheduler;
mod signal_mask;
mod sqlite;
mod stack_guard;
mod startup;
mod stdio;
mod strings;
mod syscall;
mod thread_list;
mod thread_mapping;
mod thread_name;
mod threading;
mod tls;
mod tsd;

/// 模块基址从 1 GiB 起，每库留 16 MiB 窗口。
const MODULE_ARENA: u64 = 0x4000_0000;
const MODULE_WINDOW: u64 = 0x0100_0000;
/// 代码/数据分配区。
const CODE_ARENA: u64 = 0x5000_0000;
const DATA_ARENA: u64 = 0x6000_0000;
const ARENA_LIMIT: u64 = 0x1000_0000;
/// 栈与 TLS。
const STACK_TOP: u64 = 0x7f00_0000;
const STACK_SIZE: u64 = 0x10_0000;
const TLS_BASE: u64 = 0x7f10_0018; // TP is 24 bytes after the raw TCB start.
#[cfg(all(test, any(windows, target_os = "linux")))]
const TLS_SIZE: u64 = thread_mapping::STATIC_TLS_SIZE;
/// Structural reason for a failed JNI registration, without guest text or pointers.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RegistrationFailure {
    NullName,
    NullSignature,
    NullFunction,
    MissingDeclaration,
    NotNative,
}

fn registration_context(reason: Option<RegistrationFailure>) -> &'static str {
    match reason {
        None => "",
        Some(RegistrationFailure::NullName) => " (RegisterNatives: null method name)",
        Some(RegistrationFailure::NullSignature) => " (RegisterNatives: null signature)",
        Some(RegistrationFailure::NullFunction) => " (RegisterNatives: null function)",
        Some(RegistrationFailure::MissingDeclaration) => " (RegisterNatives: missing declaration)",
        Some(RegistrationFailure::NotNative) => " (RegisterNatives: method is not native)",
    }
}

/// 错误。
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Android device profile: {0}")]
    DeviceProfile(String),
    #[error("ELF: {0}")]
    Elf(String),
    #[error("clock accounting: {0}")]
    Clock(String),
    #[error("Java date environment unavailable: {0}")]
    JavaDateEnvironmentUnavailable(String),
    #[error("guest context scheduler: {0}")]
    Scheduler(String),
    #[error("no ready thread while waiting for pthread_once at {0:#x}")]
    OnceBlocked(u64),
    #[error("no ready thread while waiting for condition at {0:#x}")]
    CondBlocked(u64),
    #[error("no ready thread while waiting for thread exit at {0:#x}")]
    JoinBlocked(u64),
    #[error("no ready thread while sleeping for {0} ns")]
    SleepBlocked(i128),
    #[error("no ready thread while waiting for C++ guard at {0:#x}")]
    GuardBlocked(u64),
    #[error("guest thread blocked at mutex {0:#x}, no ready thread")]
    ThreadBlocked(u64),
    #[error("guest thread blocked on Java monitor {0:#x}, no ready thread")]
    MonitorBlocked(u64),
    #[error("no ready thread during Object.wait on {0:#x}")]
    ObjectWaitBlocked(u64),
    #[error("C++ guard operation unavailable: {0}")]
    CxxGuard(String),
    #[error("pthread_once operation unavailable: {0}")]
    PthreadOnce(String),
    #[error("guest allocation: {0}")]
    Allocation(String),
    #[error("IO: {0}")]
    Io(#[from] std::io::Error),
    #[error("Unicorn: {0}")]
    Unicorn(#[from] unicorn_engine::uc_error),
    #[error("加载的库没有 JNI_OnLoad")]
    NoOnLoad,
    #[error("JNI_OnLoad 返回 JNI_ERR")]
    OnLoadFailed,
    #[error("JNI_OnLoad 返回无效版本: {0:#x}")]
    InvalidJniVersion(u64),
    #[error("guest 终止: {0}")]
    GuestAbort(String),
    #[error("未实现导入: {0}")]
    UnsupportedImport(String),
    #[error("未实现 ARM64 syscall {number} ({location})")]
    UnsupportedSyscall { number: u64, location: String },
    #[error("guest filesystem statistics are not configured for {0}")]
    MissingFilesystemStatistics(String),
    #[error("Java class {class} initialization waits for guest thread {owner}")]
    JavaClassInitializationBlocked { class: String, owner: u32 },
    #[error("Java class initialization is not implemented: {0}")]
    JavaClassInitializationUnavailable(String),
    #[error("Java bytecode execution is not implemented: {class}->{method}{descriptor}")]
    JavaBytecodeExecutionUnavailable {
        class: String,
        method: String,
        descriptor: String,
    },
    #[error("invalid DEX bytecode in {class}->{method}{descriptor} at code unit {pc}: {reason}")]
    InvalidJavaBytecode {
        class: String,
        method: String,
        descriptor: String,
        pc: usize,
        reason: String,
    },
    #[error(
        "unsupported DEX opcode 0x{opcode:02x} in {class}->{method}{descriptor} at code unit {pc}"
    )]
    UnsupportedJavaBytecode {
        class: String,
        method: String,
        descriptor: String,
        pc: usize,
        opcode: u8,
    },
    #[error("DEX invocation linking/execution is not implemented at {caller} code unit {pc}: {class}->{method}{descriptor}")]
    JavaInvocationUnavailable {
        caller: String,
        pc: usize,
        class: String,
        method: String,
        descriptor: String,
    },
    #[error("Java linking is not implemented: {0}")]
    JavaLinkingUnavailable(String),
    /// Managed references at the unsupported native boundary. This diagnostic
    /// is converted to a guest `UnsatisfiedLinkError` before returning to DEX.
    #[error("Runtime.nativeLoad unavailable for {filename} in managed loader {loader:#x}")]
    JavaNativeLoadUnavailable {
        filename: String,
        loader: u64,
        caller: u64,
    },
    #[error("invalid or unsupported Java field operation: {0}")]
    InvalidJavaField(String),
    #[error("invalid or unsupported Java type resolution: {0}")]
    InvalidJavaType(String),
    #[error("uncaught Java exception (VM object {object:#x})")]
    UncaughtJavaException { object: u64 },
    #[error("uncaught Java exception: {summary} (VM object {object:#x}){trace}")]
    JavaExceptionReport {
        object: u64,
        summary: String,
        trace: String,
        #[source]
        source: Box<Error>,
    },
    #[error(
        "{source} (failed to unwind {failed} DEX monitor entries, first at {object:#x}: {cleanup})"
    )]
    DexMonitorCleanup {
        #[source]
        source: Box<Error>,
        failed: usize,
        object: u64,
        cleanup: Box<Error>,
    },
    #[error("{library} JNI_OnLoad left {class} pending{}", registration_context(*.registration))]
    LibraryOnLoadException {
        library: String,
        class: &'static str,
        registration: Option<RegistrationFailure>,
        #[source]
        source: Box<Error>,
    },
    #[error("invalid or unsupported Java array operation: {0}")]
    InvalidJavaArray(String),
    #[error("invalid or unsupported Java object operation: {0}")]
    InvalidJavaObject(String),
    #[error("invalid or unsupported JNI string operation: {0}")]
    InvalidJavaString(String),
    #[error("invalid JNI method lookup: {0}")]
    InvalidJavaMethod(String),
    #[error("Java field metadata unavailable: {class}->{name}:{descriptor} (static={is_static})")]
    JavaFieldUnavailable {
        class: String,
        name: String,
        descriptor: String,
        is_static: bool,
    },
    #[error("no registered native binding for {class}->{method}{descriptor} (static={is_static})")]
    NativeBindingUnavailable {
        class: String,
        method: String,
        descriptor: String,
        is_static: bool,
    },
    #[error("Java method metadata unavailable: {class}->{name}{descriptor} (static={is_static})")]
    JavaMethodUnavailable {
        class: String,
        name: String,
        descriptor: String,
        is_static: bool,
    },
    #[error("未实现 JNI 槽: {0}")]
    UnsupportedJni(u32),
    #[error("未实现 JavaVM 槽: {0}")]
    UnsupportedJvm(u32),
    #[error("JNI thread/environment identity: {0}")]
    JniContext(String),
    #[error("仿真失败: {source:?}, pc={pc:#x} ({location})")]
    Execution {
        source: unicorn_engine::uc_error,
        pc: u64,
        location: String,
    },
    #[error("仿真超限（{0} 条指令）")]
    Timeout(usize),
}

/// 已加载模块。
#[derive(Debug, Clone)]
pub struct Module {
    pub name: String,
    pub base: u64,
    pub size: u64,
}

/// 注册表条目。
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Native {
    pub class: String,
    pub method: String,
    pub site: String,
}

/// 注册表。
#[derive(Debug, Default)]
pub struct Registry(pub Vec<Native>);

impl Registry {
    /// 按 (类, 方法) 排序后的文本，便于逐条对照。
    #[must_use]
    pub fn text(&self) -> String {
        let mut items: Vec<_> = self.0.iter().collect();
        items.sort();
        let mut out = String::new();
        let mut class = "";
        for item in items {
            if item.class != class {
                let _ = writeln!(out, "CLASS {}", item.class);
                class = &item.class;
            }
            let _ = writeln!(out, "  NATIVE {} @ {}", item.method, item.site);
        }
        out
    }
}

/// 对象区分配器。
#[derive(Debug, Clone)]
pub struct ObjectMap {
    next: u64,
}

impl Default for ObjectMap {
    fn default() -> Self {
        Self {
            next: DATA_ARENA + ARENA_LIMIT / 2,
        }
    }
}

impl ObjectMap {
    fn alloc(&mut self, len: usize) -> Result<u64, Error> {
        let size = (len as u64)
            .checked_add(jni::OBJ_HEADER)
            .and_then(|size| size.checked_add(15))
            .map(|size| size & !15)
            .ok_or_else(|| Error::Allocation("object size overflow".into()))?;
        let (addr, end) = allocation_range(self.next, size, 16, 16, DATA_ARENA + ARENA_LIMIT)?;
        self.next = end;
        Ok(addr)
    }
}

/// 仿真实例。
pub struct Engine {
    uc: Unicorn<'static, ()>,
    modules: Vec<Module>,
    startup: HashMap<u64, startup::Image>,
    sqlite: Option<sqlite::Library>,
    process_name: Option<String>,
    argument_span: Option<(u64, usize)>,
    arguments: Option<[u64; 3]>,
    auxv: Option<auxv::Vector>,
    properties: properties::Store,
    java_property_plan: Option<std::sync::Arc<JavaPropertyPlan>>,
    main_log: java::MainLog,
    system_log: java::MainLog,
    exported: HashMap<String, u64>,
    /// Read-only guest proc data captured at open time.
    proc_snapshots: HashMap<Vec<u8>, Vec<u8>>,
    /// Guest paths the caller declared absent; a lookup answers ENOENT.
    absent_paths: Vec<Vec<u8>>,
    /// Element order per modeled `HashSet` instance.
    pub(crate) hash_set_elements: std::collections::HashMap<u64, Vec<u64>>,
    /// The pending `dlerror` text and whether `dlerror` still owes it.
    dl_error: Option<u64>,
    dl_error_pending: bool,
    linked_symbols: HashMap<String, u64>,
    dl_symbols: HashMap<u64, Vec<(String, u64, u64)>>,
    imports: HashMap<String, u64>,
    unsupported_imports: HashMap<u64, String>,
    host_imports: HashMap<u64, String>,
    libc_rand: libc_rand::Store,
    locale: locale::Store,
    multibyte: multibyte::Store,
    current_tid: u32,
    pthreads: pthread::Store,
    signal_masks: signal_mask::Store,
    thread_names: thread_name::Store,
    threads: thread_list::List,
    scheduler: scheduler::Ready,
    process_id: u32,
    choreographer_timing: Option<(f32, i32)>,
    rt_animations_enabled: Option<bool>,
    choreographer_properties: Option<(bool, bool, i32)>,
    database_trace_enabled: Option<bool>,
    activity_manager_trace_enabled: Option<bool>,
    app_trace_enabled: Option<bool>,
    build_debuggable: Option<bool>,
    application_uid: Option<u32>,
    application_gid: Option<u32>,
    service_cache_slots: Option<i32>,
    cached_service_indices: HashMap<Vec<u16>, i32>,
    cached_services: HashMap<i32, CachedService>,
    host_callbacks: HashMap<(String, String, String), java::HostCallbackResult>,
    host_instance_callbacks: HashMap<(String, String, String), java::HostCallbackResult>,
    filesystem_statistics: HashMap<String, syscall::FilesystemStatistics>,
    queue_tail_tracking: Option<bool>,
    queue_selection: Option<(QueueBuild, QueueMode)>,
    native_queues: message_queue::Queues,
    native_execution_active: bool,
    managed_native_loader: Option<u64>,
    guest_clock: Option<(std::time::Duration, std::time::Duration)>,
    process_start_monotonic: Option<std::time::Duration>,
    clock_resolution_ns: Option<(u32, u32)>,
    security: java::SecurityState,
    guest_fixed_timezone: Option<i32>,
    guest_named_timezone: Option<chrono_tz::Tz>,
    cpu_clock: clocks::CpuClock,
    destructors: atexit::Store,
    stdio: Option<stdio::Stdio>,
    java_methods: java::Methods,
    strings: strings::Store,
    java_instances: java::Instances,
    java_arrays: java::Arrays,
    classes: HashMap<String, u64>,
    next_code: u64,
    next_data: u64,
    code_mapped: u64,
    data_mapped: u64,
    objects: ObjectMap,
    done_stub: u64,
    jni_state: jni::Invocation,
    pub(crate) jvm: u64,
    pub registry: Registry,
    pub unknown_slots: Vec<u32>,
    tsd: tsd::Store,
    once: once::Store,
    initial_stack_guard: u64,
    heap: heap::Store,
    descriptors: droidvm_fs::Descriptors,
    mounts: droidvm_fs::Mounts,
    writable: Vec<droidvm_fs::Writable>,
    apk_library_roots: HashMap<Vec<u8>, std::sync::Weak<dyn droidvm_fs::FileSource>>,
    file_pages: HashMap<u64, syscall::FilePage>,
    alternate_stacks: HashMap<u32, (u64, u64)>,
}

impl std::fmt::Debug for Engine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Engine")
            .field("modules", &self.modules)
            .field("registry", &self.registry.0.len())
            .field("unknown_slots", &self.unknown_slots)
            .finish_non_exhaustive()
    }
}

impl Engine {
    /// 建实例并铺好栈/TLS/返回桩。
    #[allow(clippy::too_many_lines)] // Flat initialization keeps all VM state explicit.
    pub fn new() -> Result<Self, Error> {
        let mut uc = Unicorn::new(Arch::ARM64, Mode::LITTLE_ENDIAN)?;
        uc.mem_map(STACK_TOP - STACK_SIZE, STACK_SIZE, Prot::READ | Prot::WRITE)?;
        let mut engine = Engine {
            uc,
            modules: Vec::new(),
            startup: HashMap::new(),
            sqlite: None,
            process_name: None,
            argument_span: None,
            arguments: None,
            auxv: None,
            properties: properties::Store::default(),
            java_property_plan: None,
            main_log: java::MainLog::default(),
            system_log: java::MainLog::default(),
            exported: HashMap::new(),
            proc_snapshots: HashMap::new(),
            absent_paths: Vec::new(),
            hash_set_elements: std::collections::HashMap::new(),
            dl_error: None,
            dl_error_pending: false,
            linked_symbols: HashMap::new(),
            dl_symbols: HashMap::new(),
            imports: HashMap::new(),
            unsupported_imports: HashMap::new(),
            host_imports: HashMap::new(),
            libc_rand: libc_rand::Store::default(),
            locale: locale::Store::default(),
            multibyte: multibyte::Store::default(),
            current_tid: 1,
            pthreads: pthread::Store::default(),
            signal_masks: signal_mask::Store::default(),
            thread_names: thread_name::Store::default(),
            threads: thread_list::List::default(),
            scheduler: scheduler::Ready::default(),
            process_id: 1,
            choreographer_timing: None,
            rt_animations_enabled: None,
            choreographer_properties: None,
            database_trace_enabled: None,
            activity_manager_trace_enabled: None,
            app_trace_enabled: None,
            build_debuggable: None,
            application_uid: None,
            application_gid: None,
            service_cache_slots: None,
            cached_service_indices: HashMap::new(),
            cached_services: HashMap::new(),
            host_callbacks: HashMap::new(),
            host_instance_callbacks: HashMap::new(),
            filesystem_statistics: HashMap::new(),
            queue_tail_tracking: None,
            queue_selection: None,
            native_queues: message_queue::Queues::default(),
            native_execution_active: false,
            managed_native_loader: None,
            guest_clock: None,
            process_start_monotonic: None,
            clock_resolution_ns: None,
            security: java::SecurityState::default(),
            guest_fixed_timezone: None,
            guest_named_timezone: None,
            cpu_clock: clocks::CpuClock::default(),
            destructors: atexit::Store::default(),
            stdio: None,
            java_methods: java::Methods::default(),
            strings: strings::Store::default(),
            java_instances: java::Instances::default(),
            java_arrays: java::Arrays::default(),
            classes: HashMap::new(),
            next_code: CODE_ARENA,
            next_data: DATA_ARENA,
            code_mapped: CODE_ARENA,
            data_mapped: DATA_ARENA,
            objects: ObjectMap {
                next: DATA_ARENA + ARENA_LIMIT / 2,
            },
            done_stub: 0,
            jni_state: jni::Invocation::default(),
            jvm: 0,
            registry: Registry::default(),
            unknown_slots: Vec::new(),
            tsd: tsd::Store::default(),
            once: once::Store::default(),
            initial_stack_guard: 0,
            heap: heap::Store::default(),
            descriptors: droidvm_fs::Descriptors::default(),
            mounts: droidvm_fs::Mounts::default(),
            writable: Vec::new(),
            apk_library_roots: HashMap::new(),
            file_pages: HashMap::new(),
            alternate_stacks: HashMap::new(),
        };
        engine.uc.reg_write(RegisterARM64::SP, STACK_TOP)?;
        engine.uc.reg_write(RegisterARM64::TPIDR_EL0, TLS_BASE)?;
        tls::initialize_main_bootstrap(&mut engine)?;
        stack_guard::initialize_main(&mut engine)?;
        extra_stacks::initialize_main(&mut engine)?;
        engine.done_stub = engine.alloc_code(4, 4)?;
        engine.write_u32(engine.done_stub, 0xd65f_03c0)?; // ret：`emu_start` 的 until 目标
        Ok(engine)
    }

    /// 分配 guest 代码，按 `align` 对齐并保证已映射。
    pub fn alloc_code(&mut self, len: u64, align: u64) -> Result<u64, Error> {
        let (addr, end) =
            allocation_range(self.next_code, len, align, 4, CODE_ARENA + ARENA_LIMIT)?;
        self.map_arena(CODE_ARENA, end)?;
        self.next_code = end;
        Ok(addr)
    }

    /// 分配 guest 数据；数据区上半段留给 JNI 对象。
    pub fn alloc_data(&mut self, len: u64, align: u64) -> Result<u64, Error> {
        let (addr, end) =
            allocation_range(self.next_data, len, align, 8, DATA_ARENA + ARENA_LIMIT / 2)?;
        self.map_arena(DATA_ARENA, end)?;
        self.next_data = end;
        Ok(addr)
    }

    fn map_arena(&mut self, arena: u64, up_to: u64) -> Result<(), Error> {
        let end = if arena == CODE_ARENA {
            &mut self.code_mapped
        } else {
            &mut self.data_mapped
        };
        let need = align_up(up_to, PAGE);
        if need > *end {
            self.uc.mem_map(*end, need - *end, Prot::ALL)?;
            *end = need;
        }
        Ok(())
    }

    fn module_base(&self, span: u64) -> Result<u64, Error> {
        // Keep one guard page inside each slot; never map into the next module.
        if span == 0 || span > MODULE_WINDOW - PAGE {
            return Err(Error::Elf(format!("invalid module span: {span:#x}")));
        }
        let offset = (self.modules.len() as u64)
            .checked_mul(MODULE_WINDOW)
            .ok_or_else(|| Error::Elf("module arena overflow".into()))?;
        let base = MODULE_ARENA
            .checked_add(offset)
            .filter(|base| *base < CODE_ARENA)
            .ok_or_else(|| Error::Elf("module arena exhausted".into()))?;
        Ok(base)
    }
    /// 为模块预留基址。
    pub fn reserve_module(&mut self, span: u64) -> Result<u64, Error> {
        let base = self.module_base(span)?;
        let aligned = align_up(span, PAGE);
        self.uc.mem_map(base, aligned, Prot::ALL)?;
        Ok(base)
    }

    /// 模块加载完成后登记。
    pub fn push_module(&mut self, module: Module) -> Result<(), Error> {
        self.modules.push(module);
        Ok(())
    }

    /// 记录导出符号。
    pub fn export(&mut self, name: &str, addr: u64) {
        if !name.is_empty() {
            self.exported.insert(name.to_owned(), addr);
        }
    }

    pub(crate) fn publish_linked_symbol(&mut self, name: &str, addr: u64) {
        // Relocations use first-loaded global scope. JNI lookup on loaded
        // ELF images is local to the module, separate from the export view.
        self.linked_symbols.entry(name.into()).or_insert(addr);
        self.export(name, addr);
    }

    /// 导入数据符号；标准流与栈保护由对应后端提供，`environ` 指向零结尾数组。
    pub fn data_import(&mut self, name: &str) -> Result<u64, Error> {
        if name == "__stack_chk_guard" {
            return stack_guard::data(self);
        }
        if stdio::is_data(name) {
            return stdio::data(self, name);
        }
        let name = if name == "__environ" { "environ" } else { name };
        if let Some(addr) = self.imports.get(name) {
            return Ok(*addr);
        }
        let cell = self.alloc_data(16, 8)?;
        if name == "environ" {
            let empty = auxv::environment(self)?;
            self.write_u64(cell, empty)?;
        }
        self.imports.insert(name.to_owned(), cell);
        Ok(cell)
    }

    /// 导入符号桩；未知函数在实际调用时显式失败。
    pub fn import_stub(&mut self, name: &str) -> Result<u64, Error> {
        if let Some(addr) = self.imports.get(name) {
            return Ok(*addr);
        }
        if name == "pthread_create" {
            pthread::install(self)?;
        }
        let addr = self.build_import(name)?;
        self.imports.insert(name.to_owned(), addr);
        Ok(addr)
    }

    fn build_import(&mut self, name: &str) -> Result<u64, Error> {
        match name {
            name if matches!(
                name,
                "getauxval"
                    | "getenv"
                    | "sysconf"
                    | "get_nprocs_conf"
                    | "__system_property_get"
                    | palette::GET_PRIORITY
            ) || threading::supports(name)
                || clocks::supports(name)
                || libc_rand::supports(name)
                || libc_strtol::supports(name)
                || locale::supports(name)
                || multibyte::supports(name)
                || random::supports(name)
                || condvar::supports(name)
                || stdio::supports(name)
                || syscall::supports(name)
                || atexit::supports(name)
                || cxx_guard::supports(name)
                || heap::supports(name)
                || dl::supports(name)
                || libc_memory::supports(name)
                || files::supports(name)
                || tsd::supports(name)
                || signal_mask::supports(name)
                || thread_name::supports(name)
                || pthread_attr::supports(name)
                || pthread_cleanup::supports(name)
                || matches!(name, "pthread_exit" | "pthread_join" | "pthread_detach")
                || matches!(
                    name,
                    "pthread_self" | "pthread_gettid_np" | "pthread_create"
                ) =>
            {
                let addr = self.words_stub(&[0xd420_0000, 0xd65f_03c0])?;
                self.host_imports.insert(addr, name.to_owned());
                Ok(addr)
            }
            "abort"
            | "__stack_chk_fail"
            | "_ZSt9terminatev"
            | "__cxa_throw"
            | "__cxa_rethrow"
            | "__cxa_call_unexpected" => self.abort_stub(),
            "pthread_once" => once::build(self),
            // 未实现项必须在执行时显式失败，不能假装调用成功。
            _ => {
                let addr = self.words_stub(&[0xd420_0000])?;
                self.unsupported_imports.insert(addr, name.to_owned());
                Ok(addr)
            }
        }
    }

    fn abort_stub(&mut self) -> Result<u64, Error> {
        // noreturn：不得伪造栈展开或继续执行调用点之后的字节。
        self.words_stub(&[0xd420_0000]) // brk #0（执行器通常在桩入口先拦截）
    }

    fn words_stub(&mut self, words: &[u32]) -> Result<u64, Error> {
        let code = self.alloc_code(4 * words.len() as u64, 4)?;
        for (i, w) in words.iter().enumerate() {
            self.write_u32(code + 4 * i as u64, *w)?;
        }
        Ok(code)
    }

    /// 按 guest 页权限写内存；整段检查通过后才复制。
    pub fn write(&mut self, addr: u64, bytes: &[u8]) -> Result<(), Error> {
        if bytes.is_empty() {
            return Ok(());
        }
        libc_memory::access(self, addr, bytes.len() as u64, true)?;
        self.uc.mem_write(addr, bytes)?;
        Ok(())
    }

    /// 写 `u32`。
    pub fn write_u32(&mut self, addr: u64, value: u32) -> Result<(), Error> {
        self.write(addr, &value.to_le_bytes())
    }

    /// 写 `u64`。
    pub fn write_u64(&mut self, addr: u64, value: u64) -> Result<(), Error> {
        self.write(addr, &value.to_le_bytes())
    }

    /// 按 guest 页权限读内存；调试/加载器原始访问须显式使用底层 API。
    pub fn read(&self, addr: u64, len: usize) -> Result<Vec<u8>, Error> {
        if len == 0 {
            return Ok(Vec::new());
        }
        libc_memory::access(self, addr, len as u64, false)?;
        Ok(self.uc.mem_read_as_vec(addr, len)?)
    }

    /// 读 NUL 结尾字符串（上限 4 KiB）。
    pub fn read_cstr(&self, addr: u64) -> Result<String, Error> {
        let mut out = Vec::new();
        for i in 0..4096_u64 {
            let byte = self.read(addr + i, 1)?[0];
            if byte == 0 {
                break;
            }
            out.push(byte);
        }
        Ok(String::from_utf8_lossy(&out).into_owned())
    }

    /// 读寄存器 xN。
    pub fn reg(&self, n: u32) -> Result<u64, Error> {
        let reg = reg_x(n);
        Ok(self.uc.reg_read(reg)?)
    }

    /// 写寄存器 xN / 返回值。
    pub fn set_ret(&mut self, value: u64) -> Result<(), Error> {
        self.uc.reg_write(RegisterARM64::X0, value)?;
        Ok(())
    }

    /// 取第 `index` 个参数（x1 起）。
    pub fn arg(&self, index: u32) -> Result<u64, Error> {
        self.reg(index + 1)
    }

    /// 模块内含该地址的偏移。
    pub fn locate(&self, addr: u64) -> String {
        self.modules
            .iter()
            .find(|m| addr >= m.base && addr < m.base + m.size)
            .map_or_else(
                || format!("0x{addr:x}"),
                |m| format!("{}+0x{:x}", m.name, addr - m.base),
            )
    }

    /// 按名查找导出符号。
    pub fn find_symbol(&self, name: &str) -> Option<u64> {
        self.exported.get(name).copied()
    }

    /// The guest buffer `dlerror` hands out, allocated on first use.
    ///
    /// bionic keeps the text in thread-local storage, so the pointer stays
    /// valid until the next `dlerror` call.
    pub(crate) fn dl_error_buffer(&mut self) -> Result<u64, Error> {
        if let Some(buffer) = self.dl_error {
            return Ok(buffer);
        }
        let buffer = self.alloc_data(128, 8)?;
        self.dl_error = Some(buffer);
        Ok(buffer)
    }

    /// 读对象长度头。
    pub fn object_len(&self, obj: u64) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.read(obj, 8)?.try_into().unwrap()))
    }

    /// 新建对象（带长度头）。
    pub fn new_object(&mut self, len: usize) -> Result<u64, Error> {
        let mut pending = self.objects.clone();
        let addr = pending.alloc(len)?;
        self.map_arena(DATA_ARENA, pending.next)?;
        let mut header = [0_u8; jni::OBJ_HEADER as usize];
        header[..8].copy_from_slice(&(len as u64).to_le_bytes());
        self.write(addr, &header)?;
        // Bound host scratch space even when a large guest object is requested.
        let zeros = [0_u8; PAGE as usize];
        let mut offset = 0;
        while offset < len {
            let size = (len - offset).min(zeros.len());
            self.write(addr + jni::OBJ_HEADER + offset as u64, &zeros[..size])?;
            offset += size;
        }
        self.objects = pending;
        Ok(addr)
    }

    /// 类对象：名字存在对象体里。
    pub fn intern_class(&mut self, name: &str) -> Result<u64, Error> {
        if let Some(addr) = self.classes.get(name) {
            return Ok(*addr);
        }
        let addr = self.new_object(name.len() + 1)?;
        self.write(addr + jni::OBJ_HEADER, name.as_bytes())?;
        self.classes.insert(name.to_owned(), addr);
        Ok(addr)
    }

    /// 类对象的名字。
    pub fn class_name(&self, class: u64) -> Result<String, Error> {
        let mirror = jni::resolve_reference(self, class)?;
        java::mirror_name(self, mirror)
            .map(str::to_owned)
            .ok_or_else(|| Error::InvalidJavaObject("not a class mirror".into()))
    }

    /// 从 Rust 文本创建 Java UTF-16 字符串，不进行常量驻留。
    pub fn new_string(&mut self, value: &str) -> Result<u64, Error> {
        self.new_utf16_string(&value.encode_utf16().collect::<Vec<_>>())
    }

    /// 创建可保留未配对代理单元的 Java 字符串。
    pub fn new_utf16_string(&mut self, value: &[u16]) -> Result<u64, Error> {
        strings::create(self, value)
    }

    /// 按精确 UTF-16 内容驻留字符串常量；不会隐式执行 String 类初始化。
    pub fn intern_utf16_string(&mut self, value: &[u16]) -> Result<u64, Error> {
        strings::intern_units(self, value)
    }

    /// 返回已有字符串的规范引用，供后续 String.intern 执行后端使用。
    pub fn intern_string_object(&mut self, object: u64) -> Result<u64, Error> {
        strings::intern_object(self, object)
    }

    /// JNI 字符串槽派发。
    pub fn string_slot(&mut self, slot: u32) -> Result<(), Error> {
        strings::call(self, slot)
    }

    /// `RegisterNatives(env, clazz, methods, count)`。
    pub fn register_natives(&mut self) -> Result<(), Error> {
        java::registration::register(self)
    }

    /// Snapshot the active declarations and check each `AArch64` entry against
    /// the final executable ELF file ranges and current guest page permissions.
    pub fn bound_natives(&self) -> Result<Registry, Error> {
        java::registration::verified_bindings(self)
    }

    /// Every live native binding as (class, name, descriptor, `is_static`).
    pub fn bound_native_declarations(&self) -> Vec<(String, String, String, bool)> {
        java::registration::binding_keys(self)
    }

    /// 读 `u64`。
    pub fn read_u64(&self, addr: u64) -> Result<u64, Error> {
        Ok(u64::from_le_bytes(self.read(addr, 8)?.try_into().unwrap()))
    }

    /// 直接执行一次 `JNI_OnLoad`，不复用或更新高层加载结果。
    pub fn run_onload(&mut self, module: &Module) -> Result<(), Error> {
        self.run_onload_with_budget(module, 20_000_000)
    }

    fn fatal_imports(&self) -> HashMap<u64, String> {
        self.imports
            .iter()
            .filter(|(name, _)| {
                matches!(
                    name.as_str(),
                    "abort"
                        | "__stack_chk_fail"
                        | "_ZSt9terminatev"
                        | "__cxa_throw"
                        | "__cxa_rethrow"
                        | "__cxa_call_unexpected"
                )
            })
            .map(|(name, addr)| (*addr, name.clone()))
            .collect()
    }

    fn run_onload_with_budget(&mut self, module: &Module, budget: usize) -> Result<(), Error> {
        self.invoke_onload(module, budget, &mut None)
    }

    fn invoke_onload(
        &mut self,
        module: &Module,
        budget: usize,
        returned: &mut Option<u32>,
    ) -> Result<(), Error> {
        if self.current_tid != self.process_id && !jni::is_attached(self) {
            return Err(Error::JniContext(
                "unattached native thread cannot enter managed JNI_OnLoad".into(),
            ));
        }
        self.require_idle_execution()?;
        let onload = self.on_load_address(module)?;
        self.with_execution(budget, |e, execution| {
            e.uc.reg_write(RegisterARM64::X0, e.jvm)?;
            e.uc.reg_write(RegisterARM64::X1, 0)?;
            e.execute_entry(execution, onload, budget)?;
            e.check_onload_return(budget, returned)
        })
    }

    // Guest callbacks run while this engine owns the Unicorn hooks and
    // register context. Fail before a nested load mutates mappings or the
    // constructor cache. CPU accounting is platform-specific, so it cannot
    // be the reentry guard.
    fn require_idle_execution(&self) -> Result<(), Error> {
        if self.native_execution_active {
            return Err(Error::JniContext(
                "nested native execution unavailable".into(),
            ));
        }
        Ok(())
    }

    fn with_execution(
        &mut self,
        budget: usize,
        run: impl FnOnce(&mut Self, &execution::Hooks) -> Result<(), Error>,
    ) -> Result<(), Error> {
        self.require_idle_execution()?;
        let (_, mut hooks) = jni::install_jvm(self)?;
        let (_, env_hooks) = jni::install_env(self)?;
        hooks.extend(env_hooks);
        self.cpu_clock.begin(self.current_tid)?;
        self.native_execution_active = true;
        let result: Result<(), Error> = (|| {
            let execution = execution::Hooks::install(self, hooks.into_iter().collect(), budget)?;
            let result = jni::native_frame(self, |engine| run(engine, &execution));
            let cleanup = execution.remove(self);
            result?;
            cleanup?;
            Ok(())
        })();
        self.native_execution_active = false;
        let finish = self.cpu_clock.finish();
        result?;
        finish
    }

    fn dispatch_host_import(&mut self, name: &str) -> Result<(), Error> {
        if name == "getauxval" {
            auxv::get(self)
        } else if name == "getenv" {
            guest_env::getenv(self)
        } else if name == palette::GET_PRIORITY {
            palette::get_priority(self)
        } else if matches!(name, "sysconf" | "get_nprocs_conf") {
            // Android 16 bionic bits/sysconf.h, _SC_NPROCESSORS_CONF.
            if name == "sysconf" && self.reg(0)? as u32 != 0x60 {
                return Err(Error::UnsupportedImport(format!(
                    "sysconf({:#x})",
                    self.reg(0)? as u32
                )));
            }
            self.set_ret(self.properties.configured_processors()?.into())
        } else if name == "__system_property_get" {
            properties::get(self)
        } else if once::handles(name) {
            once::call(self, name)
        } else if signal_mask::supports(name) {
            signal_mask::call(self, name)
        } else if thread_name::supports(name) {
            thread_name::call(self, name)
        } else if name == "pthread_join" {
            pthread::lifecycle::join(self)
        } else if name == "pthread_detach" {
            pthread::lifecycle::detach(self)
        } else if name == "pthread_create" {
            pthread::create(self)
        } else if name == "pthread_gettid_np" {
            thread_list::gettid(self)
        } else if name == "pthread_self" {
            let pointer = tls::current_thread(self)?;
            self.set_ret(pointer)
        } else if pthread_attr::supports(name) {
            pthread_attr::call(self, name)
        } else if tsd::supports(name) {
            tsd::call(self, name)
        } else if files::supports(name) {
            files::call(self, name)
        } else if dl::supports(name) {
            dl::call(self, name)
        } else if libc_memory::supports(name) {
            libc_memory::call(self, name)
        } else if libc_strtol::supports(name) {
            libc_strtol::call(self, name)
        } else if heap::supports(name) {
            heap::call(self, name)
        } else if cxx_guard::supports(name) {
            cxx_guard::call(self, name)
        } else if atexit::supports(name) {
            atexit::call(self, name)
        } else if clocks::supports(name) {
            clocks::call(self, name)
        } else if syscall::supports(name) {
            syscall::call(self, name)
        } else if stdio::supports(name) {
            stdio::call(self, name)
        } else if condvar::supports(name) {
            condvar::call(self, name)
        } else if multibyte::supports(name) {
            multibyte::call(self, name)
        } else if locale::supports(name) {
            locale::call(self, name)
        } else if libc_rand::supports(name) {
            libc_rand::call(self, name)
        } else if random::supports(name) {
            random::call(self, name)
        } else {
            threading::call(self, name)
        }
    }

    fn resume_host(
        &mut self,
        gate: &scheduler::ResumeGate,
        address: u64,
        name: &str,
    ) -> Result<u64, Error> {
        use scheduler::Wait;
        if name == "pthread_exit" {
            return pthread::lifecycle::exit(self, gate, false);
        }
        if pthread_cleanup::supports(name) {
            if let Some((routine, arg)) = pthread_cleanup::call(self, name)? {
                self.set_ret(arg)?;
                return Ok(routine);
            }
            return Ok(address + 4);
        }
        let wait = match self.dispatch_host_import(name) {
            Ok(()) => return Ok(address + 4),
            Err(Error::ThreadBlocked(p)) => Wait::Mutex(p),
            Err(Error::CondBlocked(p)) => Wait::Cond(p),
            Err(Error::OnceBlocked(p)) => Wait::Once(p),
            Err(Error::GuardBlocked(p)) => Wait::Guard(p),
            Err(Error::JoinBlocked(p)) => Wait::Join(p),
            Err(Error::SleepBlocked(nanos)) => Wait::Sleep(nanos),
            Err(err) => return Err(err),
        };
        gate.park(self, wait, address)
    }
    fn execute_entry(
        &mut self,
        execution: &execution::Hooks,
        mut pc: u64,
        budget: usize,
    ) -> Result<(), Error> {
        use execution::Stop;
        let owner = self.current_tid;
        self.uc.reg_write(RegisterARM64::X30, self.done_stub)?;
        loop {
            execution.set_ready(self.scheduler.has_ready() || self.scheduler.has_timers());
            if let Err(source) = self.uc.emu_start(pc, self.done_stub, 0, 0) {
                let pc = self.uc.reg_read(RegisterARM64::PC)?;
                return Err(Error::Execution {
                    source,
                    pc,
                    location: self.locate(pc),
                });
            }
            match execution.take() {
                Some(Stop::Interrupt(number)) => {
                    pc = syscall::interrupt(self, number, &execution.gate)?;
                }
                Some(Stop::Slot(address, slot)) => {
                    if std::env::var_os("DROIDVM_TRACE").is_some() {
                        eprintln!("jni slot {slot:#x}");
                    }
                    if slot >= jni::JVM_BIAS {
                        let method = slot - jni::JVM_BIAS;
                        match jni::jvm_call(self, method) {
                            Err(Error::MonitorBlocked(lock)) if matches!(method, 4 | 5 | 7) => {
                                pc = execution.gate.park(
                                    self,
                                    scheduler::Wait::Monitor(lock),
                                    address,
                                )?;
                                continue;
                            }
                            result => result?,
                        }
                    } else {
                        match jni::guest_call(self, slot) {
                            Err(Error::ObjectWaitBlocked(object)) if matches!(slot, 61..=63) => {
                                pc = java::monitor::object::park(
                                    self,
                                    &execution.gate,
                                    object,
                                    address,
                                )?;
                                continue;
                            }
                            Err(Error::MonitorBlocked(object)) if matches!(slot, 217 | 61..=63) => {
                                pc = java::monitor::join::park_entry(
                                    self,
                                    &execution.gate,
                                    object,
                                    address,
                                )?;
                                continue;
                            }
                            result => result?,
                        }
                    }
                    // 跳过 movz 槽标记，从 ret 恢复；每个调用仅派发一次。
                    pc = address + 4;
                }
                Some(Stop::CleanupReturn) => {
                    pc = pthread::lifecycle::exit(self, &execution.gate, true)?;
                }
                Some(Stop::Host(address, name)) => {
                    pc = self.resume_host(&execution.gate, address, &name)?;
                }
                Some(Stop::Abort(name)) => return Err(Error::GuestAbort(name)),
                Some(Stop::Import(name)) => return Err(Error::UnsupportedImport(name)),
                Some(Stop::Budget) => return Err(Error::Timeout(budget)),
                Some(Stop::Quantum) => {
                    pc = execution.gate.rotate(self)?;
                }
                Some(Stop::Start) => pc = pthread::start(self)?,
                Some(Stop::Resume(target)) => pc = target,
                None if self.current_tid != owner => {
                    return Err(Error::Scheduler(
                        "native entry returned on another thread".into(),
                    ))
                }
                None => return Ok(()),
            }
        }
    }

    fn check_guest_return(&self, budget: usize) -> Result<(), Error> {
        if self.uc.reg_read(RegisterARM64::PC)? != self.done_stub {
            return Err(Error::Timeout(budget));
        }
        if let Some(object) = jni::pending(self) {
            return Err(Error::UncaughtJavaException { object });
        }
        Ok(())
    }

    fn check_onload_return(&self, budget: usize, returned: &mut Option<u32>) -> Result<(), Error> {
        let status = self.check_guest_return(budget);
        if !matches!(status, Ok(()) | Err(Error::UncaughtJavaException { .. })) {
            return status;
        }
        // ART java_vm_ext.cc:1133-1146 calls an int-returning JNI_OnLoad.
        // AArch64 only defines W0 here, even if the callee last wrote X0.
        let version = self.reg(0)? as u32;
        *returned = Some(version);
        status?;
        if version == u32::MAX {
            return Err(Error::OnLoadFailed);
        }
        if !jni::valid_jni_version(version) {
            return Err(Error::InvalidJniVersion(u64::from(version)));
        }
        Ok(())
    }

    /// Load the named libraries from a directory and run every `JNI_OnLoad`.
    pub fn capture(lib_dir: &Path, libraries: &[&str]) -> Result<Registry, Error> {
        Self::capture_engine(Engine::new()?, lib_dir, libraries)
    }

    /// 验证声明证据所绑定的 APK/DEX 后加载 Java 方法元数据。
    pub fn load_java_contract(&mut self, contract: &Path, apk: &Path) -> Result<(), Error> {
        java::load_contract(self, contract, apk)
    }

    /// 使用显式 Java 声明资料执行注册采集；不代表方法体已实现。
    pub fn capture_with_java(
        lib_dir: &Path,
        contract: &Path,
        apk: &Path,
        libraries: &[&str],
    ) -> Result<Registry, Error> {
        let mut engine = Engine::new()?;
        engine.load_java_contract(contract, apk)?;
        Self::capture_engine(engine, lib_dir, libraries)
    }

    /// Load an APK and its hash-bound device profile, preserving initialized
    /// native and Java state for subsequent operations on this engine.
    pub fn initialize_profile(
        lib_dir: &Path,
        contract: &Path,
        apk: &Path,
        device: &Path,
        libraries: &[&str],
    ) -> Result<Self, Error> {
        let mut engine = Self::from_profile(contract, apk, device)?;
        engine.initialize_libraries(lib_dir, libraries)?;
        Ok(engine)
    }

    /// Bind the verified APK and device before loading any guest libraries.
    /// This leaves the library lifecycle under the caller's control.
    pub fn from_profile(contract: &Path, apk: &Path, device: &Path) -> Result<Self, Error> {
        let mut engine = Self::new()?;
        engine.load_java_contract(contract, apk)?;
        let digest = engine
            .java_methods
            .source_apk
            .as_deref()
            .ok_or_else(|| Error::DeviceProfile("missing verified APK digest".into()))?;
        let (properties, app_prefix) =
            properties::Store::verified(&contract.with_file_name("profile.json"), device, digest)?;
        engine.properties = properties;
        let package = app_prefix.trim_end_matches('/').replace('/', ".");
        engine.java_methods.bind_application(app_prefix)?;
        engine.configure_process_name(&package)?;
        jni::start_main(&mut engine)?;
        Ok(engine)
    }

    /// Bind the guest Java startup properties, then `java/io/File` and
    /// `java/lang/System` become initializable.
    ///
    /// Android 16 `System.java` reads these from the guest process and its ART
    /// options; AOSP does not supply device values. They stay explicit so a
    /// caller cannot inherit host environment variables.
    pub fn bind_java_startup(&mut self, inputs: &JavaStartupInputs) -> Result<(), Error> {
        let plan = JavaPropertyPlan::from_inputs(inputs)?;
        self.configure_java_properties(plan)
    }

    /// Inspect the current thread's pending exception type without clearing
    /// it or disclosing the guest message.
    pub fn pending_exception_class(&self) -> Option<&str> {
        java::pending_exception_class(self)
    }

    /// Only the current thread's still-pending registration failure, if any.
    pub fn pending_registration_failure(&self) -> Option<RegistrationFailure> {
        jni::registration_failure(self)
    }

    fn capture_engine(
        mut engine: Self,
        lib_dir: &Path,
        libraries: &[&str],
    ) -> Result<Registry, Error> {
        engine.initialize_libraries(lib_dir, libraries)?;
        Ok(engine.registry)
    }

    /// Load the C++ runtime preload, then each named library in order, and
    /// run every `JNI_OnLoad`.
    ///
    /// Every input is read once and compared against the verified APK before
    /// any constructor runs, so a library is never reopened after its check.
    /// `start_image` also resolves the preload's APK-backed NDK dependency.
    fn initialize_libraries(&mut self, lib_dir: &Path, libraries: &[&str]) -> Result<(), Error> {
        const RUNTIME: &str = "libc++_shared.so";
        let read = |name: &str| -> Result<Vec<u8>, Error> {
            use std::io::Read;
            const MAX_LIBRARY: u64 = 128 * 1024 * 1024;
            let file = std::fs::File::open(lib_dir.join(name))?;
            let mut bytes = Vec::new();
            file.take(MAX_LIBRARY + 1).read_to_end(&mut bytes)?;
            if bytes.len() as u64 > MAX_LIBRARY {
                return Err(Error::Allocation(
                    "runtime library exceeds byte limit".into(),
                ));
            }
            Ok(bytes)
        };
        let names: Vec<&str> = libraries
            .iter()
            .copied()
            .filter(|name| *name != RUNTIME)
            .collect();
        // Check the entire list before joining any caller-supplied name to
        // the directory, including when the preload is absent.
        if self.java_methods.source_apk.is_some() {
            for name in &names {
                elf::validate_library_name(name)?;
            }
        }
        // Read and verify every input before any constructor runs, so no file
        // is reopened after its comparison. The buffers must outlive the
        // borrowed `elf::Input` values, hence the two explicit phases.
        let preload = read(RUNTIME)?;
        let contents: Vec<Vec<u8>> = names
            .iter()
            .map(|name| read(name))
            .collect::<Result<_, _>>()?;
        let mut loaded = Vec::with_capacity(names.len());
        for (name, bytes) in names.iter().zip(&contents) {
            loaded.push(elf::Input::new(self, name, bytes)?);
        }
        let runtime = elf::Input::new(self, RUNTIME, &preload)?;
        self.start_once(runtime)?;
        for (name, input) in names.into_iter().zip(loaded) {
            self.load_jni_input(input, true)
                .map_err(|error| self.onload_context(name, error))?;
        }
        Ok(())
    }

    // The aggregate loader drops its engine on failure. Preserve the known
    // exception kind before that happens, without exporting guest messages,
    // application class names, or unrelated pending exceptions.
    fn onload_context(&self, library: &str, error: Error) -> Error {
        let Error::UncaughtJavaException { object } = &error else {
            return error;
        };
        if jni::pending(self) != Some(*object) {
            return error;
        }
        let class = match self.pending_exception_class() {
            Some("java/lang/NoSuchMethodError") => "java/lang/NoSuchMethodError",
            Some("java/lang/NoSuchFieldError") => "java/lang/NoSuchFieldError",
            Some("java/lang/ClassNotFoundException") => "java/lang/ClassNotFoundException",
            Some("java/lang/StringIndexOutOfBoundsException") => {
                "java/lang/StringIndexOutOfBoundsException"
            }
            Some("java/lang/ArrayIndexOutOfBoundsException") => {
                "java/lang/ArrayIndexOutOfBoundsException"
            }
            Some("java/lang/ArithmeticException") => "java/lang/ArithmeticException",
            Some("java/lang/NullPointerException") => "java/lang/NullPointerException",
            Some("java/lang/IllegalArgumentException") => "java/lang/IllegalArgumentException",
            Some("java/lang/IllegalThreadStateException") => {
                "java/lang/IllegalThreadStateException"
            }
            Some("java/lang/IllegalMonitorStateException") => {
                "java/lang/IllegalMonitorStateException"
            }
            Some("java/lang/InterruptedException") => "java/lang/InterruptedException",
            Some("java/lang/ArrayStoreException") => "java/lang/ArrayStoreException",
            _ => "unknown Java exception",
        };
        Error::LibraryOnLoadException {
            library: library.to_owned(),
            class,
            registration: self.pending_registration_failure(),
            source: Box::new(error),
        }
    }
}

const PAGE: u64 = 0x1000;

fn allocation_range(
    cursor: u64,
    len: u64,
    align: u64,
    minimum_align: u64,
    limit: u64,
) -> Result<(u64, u64), Error> {
    if len == 0 || !align.is_power_of_two() {
        return Err(Error::Allocation("invalid size or alignment".into()));
    }
    let align = align.max(minimum_align);
    let addr = cursor
        .checked_add(align - 1)
        .map(|value| value & !(align - 1))
        .ok_or_else(|| Error::Allocation("alignment overflow".into()))?;
    let end = addr
        .checked_add(len)
        .filter(|end| *end <= limit)
        .ok_or_else(|| Error::Allocation("arena exhausted".into()))?;
    Ok((addr, end))
}

fn align_up(value: u64, align: u64) -> u64 {
    (value + align - 1) & !(align - 1)
}

fn reg_x(n: u32) -> RegisterARM64 {
    const X: [RegisterARM64; 31] = [
        RegisterARM64::X0,
        RegisterARM64::X1,
        RegisterARM64::X2,
        RegisterARM64::X3,
        RegisterARM64::X4,
        RegisterARM64::X5,
        RegisterARM64::X6,
        RegisterARM64::X7,
        RegisterARM64::X8,
        RegisterARM64::X9,
        RegisterARM64::X10,
        RegisterARM64::X11,
        RegisterARM64::X12,
        RegisterARM64::X13,
        RegisterARM64::X14,
        RegisterARM64::X15,
        RegisterARM64::X16,
        RegisterARM64::X17,
        RegisterARM64::X18,
        RegisterARM64::X19,
        RegisterARM64::X20,
        RegisterARM64::X21,
        RegisterARM64::X22,
        RegisterARM64::X23,
        RegisterARM64::X24,
        RegisterARM64::X25,
        RegisterARM64::X26,
        RegisterARM64::X27,
        RegisterARM64::X28,
        RegisterARM64::X29,
        RegisterARM64::X30,
    ];
    X[n as usize]
}

/// crate 版本。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod execution_tests {
    use super::*;

    #[test]
    fn guest_memory_entry_points_enforce_permissions_before_copying_and_scalars_do_not_bypass_them()
    {
        use unicorn_engine::uc_error;
        let mut e = Engine::new().unwrap();
        let base = 0x7900_0000;
        for (offset, prot) in [
            (0, Prot::READ | Prot::WRITE),
            (PAGE, Prot::READ),
            (2 * PAGE, Prot::NONE),
            (3 * PAGE, Prot::WRITE),
        ] {
            e.uc.mem_map(base + offset, PAGE, prot).unwrap();
        }
        // Raw setup/inspection is deliberately separate from the guest access being tested.
        e.uc.mem_write(base + PAGE, b"read-only\0").unwrap();
        assert_eq!(e.read_cstr(base + PAGE).unwrap(), "read-only");
        assert!(matches!(
            e.write_u32(base + PAGE, 3),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert!(matches!(
            e.read_u64(base + 2 * PAGE),
            Err(Error::Unicorn(uc_error::READ_PROT))
        ));
        e.write(base + 3 * PAGE, b"write-only\0").unwrap();
        assert!(matches!(
            e.read_cstr(base + 3 * PAGE),
            Err(Error::Unicorn(uc_error::READ_PROT))
        ));
        e.write(base + PAGE - 8, &[0xa5; 8]).unwrap();
        assert!(matches!(
            e.write(base + PAGE - 8, &[0x5b; 16]),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(e.read(base + PAGE - 8, 8).unwrap(), [0xa5; 8]);
        assert_eq!(e.read_cstr(base + PAGE).unwrap(), "read-only");
        assert!(matches!(
            e.read_u64(u64::MAX - 3),
            Err(Error::Allocation(_))
        ));
        assert!(matches!(
            e.write_u64(u64::MAX - 3, 0),
            Err(Error::Allocation(_))
        ));
        e.write(u64::MAX, &[]).unwrap();
        assert_eq!(e.read(u64::MAX, 0).unwrap(), Vec::<u8>::new());
    }

    fn program(engine: &mut Engine, words: &[u32]) -> Module {
        let base = engine.words_stub(words).unwrap();
        engine.export("JNI_OnLoad", base);
        Module {
            name: "test.so".into(),
            base,
            size: words.len() as u64 * 4,
        }
    }

    // 获取 JNIEnv，并把原始 LR 保存在栈上。
    const GET_ENV: [u32; 10] = [
        0xa9be_7bfd, // stp x29,x30,[sp,#-32]!
        0x9100_03fd, // mov x29,sp
        0xf940_0008, // ldr x8,[x0]
        0xf940_1908, // ldr x8,[x8,#48]
        0x9100_43e1, // add x1,sp,#16
        0x5280_00c2, // mov w2,#6
        0x72a0_0022, // movk w2,#1,lsl #16 (JNI_VERSION_1_6)
        0xd63f_0100, // blr x8
        0xf940_0be0, // ldr x0,[sp,#16]
        0xf940_0008, // ldr x8,[x0]
    ];

    #[test]
    fn registers_exactly_once_and_removes_hooks() {
        let mut engine = Engine::new().unwrap();
        crate::java::registration::install_test_class(&mut engine);
        let class = engine.intern_class("test/Native").unwrap();
        let name = engine.alloc_data(8, 8).unwrap();
        engine.write(name, b"test\0").unwrap();
        let sig = engine.alloc_data(8, 8).unwrap();
        engine.write(sig, b"()V\0").unwrap();
        let methods = engine.alloc_data(24, 8).unwrap();
        engine.write_u64(methods, name).unwrap();
        engine.write_u64(methods + 8, sig).unwrap();
        engine.write_u64(methods + 16, 0x1234).unwrap();
        engine.uc.reg_write(RegisterARM64::X19, class).unwrap();
        engine.uc.reg_write(RegisterARM64::X20, methods).unwrap();
        let mut words = GET_ENV.to_vec();
        words.extend([
            0xf943_5d08, // ldr x8,[x8,#1720] (RegisterNatives, slot 215)
            0xaa13_03e1, // mov x1,x19
            0xaa14_03e2, // mov x2,x20
            0xd280_0023, // mov x3,#1
            0xd63f_0100, // blr x8
            0xd280_00c0, // mov x0,#6
            0xf2a0_0020, // movk x0,#1,lsl #16
            0xa8c2_7bfd, // ldp x29,x30,[sp],#32
            0xd65f_03c0,
        ]);
        let module = program(&mut engine, &words);
        for expected in 1..=2 {
            engine.run_onload(&module).unwrap();
            assert_eq!(engine.registry.0.len(), expected);
            assert_eq!(engine.registry.0[0].class, "test.Native");
            assert_eq!(engine.registry.0[0].method, "test()V");
        }
    }

    #[test]
    fn dispatch_memory_error_is_propagated() {
        let mut engine = Engine::new().unwrap();
        let mut words = GET_ENV.to_vec();
        words.extend([
            0xf940_1908, // ldr x8,[x8,#48] (FindClass)
            0xd280_0021, // mov x1,#1 (unmapped)
            0xd63f_0100,
            0xa8c2_7bfd,
            0xd65f_03c0,
        ]);
        let module = program(&mut engine, &words);
        assert!(matches!(engine.run_onload(&module), Err(Error::Unicorn(_))));
    }

    #[test]
    fn onload_reads_a_jint_and_uses_the_art_version_set() {
        let mut e = Engine::new().unwrap();
        for minor in [1_u32, 2, 3, 4, 6, 8] {
            let module = program(
                &mut e,
                &[
                    0xd280_0000 | (minor << 5), // movz x0, #minor
                    0xf2a0_0020,                // movk x0, #1, lsl #16
                    0xf2c0_0020,                // movk x0, #1, lsl #32
                    0xd65f_03c0,
                ],
            );
            let result = e.run_onload(&module);
            if matches!(minor, 2 | 4 | 6) {
                result.unwrap();
            } else {
                assert!(matches!(result, Err(Error::InvalidJniVersion(v))
                    if v == 0x0001_0000 + u64::from(minor)));
            }
        }
    }

    #[test]
    fn onload_distinguishes_jni_err_from_an_unknown_version() {
        let mut e = Engine::new().unwrap();
        for movn in [0x1280_0000, 0x9280_0000] {
            // movn w0/x0, #0
            let module = program(&mut e, &[movn, 0xd65f_03c0]);
            assert!(matches!(e.run_onload(&module), Err(Error::OnLoadFailed)));
        }
    }

    #[test]
    fn rejects_exceptions_invalid_returns_and_budget_exhaustion() {
        let mut engine = Engine::new().unwrap();
        let module = program(&mut engine, &[0xd420_0000]);
        assert!(matches!(
            engine.run_onload(&module),
            Err(Error::Execution { .. })
        ));
        let module = program(&mut engine, &[0xd280_0020, 0xd65f_03c0]);
        assert!(matches!(
            engine.run_onload(&module),
            Err(Error::InvalidJniVersion(1))
        ));
        let module = program(&mut engine, &[0x1400_0000]);
        assert!(matches!(
            engine.run_onload_with_budget(&module, 32),
            Err(Error::Timeout(32))
        ));
        // 超限后可复用实例，旧预算钩子必须已被移除。
        let module = program(&mut engine, &[0xd280_00c0, 0xf2a0_0020, 0xd65f_03c0]);
        engine.run_onload(&module).unwrap();
    }

    #[test]
    fn get_java_vm_writes_vm_pointer_not_environment() {
        let mut engine = Engine::new().unwrap();
        let (vm, _) = jni::install_jvm(&mut engine).unwrap();
        let (env, _) = jni::install_env(&mut engine).unwrap();
        engine.jvm = vm;
        let out = engine.alloc_data(8, 8).unwrap();
        engine.uc.reg_write(RegisterARM64::X1, out).unwrap();
        jni::call(&mut engine, 219).unwrap();
        assert_eq!(engine.read_u64(out).unwrap(), vm);
        assert_ne!(vm, env);
        assert_eq!(engine.reg(0).unwrap(), 0);
    }

    #[test]
    fn unknown_imports_and_jni_fail_closed() {
        let mut engine = Engine::new().unwrap();
        let base = engine.import_stub("unknown_symbol").unwrap();
        engine.export("JNI_OnLoad", base);
        let module = Module {
            name: "unknown.so".into(),
            base,
            size: 4,
        };
        assert!(
            matches!(engine.run_onload(&module), Err(Error::UnsupportedImport(name)) if name == "unknown_symbol")
        );
        assert!(matches!(
            jni::call(&mut engine, 5),
            Err(Error::UnsupportedJni(5))
        ));
        assert_eq!(engine.unknown_slots, [5]);
    }

    #[test]
    fn abort_is_terminal() {
        let mut engine = Engine::new().unwrap();
        let base = engine.import_stub("abort").unwrap();
        engine.export("JNI_OnLoad", base);
        let module = Module {
            name: "abort.so".into(),
            base,
            size: 4,
        };
        assert!(
            matches!(engine.run_onload(&module), Err(Error::GuestAbort(name)) if name == "abort")
        );
    }
}

#[cfg(test)]
mod allocation_tests {
    use super::*;

    #[test]
    fn object_mapping_failure_does_not_consume_object_address() {
        let mut engine = Engine::new().unwrap();
        let cursor = engine.objects.next;
        engine.uc.mem_map(DATA_ARENA, PAGE, Prot::ALL).unwrap();
        assert!(matches!(engine.new_object(1), Err(Error::Unicorn(_))));
        assert_eq!(engine.objects.next, cursor);
        assert_eq!(engine.data_mapped, DATA_ARENA);
        engine.uc.mem_unmap(DATA_ARENA, PAGE).unwrap();
        assert_eq!(engine.new_object(1).unwrap(), cursor);
    }

    #[test]
    fn import_failures_are_not_cached_as_null_addresses() {
        let mut engine = Engine::new().unwrap();
        let saved_code = engine.next_code;
        engine.next_code = CODE_ARENA + ARENA_LIMIT;
        assert!(engine.import_stub("unknown_symbol").is_err());
        assert!(!engine.imports.contains_key("unknown_symbol"));
        engine.next_code = saved_code;
        let code = engine.import_stub("unknown_symbol").unwrap();
        assert_ne!(code, 0);
        assert_eq!(engine.import_stub("unknown_symbol").unwrap(), code);

        let saved_data = engine.next_data;
        engine.next_data = DATA_ARENA + ARENA_LIMIT / 2 - 16;
        assert!(engine.data_import("environ").is_err());
        assert!(!engine.imports.contains_key("environ"));
        engine.next_data = saved_data;
        let environ = engine.data_import("environ").unwrap();
        assert_ne!(environ, 0);
        let pointer = u64::from_le_bytes(engine.read(environ, 8).unwrap().try_into().unwrap());
        assert_ne!(pointer, 0);
        assert_eq!(engine.read(pointer, 8).unwrap(), vec![0; 8]);
        assert_eq!(engine.data_import("environ").unwrap(), environ);
    }

    #[test]
    fn mapping_failure_does_not_advance_allocation_cursor() {
        let mut engine = Engine::new().unwrap();
        let cursor = engine.next_code;
        let collision = engine.code_mapped;
        engine.uc.mem_map(collision, PAGE, Prot::ALL).unwrap();
        assert!(matches!(engine.alloc_code(PAGE, 4), Err(Error::Unicorn(_))));
        assert_eq!(engine.next_code, cursor);
        assert_eq!(engine.code_mapped, collision);
        engine.uc.mem_unmap(collision, PAGE).unwrap();
        assert_eq!(engine.alloc_code(PAGE, 4).unwrap(), cursor);
    }
}
