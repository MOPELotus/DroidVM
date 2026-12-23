//! Source-backed bootstrap class shapes and selected class initializers.
use super::super::{
    classes::{RuntimeClass, State},
    values::Value,
};
use super::class_value::initialize_enum_constants;
use crate::{Engine, Error};
use droidvm_apk::dex::{Class, Field, InitialValue};
use serde::Deserialize;
use std::sync::OnceLock;

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::java) enum Initializer {
    Base64,
    Build,
    BuildVersion,
    ReflectionMethod,
    LocaleCategory,
    Empty,
    StringUtf16,
    AbstractStringBuilder,
    StringBuffer,
    ArrayListEmptyArrays,
    SharedEmptyArrays,
    String,
    SparseArraySentinel,
    MethodHandles,
    UnsafeSingleton,
    Runtime,
    ConcurrentMap,
    Properties,
    AtomicBoolean,
    AtomicInteger,
    AtomicReference,
    Executors,
    Reference,
    ClassValue,
    Charset,
    StandardCharsets,
    HashSet,
    JsonObject,
    ThreadLocal,
    ClassValueEntry,
    Enum,
    Integer,
    Boolean,
    IntegerCache,
    EmptyCollections,
    ClassNotFound,
    ExceptionInInitializerError,
    ReferenceQueue,
    FinalizerReference,
    ReferenceUpdater,
    BaseDexLoader,
    ArrayMap,
    UserHandle,
    ContextParams,
    NativeRegistry,
    Cleaner,
    CleanerAccess,
    SystemCleaner,
    ActivityManager,
    UserManager,
    ServiceManager,
    BinderHolder,
    PaintHolder,
    BinderInternal,
    Binder,
    Attribution,
    AtomicLong,
    PrimitiveMirror,
    Character,
    LongCache,
    MathRandom,
    TimeStyles,
    DateTimeFormatter,
    Random,
    SqliteOpenHelper,
    Message,
    Looper,
    WorkSource,
    TimeUnit,
    QueuedSynchronizer,
    CombinedQueue,
    SkipListMap,
    TransactionExecutorHelper,
    ByteOrder,
    ChunkHandler,
    DdmStage,
    Locale,
    DefaultLocale,
    BaseLocale,
    TextUtils,
    Environment,
    Trace,
    Log,
    System,
    SunVm,
    InternalVm,
    SystemClock,
    Thread,
    ThreadGroup,
    Lookup,
    VarHandle,
    Unavailable,
    #[serde(untagged)]
    AndroidResource(ResourceInit),
    #[serde(untagged)]
    Io(IoInit),
    #[serde(untagged)]
    Application(ApplicationInit),
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::java) enum IoInit {
    CloseGuard,
    IoMode,
    BufferedWriter,
    BufferedReader,
    BufferedInput,
    FileDescriptor,
    SharedSecrets,
    PathStatus,
    File,
    UnixFileSystem,
    FileSystem,
}

fn io_dispatch(engine: &mut Engine, name: &str, initializer: IoInit) -> Result<(), Error> {
    match initializer {
        IoInit::CloseGuard => super::streams::initialize_guard(engine),
        IoInit::IoMode => initialize_enum_constants(engine, name, ["READ", "WRITE"]),
        IoInit::BufferedWriter => super::streams::initialize_writer(engine, name),
        IoInit::BufferedReader => super::readers::initialize_buffer_sizes(engine),
        IoInit::BufferedInput => super::reference_updater::buffered(engine),
        IoInit::FileDescriptor => super::file_descriptor::initialize(engine),
        IoInit::SharedSecrets => super::file_descriptor::shared_secrets(engine),
        IoInit::PathStatus => initialize_enum_constants(engine, name, ["INVALID", "CHECKED"]),
        IoInit::File => super::file::initialize(engine),
        IoInit::UnixFileSystem => super::file::init_ids(engine),
        IoInit::FileSystem => super::super::file::initialize_flags(engine, name),
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::java) enum ApplicationInit {
    SqliteWal,
    SqliteProgram,
    Bundle,
    SqliteConnection,
    SqliteOperation,
    SqliteSession,
    CursorWindow,
    SqliteConnectionStatus,
    SqliteDatabase,
    SqliteGlobal,
    SqliteDebug,
    Intent,
    Uri,
    IntentFilter,
    IpcCache,
    UserManagerCache,
    SqliteConfiguration,
    ContentResolver,
    ActivityThread,
    Instrumentation,
    ParcelCreator,
    ParcellingCache,
    ApplicationInfo,
    BroadcastReceiver,
    LoadedApk,
    AppComponentFactory,
    Service,
    Context,
}

fn application_dispatch(
    engine: &mut Engine,
    name: &str,
    initializer: ApplicationInit,
) -> Result<(), Error> {
    match initializer {
        ApplicationInit::CursorWindow => super::cursor_window::initialize(engine),
        ApplicationInit::SqliteWal => super::sqlite_wal::initialize(engine),
        ApplicationInit::SqliteProgram => super::sqlite_statement::initialize(engine),
        ApplicationInit::Bundle => super::bundle::initialize(engine),
        ApplicationInit::SqliteConnection => super::sqlite_connection::initialize(engine),
        ApplicationInit::SqliteOperation => super::sqlite_operation::initialize(engine),
        ApplicationInit::SqliteConnectionStatus => {
            initialize_enum_constants(engine, name, ["NORMAL", "RECONFIGURE", "DISCARD"])
        }
        ApplicationInit::SqliteSession => super::class_value::store(
            engine,
            name,
            "$assertionsDisabled",
            "Z",
            crate::java::fields::Operand::Word(1),
        ),
        ApplicationInit::SqliteDatabase => super::sqlite_database::initialize(engine),
        ApplicationInit::SqliteGlobal => super::sqlite_global::initialize(engine),
        ApplicationInit::SqliteDebug => super::sqlite_debug::initialize(engine),
        ApplicationInit::Intent => super::intent::initialize(engine),
        ApplicationInit::Uri => super::uri::initialize(engine, name),
        ApplicationInit::SqliteConfiguration => super::sqlite_configuration::initialize(engine),
        ApplicationInit::IpcCache => super::ipc_cache::initialize(engine),
        ApplicationInit::UserManagerCache => super::user_manager_cache::initialize(engine),
        ApplicationInit::IntentFilter => super::intent_filter::initialize(engine),
        ApplicationInit::ContentResolver => super::content_resolver::initialize(engine),
        ApplicationInit::ActivityThread => super::activity_thread::initialize(engine),
        ApplicationInit::Instrumentation => super::instrumentation::initialize(engine),
        ApplicationInit::ParcelCreator => super::parcelling::creator(engine, name),
        ApplicationInit::ParcellingCache => super::parcelling::cache(engine),
        ApplicationInit::ApplicationInfo => super::parcelling::application_info(engine),
        ApplicationInit::BroadcastReceiver => {
            super::application::initialize_debug_store(engine, name)
        }
        ApplicationInit::LoadedApk => super::application::initialize_package(engine),
        ApplicationInit::AppComponentFactory => {
            super::application::initialize_factory(engine, name)
        }
        ApplicationInit::Service => super::service::initialize(engine),
        ApplicationInit::Context => super::application::initialize_context(engine, name),
    }
}

#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(in crate::java) enum ResourceInit {
    ResourcesImpl,
    Resources,
    ResourceCollections,
    AssetManager,
    Configuration,
    LocaleList,
    DisplayAdjustments,
    DisplayMetrics,
    Paint,
    Choreographer,
    PatternNative,
    Color,
    TypedValue,
    CompatibilityInfo,
}
fn resource_dispatch(
    engine: &mut Engine,
    name: &str,
    initializer: ResourceInit,
) -> Result<(), Error> {
    match initializer {
        ResourceInit::ResourcesImpl => super::resources_impl::initialize(engine),
        ResourceInit::Resources => super::resources::initialize(engine),
        ResourceInit::ResourceCollections => super::resource_collections::initialize(engine, name),
        ResourceInit::AssetManager => super::asset_manager::initialize(engine),
        ResourceInit::Configuration => super::configuration::initialize(engine),
        ResourceInit::LocaleList => super::locale_list::initialize(engine),
        ResourceInit::DisplayAdjustments => super::display_adjustments::initialize(engine),
        ResourceInit::Choreographer => super::choreographer::initialize(engine),
        ResourceInit::Color => super::color::initialize(engine),
        ResourceInit::Paint => super::paint::initialize(engine, name),
        ResourceInit::PatternNative => super::regex_pattern::initialize(engine),
        ResourceInit::DisplayMetrics => super::display_metrics::initialize(engine),
        ResourceInit::TypedValue => super::typed_value::initialize(engine),
        ResourceInit::CompatibilityInfo => super::compatibility::initialize(engine),
    }
}

#[derive(Clone, Debug)]
pub(in crate::java) struct Shape {
    pub declares_finalizer: bool,
    pub defaults: bool,
    pub initializer: Initializer,
}
#[derive(Deserialize)]
struct Profile {
    schema: u32,
    classes: Vec<Record>,
}
#[derive(Deserialize)]
struct Record {
    #[serde(alias = "class")]
    name: String,
    source: String,
    source_sha256: String,
    parent: String,
    interfaces: Vec<String>,
    #[serde(alias = "class_access_flags")]
    flags: u32,
    #[serde(default)]
    declares_finalizer: bool,
    default_method_headers: Vec<String>,
    fields: Vec<Member>,
    initializer: Initializer,
}
#[derive(Deserialize)]
struct Member {
    name: String,
    descriptor: String,
    flags: u32,
    #[serde(alias = "constant")]
    seed: Option<Seed>,
}
#[derive(Deserialize)]
#[serde(untagged)]
enum Seed {
    Number(i64),
    Boolean(bool),
    Text(String),
}
impl Member {
    fn initial_value(&self) -> InitialValue {
        match (self.descriptor.as_str(), &self.seed) {
            ("C", Some(Seed::Number(v))) => {
                InitialValue::Char(u16::try_from(*v).expect("fixed char field seed"))
            }
            ("C", None) => InitialValue::Char(0),
            ("I", None) => InitialValue::Int(0),
            ("I", Some(Seed::Number(v))) => {
                InitialValue::Int(i32::try_from(*v).expect("fixed int field seed"))
            }
            ("J", None) => InitialValue::Long(0),
            ("J", Some(Seed::Number(v))) => InitialValue::Long(*v),
            ("D", None) => InitialValue::DoubleBits(0),
            ("D", Some(Seed::Number(bits))) => InitialValue::DoubleBits(*bits as u64),
            ("F", None) => InitialValue::FloatBits(0),
            ("F", Some(Seed::Number(v))) => {
                InitialValue::FloatBits(u32::try_from(*v).expect("fixed float bits"))
            }
            ("B", Some(Seed::Number(v))) => {
                InitialValue::Byte(i8::try_from(*v).expect("fixed byte field seed"))
            }
            ("Z", None) => InitialValue::Boolean(false),
            ("Z", Some(Seed::Boolean(v))) => InitialValue::Boolean(*v),
            ("Ljava/lang/String;", Some(Seed::Text(text))) => InitialValue::String {
                utf16: text.encode_utf16().collect(),
                text: Some(text.clone()),
            },
            (name, None) if name.starts_with('[') || name.starts_with('L') => InitialValue::Null,
            _ => panic!("unsupported fixed bootstrap field seed"),
        }
    }
}
const PROFILE_GROUPS: &[&str] = &[
    include_str!("../../../../../profiles/android-36/base64.json"),
    include_str!("../../../../../profiles/android-36/network-interface.json"),
    include_str!("../../../../../profiles/android-36/build.json"),
    include_str!("../../../../../profiles/android-36/build-version.json"),
    include_str!("../../../../../profiles/android-36/collections-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/set-iterators.json"),
    include_str!("../../../../../profiles/android-36/concurrent-map.json"),
    include_str!("../../../../../profiles/android-36/read-write-lock.json"),
    include_str!("../../../../../profiles/android-36/ipc-cache.json"),
    include_str!("../../../../../profiles/android-36/user-manager-cache.json"),
    include_str!("../../../../../profiles/android-36/runtime.json"),
    include_str!("../../../../../profiles/android-36/invoke-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/unsafe-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/file-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/file-enums.json"),
    include_str!("../../../../../profiles/android-36/text-utils.json"),
    include_str!("../../../../../profiles/android-36/widget-listeners.json"),
    include_str!("../../../../../profiles/android-36/environment.json"),
    include_str!("../../../../../profiles/android-36/log-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/application-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/application-context.json"),
    include_str!("package_manager.json"),
    include_str!("../../../../../profiles/android-36/package-info.json"),
    include_str!("../../../../../profiles/android-36/provider-info.json"),
    include_str!("../../../../../profiles/android-36/activity-manager-info.json"),
    include_str!("../../../../../profiles/android-36/service-info.json"),
    include_str!("../../../../../profiles/android-36/window.json"),
    include_str!("../../../../../profiles/android-36/base-locale.json"),
    include_str!("../../../../../profiles/android-36/locale.json"),
    include_str!("../../../../../profiles/android-36/skip-list.json"),
    include_str!("../../../../../profiles/android-36/combined-queue.json"),
    include_str!("../../../../../profiles/android-36/reentrant-lock.json"),
    include_str!("../../../../../profiles/android-36/message.json"),
    include_str!("../../../../../profiles/android-36/looper.json"),
    include_str!("../../../../../profiles/android-36/work-source.json"),
    include_str!("../../../../../profiles/android-36/resources-impl.json"),
    include_str!("../../../../../profiles/android-36/resource-themes.json"),
    include_str!("../../../../../profiles/android-36/xml-parser.json"),
    include_str!("../../../../../profiles/android-36/long-sparse-array.json"),
    include_str!("../../../../../profiles/android-36/asset-manager.json"),
    include_str!("../../../../../profiles/android-36/resources.json"),
    include_str!("../../../../../profiles/android-36/pools.json"),
    include_str!("../../../../../profiles/android-36/receiver-dispatcher.json"),
    include_str!("../../../../../profiles/android-36/launcher-listener.json"),
    include_str!("../../../../../profiles/android-36/activity-thread.json"),
    include_str!("../../../../../profiles/android-36/instrumentation.json"),
    include_str!("../../../../../profiles/android-36/ddm-stage.json"),
    include_str!("../../../../../profiles/android-36/transaction-executor.json"),
    include_str!("../../../../../profiles/android-36/handler.json"),
    include_str!("../../../../../profiles/android-36/paint.json"),
    include_str!("../../../../../profiles/android-36/color.json"),
    include_str!("../../../../../profiles/android-36/thread-local-map.json"),
    include_str!("../../../../../profiles/android-36/content-resolver.json"),
    include_str!("process.json"),
    include_str!("../../../../../profiles/android-36/choreographer.json"),
    include_str!("../../../../../profiles/android-36/trace.json"),
    include_str!("time_unit.json"),
    include_str!("../../../../../profiles/android-36/calendar.json"),
    include_str!("../../../../../profiles/android-36/time-zone.json"),
    include_str!("../../../../../profiles/android-36/number-format.json"),
    include_str!("../../../../../profiles/android-36/digest.json"),
    include_str!("../../../../../profiles/android-36/mac.json"),
    include_str!("../../../../../profiles/android-36/cipher.json"),
    include_str!("../../../../../profiles/android-36/signature.json"),
    include_str!("../../../../../profiles/android-36/key-store.json"),
    include_str!("uuid.json"),
    include_str!("settings.json"),
    include_str!("../../../../../profiles/android-36/shared-preferences.json"),
    include_str!("../../../../../profiles/android-36/json-array.json"),
    include_str!("../../../../../profiles/android-36/json-object.json"),
    include_str!("../../../../../profiles/android-36/preference-manager.json"),
    include_str!("../../../../../profiles/android-36/broadcast-receiver.json"),
    include_str!("../../../../../profiles/android-36/provider-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/intent.json"),
    include_str!("../../../../../profiles/android-36/uri.json"),
    include_str!("../../../../../profiles/android-36/intent-filter.json"),
    include_str!("../../../../../profiles/android-36/uri-matcher.json"),
    include_str!("../../../../../profiles/android-36/uri-builder.json"),
    include_str!("../../../../../profiles/android-36/bundle.json"),
    include_str!("../../../../../profiles/android-36/math-random.json"),
    include_str!("../../../../../profiles/android-36/random.json"),
    include_str!("../../../../../profiles/android-36/rate-limiting-cache.json"),
    include_str!("../../../../../profiles/android-36/lru-cache.json"),
    include_str!("../../../../../profiles/android-36/date-format.json"),
    include_str!("../../../../../profiles/android-36/time-styles.json"),
    include_str!("../../../../../profiles/android-36/date-time-formatter.json"),
    include_str!("../../../../../profiles/android-36/sqlite-connection.json"),
    include_str!("../../../../../profiles/android-36/sqlite-operation.json"),
    include_str!("../../../../../profiles/android-36/cursor-window.json"),
    include_str!("../../../../../profiles/android-36/sqlite-session.json"),
    include_str!("../../../../../profiles/android-36/sqlite-session-query.json"),
    include_str!("../../../../../profiles/android-36/cursor.json"),
    include_str!("../../../../../profiles/android-36/sqlite-database.json"),
    include_str!("../../../../../profiles/android-36/sqlite-global.json"),
    include_str!("../../../../../profiles/android-36/sqlite-debug.json"),
    include_str!("../../../../../profiles/android-36/sqlite-open-helper.json"),
    include_str!("../../../../../profiles/android-36/sqlite-wal.json"),
    include_str!("../../../../../profiles/android-36/sqlite-statement.json"),
    include_str!("../../../../../profiles/android-36/sqlite-configuration.json"),
    include_str!("../../../../../profiles/android-36/sqlite-connection-pool.json"),
    include_str!("../../../../../profiles/android-36/wide-number.json"),
    include_str!("../../../../../profiles/android-36/character.json"),
    include_str!("../../../../../profiles/android-36/atomic-long.json"),
    include_str!("../../../../../profiles/android-36/atomic-reference.json"),
    include_str!("../../../../../profiles/android-36/executors.json"),
    include_str!("../../../../../profiles/android-36/thread-pool.json"),
    include_str!("../../../../../profiles/android-36/attribution.json"),
    include_str!("../../../../../profiles/android-36/binder.json"),
    include_str!("../../../../../profiles/android-36/binder-internal.json"),
    include_str!("../../../../../profiles/android-36/activity-manager.json"),
    include_str!("../../../../../profiles/android-36/user-manager.json"),
    include_str!("../../../../../profiles/android-36/user-service.json"),
    include_str!("../../../../../profiles/android-36/activity-service.json"),
    include_str!("../../../../../profiles/android-36/launcher-apps.json"),
    include_str!("../../../../../profiles/android-36/service.json"),
    include_str!("../../../../../profiles/android-36/service-manager.json"),
    include_str!("../../../../../profiles/android-36/service-manager-native.json"),
    include_str!("../../../../../profiles/android-36/binder-holder.json"),
    include_str!("../../../../../profiles/android-36/paint-holder.json"),
    include_str!("../../../../../profiles/android-36/cleaner.json"),
    include_str!("../../../../../profiles/android-36/system-cleaner.json"),
    include_str!("../../../../../profiles/android-36/native-registry.json"),
    include_str!("../../../../../profiles/android-36/regex-pattern.json"),
    include_str!("../../../../../profiles/android-36/typed-value.json"),
    include_str!("../../../../../profiles/android-36/resources-manager.json"),
    include_str!("../../../../../profiles/android-36/resource-collections.json"),
    include_str!("../../../../../profiles/android-36/context-params.json"),
    include_str!("../../../../../profiles/android-36/user-handle.json"),
    include_str!("../../../../../profiles/android-36/display-adjustments.json"),
    include_str!("../../../../../profiles/android-36/configuration.json"),
    include_str!("../../../../../profiles/android-36/locale-list.json"),
    include_str!("../../../../../profiles/android-36/display-metrics.json"),
    include_str!("../../../../../profiles/android-36/compatibility-info.json"),
    include_str!("../../../../../profiles/android-36/parcelling.json"),
    include_str!("../../../../../profiles/android-36/array-map.json"),
    include_str!("../../../../../profiles/android-36/blocking-queue.json"),
    include_str!("../../../../../profiles/android-36/bundle-keys.json"),
    include_str!("../../../../../profiles/android-36/app-component-factory.json"),
    include_str!("../../../../../profiles/android-36/class-loader.json"),
    include_str!("../../../../../profiles/android-36/file-descriptor.json"),
    include_str!("../../../../../profiles/android-36/finalizer-reference.json"),
    include_str!("../../../../../profiles/android-36/readers.json"),
    include_str!("../../../../../profiles/android-36/sqlite-exceptions.json"),
    include_str!("../../../../../profiles/android-36/input-stream.json"),
    include_str!("../../../../../profiles/android-36/output-stream.json"),
    include_str!("../../../../../profiles/android-36/print-stream.json"),
    include_str!("../../../../../profiles/android-36/java-util-properties.json"),
    include_str!("../../../../../profiles/android-36/stream-support.json"),
    include_str!("../../../../../profiles/android-36/reference-field-updater.json"),
    include_str!("../../../../../profiles/android-36/dex-path-loader.json"),
    include_str!("../../../../../profiles/android-36/class-value.json"),
    include_str!("../../../../../profiles/android-36/weak-reference.json"),
    include_str!("../../../../../profiles/android-36/file-cache-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/reflection-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/empty-collections.json"),
    include_str!("../../../../../profiles/android-36/string-factory-types.json"),
    include_str!("../../../../../profiles/android-36/charset-icu.json"),
    include_str!("../../../../../profiles/android-36/standard-charsets.json"),
    include_str!("../../../../../profiles/android-36/copy-on-write-array-list.json"),
    include_str!("../../../../../profiles/android-36/string-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/string-coders.json"),
    include_str!("../../../../../profiles/android-36/system-clock.json"),
    include_str!("../../../../../profiles/android-36/system.json"),
    include_str!("../../../../../profiles/android-36/native-library-loader.json"),
    include_str!("../../../../../profiles/android-36/io-utils.json"),
    include_str!("enumeration.json"),
    include_str!("../../../../../profiles/android-36/cow-iterator.json"),
    include_str!("../../../../../profiles/android-36/vm-boot.json"),
    include_str!("../../../../../profiles/android-36/throwable-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/integer-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/boolean.json"),
    include_str!("../../../../../profiles/android-36/java-thread-bootstrap.json"),
    include_str!("../../../../../profiles/android-36/java-permission-bootstrap.json"),
];

fn profile() -> &'static Profile {
    static PROFILE: OnceLock<Profile> = OnceLock::new();
    PROFILE.get_or_init(|| {
        let mut profile = Profile { schema:1, classes:Vec::new() };
        for text in PROFILE_GROUPS {
            let group: Profile=serde_json::from_str(text).expect("fixed bootstrap class group");
            assert_eq!(group.schema,profile.schema);
            profile.classes.extend(group.classes);
        }
        profile.classes.push(serde_json::from_str(include_str!(
            "../../../../../profiles/android-36/atomic-boolean.json"
        )).expect("fixed AtomicBoolean profile"));
        profile.classes.push(serde_json::from_str(include_str!(
            "../../../../../profiles/android-36/atomic-integer.json"
        )).expect("fixed AtomicInteger profile"));
        for record in &profile.classes {
            if record.name == "android/os/IServiceManager" {
                assert_eq!(record.source, "https://android.googlesource.com/platform/frameworks/native/+/android-16.0.0_r1/libs/binder/aidl/android/os/IServiceManager.aidl");
                assert_eq!(record.source_sha256, "9ac0520979c800c1a7d0c05c6a167da9b0ea6c66e160822e0b255c25bda15e02");
                continue;
            }
            if matches!(record.name.as_str(),"android/content/AttributionSourceState" | "android/content/AttributionSourceState$1") {
                assert_eq!(record.source, "https://android.googlesource.com/platform/frameworks/native/+/android-16.0.0_r1/libs/permission/aidl/android/content/AttributionSourceState.aidl");
                assert_eq!(record.source_sha256, "34b8d4deacde589e86addc79862a2f50ea03a258012ef5f9a17eace333a7c88b");
                continue;
            }
            assert!(record.source.starts_with("https://android.googlesource.com/platform/external/icu/+/android-16.0.0_r1/android_icu4j/libcore_bridge/src/java/") || record.source.starts_with(
                "https://android.googlesource.com/platform/libcore/+/android-16.0.0_r1/"
            ) || record.source.starts_with("https://android.googlesource.com/platform/frameworks/base/+/android-16.0.0_r1/"));
            assert_eq!(record.source_sha256.len(), 64);
        }
        profile
    })
}
pub(super) fn owns(name: &str) -> bool {
    profile().classes.iter().any(|record| record.name == name)
}
pub(super) fn definitions() -> Vec<(String, RuntimeClass)> {
    selected_definitions(false)
}

impl Engine {
    pub(crate) fn install_combined_queue(&mut self) -> Result<(), Error> {
        let additions = selected_definitions(true);
        if let Some((name, _)) = additions
            .iter()
            .find(|(name, _)| self.java_methods.classes.contains_key(name))
        {
            return Err(Error::JavaLinkingUnavailable(format!(
                "conflicting queue class {name}"
            )));
        }
        self.java_methods.classes.extend(additions);
        Ok(())
    }
}

fn selected_definitions(combined: bool) -> Vec<(String, RuntimeClass)> {
    profile()
        .classes
        .iter()
        .filter(|record| {
            record
                .source
                .ends_with("/CombinedMessageQueue/MessageQueue.java")
                == combined
        })
        .map(|record| {
            let fields = record
                .fields
                .iter()
                .map(|field| {
                    let value = if field.flags & 8 != 0 {
                        Some(field.initial_value())
                    } else {
                        None
                    };
                    Field {
                        name: field.name.clone(),
                        descriptor: field.descriptor.clone(),
                        access_flags: field.flags,
                        is_static: field.flags & 8 != 0,
                        initial_value: value,
                        initial_value_explicit: field.seed.is_some(),
                    }
                })
                .collect();
            let definition = Class {
                name: format!("L{};", record.name),
                parent: Some(format!("L{};", record.parent)),
                interfaces: record
                    .interfaces
                    .iter()
                    .map(|name| format!("L{name};"))
                    .collect(),
                access_flags: record.flags,
                static_values_offset: 0,
                fields,
                methods: super::super::native_methods::definitions(&record.name),
            };
            let mut class = RuntimeClass::new(definition).expect("fixed bootstrap class shape");
            class.bootstrap_shape = Some(Shape {
                declares_finalizer: record.declares_finalizer,
                defaults: !record.default_method_headers.is_empty(),
                initializer: record.initializer,
            });
            (record.name.clone(), class)
        })
        .collect()
}

fn method_handle_arrays(engine: &mut Engine, name: &str) -> Result<(), Error> {
    // Wrapper.COUNT is a compile-time constant. Do not initialize Wrapper
    // or the MethodHandle component while constructing these arrays.
    for (field, length) in [("IDENTITY_MHS", 10), ("ZERO_MHS", 10), ("HANDLES", 12)] {
        set_array(
            engine,
            name,
            field,
            "[Ljava/lang/invoke/MethodHandle;",
            length,
        )?;
    }
    Ok(())
}

pub(super) fn initialize(engine: &mut Engine, name: &str) -> Result<bool, Error> {
    let Some(shape) = engine.java_methods.classes[name].bootstrap_shape.clone() else {
        return Ok(false);
    };
    if engine.java_methods.classes[name].state != State::Initializing(engine.current_tid) {
        return Err(Error::InvalidJavaMethod(
            "bootstrap initialization outside owning thread".into(),
        ));
    }
    dispatch(engine, name, shape.initializer)?;
    Ok(true)
}

fn dispatch(engine: &mut Engine, name: &str, initializer: Initializer) -> Result<(), Error> {
    match initializer {
        Initializer::Io(io) => io_dispatch(engine, name, io),
        Initializer::AndroidResource(resource) => resource_dispatch(engine, name, resource),
        Initializer::LocaleCategory => super::date_format::initialize_category(engine),
        Initializer::Unavailable => Err(Error::JavaClassInitializationUnavailable(name.into())),
        Initializer::ReflectionMethod => super::class_value::reflection_method(engine),
        Initializer::Build => super::build::initialize(engine),
        Initializer::BuildVersion => super::build_version::initialize(engine),
        Initializer::ReferenceQueue => super::finalizers::queue(engine),
        Initializer::FinalizerReference => super::finalizers::initialize(engine),
        Initializer::ReferenceUpdater => super::reference_updater::initialize(engine),
        Initializer::SunVm | Initializer::InternalVm => super::vm::initialize(engine, name),
        Initializer::BaseDexLoader => initialize_loader(engine, name),
        Initializer::Thread => super::thread::initialize(engine, name),
        Initializer::ThreadGroup => super::thread_group::initialize(engine, name),
        Initializer::Runtime => super::runtime::initialize(engine),
        Initializer::Properties => super::properties::initialize(engine),
        Initializer::ConcurrentMap => super::concurrent_map::initialize(engine),
        Initializer::Empty | Initializer::Base64 => Ok(()),
        Initializer::Reference => super::class_value::reference(engine),
        Initializer::Enum => super::class_value::initialize_enum(engine),
        Initializer::ClassValueEntry => super::class_value::initialize_entry(engine),
        Initializer::Application(init) => application_dispatch(engine, name, init),
        Initializer::JsonObject => super::json_object::initialize(engine),
        Initializer::HashSet => super::charset::initialize_hash_set(engine),
        Initializer::Charset => super::charset::initialize(engine),
        Initializer::StandardCharsets => super::charset::initialize_standard_charsets(engine),
        Initializer::ThreadLocal => super::charset::initialize_thread_local(engine),
        Initializer::ClassValue => super::class_value::initialize(engine),
        Initializer::ArrayMap => super::array_map::initialize(engine),
        Initializer::UserHandle => super::user_handle::initialize(engine),
        Initializer::ContextParams => super::context_params::initialize(engine),
        Initializer::NativeRegistry => super::native_registry::initialize(engine),
        Initializer::Cleaner => super::cleaner::initialize(engine),
        Initializer::CleanerAccess => super::system_cleaner::install_access(engine),
        Initializer::SystemCleaner => super::system_cleaner::initialize(engine),
        Initializer::ActivityManager => super::activity_manager::initialize(engine),
        Initializer::UserManager => super::user_profile_cache::initialize(engine),
        Initializer::ServiceManager => super::service_manager::initialize(engine),
        Initializer::BinderHolder => super::binder_holder::initialize(engine),
        Initializer::PaintHolder => super::native_paint::initialize(engine),
        Initializer::BinderInternal => super::binder_internal::initialize(engine),
        Initializer::Binder => super::binder::initialize(engine),
        Initializer::Attribution => super::attribution::initialize(engine, name),
        Initializer::AtomicLong => super::atomic_long::initialize(engine),
        Initializer::Executors => super::executors::initialize(engine, name),
        Initializer::LongCache => super::wide_number::initialize_cache(engine, name),
        Initializer::PrimitiveMirror => super::wide_number::initialize(engine, name),
        Initializer::Character => super::character::initialize(engine, name),
        Initializer::MathRandom => super::math_random::initialize(engine, name),
        Initializer::TimeStyles => super::time_styles::initialize(engine, name),
        Initializer::DateTimeFormatter => super::date_time::initialize(engine),
        Initializer::Random => super::random::initialize(engine),
        Initializer::SqliteOpenHelper => super::sqlite_open_helper::initialize(engine, name),
        Initializer::Message => super::message::initialize(engine),
        Initializer::Looper => super::looper::initialize(engine),
        Initializer::WorkSource => super::work_source::initialize(engine),
        Initializer::TimeUnit => super::time_unit::initialize(engine, name),
        Initializer::QueuedSynchronizer => super::reentrant_lock::initialize(engine),
        Initializer::CombinedQueue => super::combined_queue::initialize(engine, name),
        Initializer::SkipListMap => super::skip_list::initialize(engine),
        Initializer::TransactionExecutorHelper => super::transaction_executor::initialize(engine),
        Initializer::ByteOrder | Initializer::ChunkHandler | Initializer::DdmStage => {
            super::ddm_stage::initialize(engine, name)
        }
        Initializer::Locale => super::locale::initialize(engine),
        Initializer::DefaultLocale => super::locale_list::initialize_default(engine),
        Initializer::BaseLocale => super::base_locale::initialize(engine),
        Initializer::Trace => super::trace::initialize(engine),
        Initializer::Log => super::log::initialize(engine),
        Initializer::Environment => super::environment::initialize(engine),
        Initializer::TextUtils => super::text_utils::initialize(engine),
        Initializer::System => super::system::initialize(engine),
        Initializer::SystemClock => super::super::system_clock::initialize(engine, name),
        Initializer::ClassNotFound | Initializer::ExceptionInInitializerError => {
            super::class_not_found::initialize(engine, name)
        }
        Initializer::Boolean => super::boolean::initialize(engine, name),
        Initializer::Integer => super::integer::initialize(engine, name),
        Initializer::IntegerCache => super::integer::cache::initialize(engine, name),
        Initializer::StringUtf16 => super::string::initialize_utf16(engine, name),
        Initializer::String => super::string::initialize(engine, name),
        Initializer::AtomicBoolean | Initializer::AtomicInteger | Initializer::AtomicReference => {
            super::invoke::initialize_atomic(engine, name)
        }
        Initializer::Lookup => super::invoke::initialize_lookup(engine),
        Initializer::EmptyCollections => super::empty_collections::initialize(engine),
        Initializer::UnsafeSingleton => super::unsafe_singleton::initialize(engine),
        Initializer::VarHandle => initialize_var_handle(engine, name),
        Initializer::MethodHandles => method_handle_arrays(engine, name),
        Initializer::StringBuffer => initialize_string_buffer(engine, name),
        Initializer::AbstractStringBuilder => set_array(engine, name, "EMPTYVALUE", "[B", 0),
        Initializer::ArrayListEmptyArrays => array_list_empty_arrays(engine, name),
        Initializer::SharedEmptyArrays => shared_empty_arrays(engine, name),
        Initializer::SparseArraySentinel => sparse_sentinel(engine, name),
    }
}

fn initialize_string_buffer(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let fields = super::class_not_found::serial_fields(
        engine,
        name,
        &[("value", "[C"), ("count", "I"), ("shared", "Z")],
    )?;
    super::class_value::store(
        engine,
        name,
        "serialPersistentFields",
        "[Ljava/io/ObjectStreamField;",
        crate::java::fields::Operand::Reference(fields),
    )
}

fn array_list_empty_arrays(engine: &mut Engine, name: &str) -> Result<(), Error> {
    for field in ["EMPTY_ELEMENTDATA", "DEFAULTCAPACITY_EMPTY_ELEMENTDATA"] {
        set_array(engine, name, field, "[Ljava/lang/Object;", 0)?;
    }
    Ok(())
}

fn shared_empty_arrays(engine: &mut Engine, name: &str) -> Result<(), Error> {
    // The profile preserves Java source order, including reference components.
    let definition = std::sync::Arc::clone(&engine.java_methods.classes[name].definition);
    for field in &definition.fields {
        set_array(engine, name, &field.name, &field.descriptor, 0)?;
    }

    Ok(())
}

fn initialize_var_handle(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let singleton = super::unsafe_singleton::get(engine, name)?;
    super::class_value::store(
        engine,
        name,
        "UNSAFE",
        "Ljdk/internal/misc/Unsafe;",
        super::super::fields::Operand::Reference(singleton),
    )
}

fn initialize_loader(engine: &mut Engine, name: &str) -> Result<(), Error> {
    super::class_value::store(
        engine,
        name,
        "reporter",
        "Ldalvik/system/BaseDexClassLoader$Reporter;",
        crate::java::fields::Operand::Reference(0),
    )
}
fn sparse_sentinel(engine: &mut Engine, name: &str) -> Result<(), Error> {
    let key = ("DELETED".into(), "Ljava/lang/Object;".into());
    if !engine.java_methods.classes[name].fields.contains_key(&key) {
        return Err(Error::InvalidJavaMethod(
            "missing SparseArray sentinel field".into(),
        ));
    }
    let object = super::super::instances::allocate(engine, name, "Ljava/lang/Object;")?;
    let target = droidvm_apk::dex::MemberReference {
        owner: "Ljava/lang/Object;".into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    if !super::super::constructors::invoke(engine, &target, object)? {
        return Err(Error::InvalidJavaMethod(
            "Object constructor backend unavailable".into(),
        ));
    }
    *engine
        .java_methods
        .classes
        .get_mut(name)
        .unwrap()
        .fields
        .get_mut(&key)
        .unwrap() = Value::Reference(object);
    Ok(())
}

pub(super) fn set_array(
    engine: &mut Engine,
    owner: &str,
    field: &str,
    descriptor: &str,
    length: i32,
) -> Result<(), Error> {
    let key = (field.into(), descriptor.into());
    if !engine.java_methods.classes[owner].fields.contains_key(&key) {
        return Err(Error::InvalidJavaMethod(
            "missing bootstrap array field".into(),
        ));
    }
    let array = super::super::arrays::allocate(engine, owner, descriptor, length)?;
    *engine
        .java_methods
        .classes
        .get_mut(owner)
        .unwrap()
        .fields
        .get_mut(&key)
        .unwrap() = Value::Reference(array);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn date_format_shapes_keep_inherited_state_and_initialize() {
        let mut e = Engine::new().unwrap();
        for (owner, parent, flags) in [
            ("java/text/Format", "java/lang/Object", 1025),
            ("java/text/DateFormat", "java/text/Format", 1025),
            ("java/text/SimpleDateFormat", "java/text/DateFormat", 1),
        ] {
            let class = &e.java_methods.classes[owner].definition;
            assert_eq!(
                class.parent.as_deref(),
                Some(format!("L{parent};").as_str())
            );
            assert_eq!(class.access_flags, flags);
            assert_eq!(
                class.methods.len(),
                super::super::date_format::definitions(owner).count()
            );
        }
        let format = &e.java_methods.classes["java/text/Format"].definition;
        assert_eq!(
            format.interfaces,
            ["Ljava/io/Serializable;", "Ljava/lang/Cloneable;"]
        );
        let date = &e.java_methods.classes["java/text/DateFormat"].definition;
        for (name, descriptor) in [
            ("calendar", "Ljava/util/Calendar;"),
            ("numberFormat", "Ljava/text/NumberFormat;"),
        ] {
            assert!(date
                .fields
                .iter()
                .any(|f| f.name == name && f.descriptor == descriptor && f.access_flags == 4));
            assert!(!e.java_methods.classes["java/text/SimpleDateFormat"]
                .definition
                .fields
                .iter()
                .any(|f| f.name == name));
        }
        super::super::super::classes::initialize_engine(&mut e, "java/text/SimpleDateFormat", 1)
            .unwrap();
        for owner in ["java/text/Format", "java/text/DateFormat"] {
            super::super::super::classes::initialize_engine(&mut e, owner, 1).unwrap();
            assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
        }
    }
    fn key(name: &str) -> (String, String) {
        (name.into(), "[Ljava/lang/Object;".into())
    }
    fn array(engine: &Engine, field: &str) -> u64 {
        let Value::Reference(reference) =
            engine.java_methods.classes["java/util/ArrayList"].fields[&key(field)]
        else {
            panic!("array reference required")
        };
        reference
    }
    #[test]
    fn class_initialization_applies_constants_and_default_method_interfaces() {
        let mut e = Engine::new().unwrap();
        let owner = "java/lang/Class";
        super::super::super::classes::initialize_engine(&mut e, owner, 1).unwrap();
        let fields = &e.java_methods.classes[owner].fields;
        assert_eq!(
            fields[&("FINALIZABLE".into(), "I".into())],
            Value::Int(i32::MIN)
        );
        assert_eq!(
            fields[&("serialVersionUID".into(), "J".into())],
            Value::Long(3_206_093_459_760_846_163)
        );
        for name in [
            owner,
            "java/lang/reflect/Type",
            "java/lang/reflect/AnnotatedElement",
        ] {
            assert_eq!(e.java_methods.classes[name].state, State::Initialized);
        }
        for name in [
            "java/lang/invoke/TypeDescriptor",
            "java/lang/invoke/TypeDescriptor$OfField",
            "java/lang/BootClassLoader",
        ] {
            assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
        }
    }
    #[test]
    fn empty_array_initializes_every_source_field_without_initializing_components() {
        let mut engine = Engine::new().unwrap();
        let owner = "libcore/util/EmptyArray";
        super::super::super::classes::initialize_engine(&mut engine, owner, 1).unwrap();
        let expected = [
            ("BOOLEAN", "[Z"),
            ("BYTE", "[B"),
            ("CHAR", "[C"),
            ("DOUBLE", "[D"),
            ("FLOAT", "[F"),
            ("INT", "[I"),
            ("LONG", "[J"),
            ("CLASS", "[Ljava/lang/Class;"),
            ("OBJECT", "[Ljava/lang/Object;"),
            ("STRING", "[Ljava/lang/String;"),
            ("THROWABLE", "[Ljava/lang/Throwable;"),
            ("STACK_TRACE_ELEMENT", "[Ljava/lang/StackTraceElement;"),
            ("TYPE", "[Ljava/lang/reflect/Type;"),
            ("TYPE_VARIABLE", "[Ljava/lang/reflect/TypeVariable;"),
            ("ANNOTATION", "[Ljava/lang/annotation/Annotation;"),
        ];
        let mut identities = std::collections::HashSet::new();
        assert_eq!(
            engine.java_methods.classes[owner].fields.len(),
            expected.len()
        );
        for (name, descriptor) in expected {
            let Value::Reference(reference) =
                engine.java_methods.classes[owner].fields[&(name.into(), descriptor.into())]
            else {
                panic!("array reference required")
            };
            assert_ne!(reference, 0);
            assert!(identities.insert(reference));
            assert_eq!(
                super::super::super::arrays::descriptor(&engine, reference),
                Some(descriptor)
            );
            assert_eq!(
                super::super::super::arrays::length(&engine, reference).unwrap(),
                0
            );
            if let Some(component) = descriptor
                .strip_prefix("[L")
                .and_then(|s| s.strip_suffix(';'))
            {
                if component != "java/lang/Object" {
                    assert_eq!(
                        engine.java_methods.classes[component].state,
                        State::Uninitialized
                    );
                    if matches!(
                        component,
                        "java/lang/Class"
                            | "java/lang/reflect/Type"
                            | "java/lang/String"
                            | "java/lang/Throwable"
                            | "java/lang/StackTraceElement"
                    ) {
                        // These active initializers have separate tests.
                        continue;
                    }
                    assert!(
                        matches!(super::super::super::classes::initialize_engine(&mut engine, component, 1), Err(Error::JavaClassInitializationUnavailable(name)) if name == component)
                    );
                    assert_eq!(
                        engine.java_methods.classes[component].state,
                        State::Uninitialized
                    );
                }
            }
        }
        let cursor = engine.objects.next;
        super::super::super::classes::initialize_engine(&mut engine, owner, 1).unwrap();
        assert_eq!(engine.objects.next, cursor);
        assert_eq!(engine.java_methods.initialization_depth, 0);
    }
    #[test]
    fn sparse_array_static_sentinel_is_a_constructed_object_and_is_not_an_empty_array() {
        let mut engine = Engine::new().unwrap();
        let owner = "android/util/SparseArray";
        super::super::super::classes::initialize_engine(&mut engine, owner, 1).unwrap();
        let Value::Reference(reference) = engine.java_methods.classes[owner].fields
            [&("DELETED".into(), "Ljava/lang/Object;".into())]
        else {
            panic!("object reference required")
        };
        let object = &engine.java_instances.values[&reference];
        assert_eq!(object.class, "java/lang/Object");
        assert_eq!(
            object.construction,
            super::super::super::instances::Construction::Complete
        );
        assert!(object.constructed_owners.contains("java/lang/Object"));
        assert!(super::super::super::arrays::descriptor(&engine, reference).is_none());
        assert_eq!(
            engine.java_methods.classes["libcore/util/EmptyArray"].state,
            State::Uninitialized
        );
        assert_eq!(
            engine.java_methods.classes["java/lang/Cloneable"].state,
            State::Uninitialized
        );
        let cursor = engine.objects.next;
        super::super::super::classes::initialize_engine(&mut engine, owner, 1).unwrap();
        assert_eq!(engine.objects.next, cursor);
    }
    #[test]
    fn array_list_initialization_executes_distinct_static_arrays_and_default_dependencies() {
        let mut engine = Engine::new().unwrap();
        assert_eq!(array(&engine, "EMPTY_ELEMENTDATA"), 0);
        assert_eq!(array(&engine, "DEFAULTCAPACITY_EMPTY_ELEMENTDATA"), 0);
        super::super::super::classes::initialize_engine(&mut engine, "java/util/ArrayList", 1)
            .unwrap();
        let empty = array(&engine, "EMPTY_ELEMENTDATA");
        let default = array(&engine, "DEFAULTCAPACITY_EMPTY_ELEMENTDATA");
        assert_ne!(empty, default);
        for reference in [empty, default] {
            assert_ne!(reference, 0);
            assert_eq!(
                super::super::super::arrays::length(&engine, reference).unwrap(),
                0
            );
            assert_eq!(
                super::super::super::arrays::descriptor(&engine, reference),
                Some("[Ljava/lang/Object;")
            );
        }
        for name in [
            "java/lang/Object",
            "java/util/AbstractCollection",
            "java/util/AbstractList",
            "java/lang/Iterable",
            "java/util/Collection",
            "java/util/SequencedCollection",
            "java/util/List",
            "java/util/ArrayList",
        ] {
            assert_eq!(
                engine.java_methods.classes[name].state,
                State::Initialized,
                "{name}"
            );
        }
        for name in [
            "java/util/RandomAccess",
            "java/lang/Cloneable",
            "java/io/Serializable",
        ] {
            assert_eq!(
                engine.java_methods.classes[name].state,
                State::Uninitialized
            );
        }
        assert_eq!(
            engine.java_methods.classes["java/util/ArrayList"].fields
                [&("serialVersionUID".into(), "J".into())],
            Value::Long(8_683_452_581_122_892_189)
        );
        assert_eq!(
            engine.java_methods.classes["java/util/ArrayList"].fields
                [&("DEFAULT_CAPACITY".into(), "I".into())],
            Value::Int(10)
        );
        let cursor = engine.objects.next;
        super::super::super::classes::initialize_engine(&mut engine, "java/util/ArrayList", 1)
            .unwrap();
        assert_eq!(engine.objects.next, cursor);
        assert_eq!(array(&engine, "EMPTY_ELEMENTDATA"), empty);
        assert_eq!(array(&engine, "DEFAULTCAPACITY_EMPTY_ELEMENTDATA"), default);
        assert!(engine.java_methods.ids.is_empty());
    }
    #[test]
    fn initialization_shape_does_not_pretend_constructor_or_ordinary_method_execution() {
        let mut engine = Engine::new().unwrap();
        let object = super::super::super::instances::allocate(
            &mut engine,
            "Caller",
            "Ljava/util/ArrayList;",
        )
        .unwrap();
        let instance = &engine.java_instances.values[&object];
        for (owner, name, descriptor, value) in [
            (
                "java/util/ArrayList",
                "elementData",
                "[Ljava/lang/Object;",
                Value::Reference(0),
            ),
            ("java/util/ArrayList", "size", "I", Value::Int(0)),
            ("java/util/AbstractList", "modCount", "I", Value::Int(0)),
        ] {
            assert_eq!(
                instance.fields[&(owner.into(), name.into(), descriptor.into())],
                value
            );
        }
        assert!(engine.java_methods.ids.is_empty());
        assert!(engine.java_methods.classes["java/util/List"].declares_defaults());
        for (owner, flags) in [("java/util/List", 0x401), ("java/util/ArrayList", 1)] {
            let methods = &engine.java_methods.classes[owner].definition.methods;
            assert_eq!(methods.len(), 10);
            for (name, descriptor) in [
                ("get", "(I)Ljava/lang/Object;"),
                ("remove", "(I)Ljava/lang/Object;"),
                ("size", "()I"),
                ("isEmpty", "()Z"),
                ("add", "(Ljava/lang/Object;)Z"),
                ("addAll", "(Ljava/util/Collection;)Z"),
            ] {
                let method = methods.iter().find(|m| m.name == name).unwrap();
                assert_eq!(method.descriptor, descriptor);
                assert_eq!(method.access_flags, flags);
                assert!(method.code.is_none());
            }
        }
    }
    #[test]
    fn initialization_requires_owning_thread_and_does_not_invent_missing_fields() {
        let mut engine = Engine::new().unwrap();
        assert!(initialize(&mut engine, "java/util/ArrayList").is_err());
        assert_eq!(array(&engine, "EMPTY_ELEMENTDATA"), 0);
        engine
            .java_methods
            .classes
            .get_mut("java/util/ArrayList")
            .unwrap()
            .state = State::Initializing(2);
        assert!(initialize(&mut engine, "java/util/ArrayList").is_err());
        assert_eq!(array(&engine, "EMPTY_ELEMENTDATA"), 0);
        let class = engine
            .java_methods
            .classes
            .get_mut("java/util/ArrayList")
            .unwrap();
        class.state = State::Uninitialized;
        class
            .fields
            .remove(&key("DEFAULTCAPACITY_EMPTY_ELEMENTDATA"));
        assert!(super::super::super::classes::initialize_engine(
            &mut engine,
            "java/util/ArrayList",
            1
        )
        .is_err());
        assert_eq!(
            engine.java_methods.classes["java/util/ArrayList"].state,
            State::Uninitialized
        );
        assert!(!engine.java_methods.classes["java/util/ArrayList"]
            .fields
            .contains_key(&key("DEFAULTCAPACITY_EMPTY_ELEMENTDATA")));
        // Source-order side effects before the unsupported failure are retained.
        assert_ne!(array(&engine, "EMPTY_ELEMENTDATA"), 0);
        assert_eq!(engine.java_methods.initialization_depth, 0);
    }
    #[test]
    fn method_handles_caches_are_independent_and_do_not_initialize_components() {
        let mut engine = Engine::new().unwrap();
        let owner = "java/lang/invoke/MethodHandles";
        super::super::super::classes::initialize_engine(&mut engine, owner, 1).unwrap();
        let fields = &engine.java_methods.classes[owner].fields;
        assert_eq!(fields[&("MH_LIMIT".into(), "I".into())], Value::Int(12));
        let mut refs = std::collections::HashSet::new();
        for (name, len) in [("IDENTITY_MHS", 10), ("ZERO_MHS", 10), ("HANDLES", 12)] {
            let desc = "[Ljava/lang/invoke/MethodHandle;";
            let Value::Reference(id) = fields[&(name.into(), desc.into())] else {
                panic!()
            };
            assert!(refs.insert(id));
            assert_eq!(
                super::super::super::arrays::descriptor(&engine, id),
                Some(desc)
            );
            assert_eq!(
                super::super::super::arrays::length(&engine, id).unwrap(),
                len
            );
        }
        for name in [
            "java/lang/invoke/MethodHandle",
            "java/lang/invoke/MethodHandles$Lookup",
        ] {
            assert_eq!(
                engine.java_methods.classes[name].state,
                State::Uninitialized
            );
        }
        let cursor = engine.objects.next;
        super::super::super::classes::initialize_engine(&mut engine, owner, 1).unwrap();
        assert_eq!(engine.objects.next, cursor);
    }

    #[test]
    fn var_handle_initializes_unsafe_and_inlines_access_masks_without_lookup() {
        let mut engine = Engine::new().unwrap();
        let cls = "java/lang/invoke/VarHandle";
        let sub = "java/lang/invoke/FieldVarHandle";
        super::super::super::classes::initialize_engine(&mut engine, sub, 1).unwrap();
        let fields = &engine.java_methods.classes[cls].fields;
        assert_eq!(
            fields[&("ALL_MODES_BIT_MASK".into(), "I".into())],
            Value::Int(i32::MAX)
        );
        let key = |name: &str| (name.into(), "Ljdk/internal/misc/Unsafe;".into());
        assert_eq!(
            fields[&key("UNSAFE")],
            engine.java_methods.classes["jdk/internal/misc/Unsafe"].fields[&key("THE_ONE")]
        );
        assert_ne!(fields[&key("UNSAFE")], Value::Reference(0));
        assert_eq!(engine.java_methods.classes[cls].state, State::Initialized);
        assert_eq!(engine.java_methods.classes[sub].state, State::Initialized);
        assert_eq!(
            engine.java_methods.classes["java/lang/invoke/MethodHandles$Lookup"].state,
            State::Uninitialized
        );
        assert!(!engine
            .java_methods
            .classes
            .contains_key("java/lang/invoke/VarHandle$AccessMode"));
    }

    #[test]
    fn reflective_constructor_initializes_default_interfaces_and_keeps_method_separate() {
        use super::super::super::classes::initialize_engine;
        let mut engine = Engine::new().unwrap();
        let constructor = "java/lang/reflect/Constructor";
        initialize_engine(&mut engine, constructor, 1).unwrap();
        for name in [
            "java/lang/Object",
            "java/lang/reflect/AnnotatedElement",
            "java/lang/reflect/AccessibleObject",
            "java/lang/reflect/Executable",
            constructor,
        ] {
            assert_eq!(
                engine.java_methods.classes[name].state,
                State::Initialized,
                "{name}"
            );
        }
        for name in [
            "java/lang/reflect/Member",
            "java/lang/reflect/GenericDeclaration",
            "java/lang/reflect/Method",
            "java/util/Comparator",
        ] {
            assert_eq!(
                engine.java_methods.classes[name].state,
                State::Uninitialized,
                "{name}"
            );
        }
        let key = ("ORDER_BY_SIGNATURE".into(), "Ljava/util/Comparator;".into());
        assert_eq!(
            engine.java_methods.classes[constructor].fields[&key],
            Value::Reference(0)
        );
        let method = "java/lang/reflect/Method";
        initialize_engine(&mut engine, method, 1).unwrap();
        let Value::Reference(id) = engine.java_methods.classes[method].fields[&key] else {
            panic!()
        };
        assert_ne!(id, 0);
        let obj = &engine.java_instances.values[&id];
        assert_eq!(obj.class, "java/lang/reflect/Method$1");
        assert_eq!(
            obj.construction,
            crate::java::instances::Construction::Complete
        );
        for class in [method, "java/lang/reflect/Method$1", "java/util/Comparator"] {
            assert_eq!(engine.java_methods.classes[class].state, State::Initialized);
        }
        initialize_engine(&mut engine, method, 1).unwrap();
        assert_eq!(
            engine.java_methods.classes[method].fields[&key],
            Value::Reference(id)
        );
        assert_eq!(
            engine.java_methods.classes[constructor].fields[&key],
            Value::Reference(0)
        );
        assert!(engine.java_methods.ids.is_empty());
    }
    #[test]
    fn map_initialization_materializes_exact_float_without_initializing_entry_types() {
        let mut engine = Engine::new().unwrap();
        let name = "java/util/HashMap";
        super::super::super::classes::initialize_engine(&mut engine, name, 1).unwrap();
        let key = ("DEFAULT_LOAD_FACTOR".into(), "F".into());
        assert_eq!(
            engine.java_methods.classes[name].fields[&key],
            Value::FloatBits(0.75_f32.to_bits())
        );
        for class in ["java/util/AbstractMap", "java/util/Map", name] {
            assert_eq!(engine.java_methods.classes[class].state, State::Initialized);
        }
        for class in [
            "java/util/HashMap$Node",
            "java/util/Map$Entry",
            "java/util/Set",
            "java/util/Collections$UnmodifiableMap",
        ] {
            assert_eq!(
                engine.java_methods.classes[class].state,
                State::Uninitialized
            );
        }
    }
    #[test]
    fn implicit_exceptions_have_android_runtime_parent_and_serial_uid() {
        use super::super::super::classes::initialize_engine;
        let mut e = Engine::new().unwrap();
        for (leaf, uid) in [
            ("java/lang/NullPointerException", 5_162_710_183_389_028_792),
            ("java/lang/ArithmeticException", 2_256_477_558_314_496_007),
        ] {
            initialize_engine(&mut e, leaf, 1).unwrap();
            let class = &e.java_methods.classes[leaf];
            assert_eq!(class.state, State::Initialized);
            assert_eq!(
                class.definition.parent.as_deref(),
                Some("Ljava/lang/RuntimeException;")
            );
            assert_eq!(class.definition.fields[0].access_flags, 26);
            assert_eq!(
                class.fields[&("serialVersionUID".into(), "J".into())],
                Value::Long(uid)
            );
        }
    }

    #[test]
    fn thread_state_exception_initializes_argument_exception_first() {
        use super::super::super::classes::initialize_engine;
        let mut e = Engine::new().unwrap();
        let leaf = "java/lang/IllegalThreadStateException";
        initialize_engine(&mut e, leaf, 1).unwrap();
        for (owner, parent, uid) in [
            (
                "java/lang/IllegalArgumentException",
                "Ljava/lang/RuntimeException;",
                -5_365_630_128_856_068_164,
            ),
            (
                leaf,
                "Ljava/lang/IllegalArgumentException;",
                -7_626_246_362_397_460_174,
            ),
        ] {
            let class = &e.java_methods.classes[owner];
            assert_eq!(class.state, State::Initialized);
            assert_eq!(class.definition.parent.as_deref(), Some(parent));
            assert_eq!(class.definition.fields[0].access_flags, 26);
            assert_eq!(
                class.fields[&("serialVersionUID".into(), "J".into())],
                Value::Long(uid)
            );
        }
    }

    #[test]
    fn bounds_exceptions_initialize_only_the_selected_branch() {
        use super::super::super::classes::initialize_engine;
        let array = "java/lang/ArrayIndexOutOfBoundsException";
        let string = "java/lang/StringIndexOutOfBoundsException";
        for (leaf, sibling, uid) in [
            (array, string, -5_116_101_128_118_950_844),
            (string, array, -6_762_910_422_159_637_258),
        ] {
            let mut e = Engine::new().unwrap();
            initialize_engine(&mut e, leaf, 1).unwrap();
            for (owner, flags, serial) in [
                ("java/lang/RuntimeException", 24, -7_034_897_190_745_766_939),
                (
                    "java/lang/IndexOutOfBoundsException",
                    26,
                    234_122_996_006_267_687,
                ),
                (leaf, 26, uid),
            ] {
                let class = &e.java_methods.classes[owner];
                assert_eq!(class.state, State::Initialized);
                assert_eq!(class.definition.fields[0].access_flags, flags);
                assert_eq!(
                    class.fields[&("serialVersionUID".into(), "J".into())],
                    Value::Long(serial)
                );
            }
            assert_eq!(
                e.java_methods.classes["java/lang/Exception"].state,
                State::Initialized
            );
            assert_eq!(e.java_methods.classes[sibling].state, State::Uninitialized);
            assert!(e.java_instances.values.is_empty());
        }
    }

    #[test]
    fn missing_field_initializes_its_superclasses_but_not_the_method_error() {
        use super::super::super::classes::initialize_engine;
        let mut e = Engine::new().unwrap();
        let leaf = "java/lang/NoSuchFieldError";
        initialize_engine(&mut e, leaf, 1).unwrap();
        for owner in [
            "java/lang/Object",
            "java/lang/Throwable",
            "java/lang/Error",
            "java/lang/LinkageError",
            "java/lang/IncompatibleClassChangeError",
            leaf,
        ] {
            assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
        }
        let class = &e.java_methods.classes[leaf];
        assert_eq!(
            class.definition.parent.as_deref(),
            Some("Ljava/lang/IncompatibleClassChangeError;")
        );
        assert_eq!(class.definition.fields.len(), 1);
        assert_eq!(class.definition.fields[0].access_flags, 26);
        assert_eq!(
            class.fields[&("serialVersionUID".into(), "J".into())],
            Value::Long(-3_456_430_195_886_129_035)
        );
        assert_eq!(
            e.java_methods.classes["java/lang/NoSuchMethodError"].state,
            State::Uninitialized
        );
        assert!(e.java_instances.values.is_empty());
    }

    #[test]
    fn linkage_error_initialization_seeds_constants_without_constructing_throwables() {
        use super::super::super::classes::initialize_engine;
        let mut e = Engine::new().unwrap();
        let root = "java/lang/Throwable";
        let leaf = "java/lang/NoSuchMethodError";
        initialize_engine(&mut e, leaf, 1).unwrap();
        for (owner, uid) in [
            (root, -3_042_686_055_658_047_285),
            ("java/lang/Error", 4_980_196_508_277_280_342),
            ("java/lang/LinkageError", 3_579_600_108_157_160_122),
            (
                "java/lang/IncompatibleClassChangeError",
                -4_914_975_503_642_802_119,
            ),
            (leaf, -3_765_521_442_372_831_335),
        ] {
            let c = &e.java_methods.classes[owner];
            assert_eq!(c.state, State::Initialized);
            assert_eq!(
                c.fields[&("serialVersionUID".into(), "J".into())],
                Value::Long(uid)
            );
        }
        for (name, text) in [
            ("NULL_CAUSE_MESSAGE", "Cannot suppress a null exception."),
            ("SELF_SUPPRESSION_MESSAGE", "Self-suppression not permitted"),
            ("CAUSE_CAPTION", "Caused by: "),
            ("SUPPRESSED_CAPTION", "Suppressed: "),
        ] {
            let id = e
                .intern_utf16_string(&text.encode_utf16().collect::<Vec<_>>())
                .unwrap();
            assert_eq!(
                e.java_methods.classes[root].fields[&(name.into(), "Ljava/lang/String;".into())],
                Value::Reference(id)
            );
        }
        assert_eq!(
            e.java_methods.classes[root].fields[&(
                "EMPTY_THROWABLE_ARRAY".into(),
                "[Ljava/lang/Throwable;".into()
            )],
            Value::Reference(0)
        );
        for name in [
            "java/util/Collections",
            "libcore/util/EmptyArray",
            "java/lang/StackTraceElement",
        ] {
            assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
        }
        assert!(e.java_instances.values.is_empty());
    }

    #[test]
    fn thread_peer_types_resolve_interfaces_without_active_initialization() {
        use crate::java::assignability;
        let mut e = Engine::new().unwrap();
        for (owner, interface, fields, name, signature) in [
            ("java/lang/Thread", "java/lang/Runnable", 26, "run", "()V"),
            (
                "java/lang/ThreadGroup",
                "java/lang/Thread$UncaughtExceptionHandler",
                10,
                "uncaughtException",
                "(Ljava/lang/Thread;Ljava/lang/Throwable;)V",
            ),
        ] {
            assert!(assignability::assignable(
                &mut e,
                &format!("L{owner};"),
                &format!("L{interface};")
            )
            .unwrap());
            let classes = &e.java_methods.classes;
            let class = &classes[owner];
            assert_eq!(class.state, State::Uninitialized);
            assert_eq!(
                class
                    .definition
                    .fields
                    .iter()
                    .filter(|f| !f.is_static)
                    .count(),
                fields
            );
            assert_eq!(classes[interface].state, State::Uninitialized);
            let method = &classes[interface].definition.methods[0];
            assert_eq!(
                (method.name.as_str(), method.descriptor.as_str()),
                (name, signature)
            );
        }
    }

    #[test]
    fn file_status_needs_enum_initialization_before_constants_are_available() {
        let mut e = Engine::new().unwrap();
        let status = "java/io/File$PathStatus";
        let class = &e.java_methods.classes[status];
        assert_eq!(class.definition.parent.as_deref(), Some("Ljava/lang/Enum;"));
        assert_eq!(class.definition.access_flags, 0x4010);
        let base = &e.java_methods.classes["java/lang/Enum"];
        assert_eq!(base.definition.access_flags, 0x401);
        assert_eq!(
            e.java_methods.classes["java/lang/Enum$1"]
                .definition
                .parent
                .as_deref(),
            Some("Ljava/lang/ClassValue;")
        );
        super::super::super::classes::initialize_engine(&mut e, "java/lang/Enum", 1).unwrap();
        assert_eq!(e.java_methods.classes[status].state, State::Uninitialized);
        for (name, desc) in [
            ("INVALID", "Ljava/io/File$PathStatus;"),
            ("CHECKED", "Ljava/io/File$PathStatus;"),
            ("$VALUES", "[Ljava/io/File$PathStatus;"),
        ] {
            assert_eq!(
                e.java_methods.classes[status].fields[&(name.into(), desc.into())],
                Value::Reference(0)
            );
        }
    }

    #[test]
    fn file_declarations_do_not_publish_uninitialized_separators_or_offsets() {
        use super::super::super::classes::initialize_engine;
        let mut e = Engine::new().unwrap();
        let class = &e.java_methods.classes["java/io/File"];
        assert_eq!(
            class.definition.interfaces,
            ["Ljava/io/Serializable;", "Ljava/lang/Comparable;"]
        );
        assert_eq!(class.state, State::Uninitialized);
        for (name, descriptor, flags) in [
            ("path", "Ljava/lang/String;", 18),
            ("prefixLength", "I", 146),
            ("status", "Ljava/io/File$PathStatus;", 130),
            ("filePath", "Ljava/nio/file/Path;", 194),
        ] {
            let f = class
                .definition
                .fields
                .iter()
                .find(|f| f.name == name)
                .unwrap();
            assert_eq!((f.descriptor.as_str(), f.access_flags), (descriptor, flags));
            assert!(!f.is_static);
        }
        for name in ["separatorChar", "pathSeparatorChar"] {
            let f = class
                .definition
                .fields
                .iter()
                .find(|f| f.name == name)
                .unwrap();
            assert!(matches!(
                f.initial_value,
                Some(super::InitialValue::Char(0))
            ));
            assert!(!f.initial_value_explicit);
        }
        assert!(
            matches!(initialize_engine(&mut e,"java/io/File",1),Err(Error::JavaClassInitializationUnavailable(name)) if name=="java/io/File")
        );
        initialize_engine(&mut e, "java/io/DefaultFileSystem", 1).unwrap();
        assert_eq!(
            e.java_methods.classes["java/io/UnixFileSystem"].state,
            State::Uninitialized
        );
    }

    fn check_text_method(class: &RuntimeClass) {
        let [m] = class.definition.methods.as_slice() else {
            panic!()
        };
        assert_eq!(
            (m.name.as_str(), m.descriptor.as_str(), m.access_flags),
            ("isEmpty", "(Ljava/lang/CharSequence;)Z", 9)
        );
        assert!(m.code.is_none());
    }

    fn check_file_methods(class: &RuntimeClass) {
        let methods: Vec<_> = class
            .definition
            .methods
            .iter()
            .map(|m| {
                assert!(m.code.is_none());
                (m.name.as_str(), m.descriptor.as_str(), m.access_flags)
            })
            .collect();
        assert_eq!(
            methods,
            [
                ("<init>", "(Ljava/lang/String;)V", 0x10001),
                ("<init>", "(Ljava/io/File;Ljava/lang/String;)V", 0x10001),
                ("<init>", "(Ljava/lang/String;Ljava/lang/String;)V", 0x10001),
                ("getPath", "()Ljava/lang/String;", 1),
                ("getParent", "()Ljava/lang/String;", 1),
                ("getAbsolutePath", "()Ljava/lang/String;", 1),
                ("getCanonicalPath", "()Ljava/lang/String;", 1),
                ("getCanonicalFile", "()Ljava/io/File;", 1),
                ("exists", "()Z", 1),
                ("canRead", "()Z", 1),
                ("canWrite", "()Z", 1),
                ("canExecute", "()Z", 1),
                ("isDirectory", "()Z", 1),
                ("isFile", "()Z", 1),
                ("getTotalSpace", "()J", 1),
            ]
        );
    }

    #[test]
    fn concurrent_map_defaults_and_fields_are_declared_once() {
        let map: std::collections::HashMap<_, _> = definitions().into_iter().collect();
        assert_eq!(
            map["java/util/List"].definition.interfaces,
            ["Ljava/util/SequencedCollection;", "Ljava/util/Collection;"]
        );
        assert_eq!(map.len(), definitions().len());
        assert!(
            map["java/util/concurrent/ConcurrentMap"]
                .bootstrap_shape
                .as_ref()
                .unwrap()
                .defaults
        );
        assert_eq!(
            map["java/util/concurrent/ConcurrentHashMap"]
                .definition
                .fields
                .len(),
            37
        );
    }

    fn check_string_methods(class: &RuntimeClass) {
        assert_eq!(class.definition.methods.len(), 44);
        let overloads: Vec<_> = class
            .definition
            .methods
            .iter()
            .filter(|m| m.name == "getBytes")
            .map(|m| (m.descriptor.as_str(), m.access_flags))
            .collect();
        assert_eq!(
            overloads,
            [("()[B", 1), ("(Ljava/nio/charset/Charset;)[B", 1)]
        );
        for m in &class.definition.methods {
            assert_eq!(
                super::super::super::native_methods::string_flags(m.name.as_str(), &m.descriptor),
                Some(m.access_flags)
            );
            assert!(m.code.is_none());
        }
        let method = &class.definition.methods[0];
        assert_eq!(
            (
                method.name.as_str(),
                method.descriptor.as_str(),
                method.access_flags
            ),
            ("toCharArray", "()[C", 0x101)
        );
        assert!(method.code.is_none());
    }
    fn check_boolean_methods(class: &RuntimeClass) {
        let methods: Vec<_> = class
            .definition
            .methods
            .iter()
            .map(|m| (m.name.as_str(), m.descriptor.as_str(), m.access_flags))
            .collect();
        assert_eq!(
            methods,
            [
                ("equals", "(Ljava/lang/Object;)Z", 1),
                ("valueOf", "(Z)Ljava/lang/Boolean;", 9),
                ("booleanValue", "()Z", 1)
            ]
        );
    }
    fn check_thread_methods(class: &RuntimeClass) {
        let methods: Vec<_> = class
            .definition
            .methods
            .iter()
            .map(|m| {
                assert!(m.code.is_none());
                (m.name.as_str(), m.descriptor.as_str(), m.access_flags)
            })
            .collect();
        assert_eq!(
            methods,
            [
                ("start", "()V", 0x20001),
                ("run", "()V", 1),
                ("currentThread", "()Ljava/lang/Thread;", 0x109),
                ("interrupted", "()Z", 0x109),
                ("isInterrupted", "()Z", 0x101),
                ("interrupt", "()V", 1),
                ("isAlive", "()Z", 0x11),
                ("getStackTrace", "()[Ljava/lang/StackTraceElement;", 1),
                ("join", "()V", 0x11),
                ("join", "(J)V", 0x11),
                ("join", "(JI)V", 0x11),
                (
                    "getDefaultUncaughtExceptionHandler",
                    "()Ljava/lang/Thread$UncaughtExceptionHandler;",
                    9
                ),
                (
                    "setDefaultUncaughtExceptionHandler",
                    "(Ljava/lang/Thread$UncaughtExceptionHandler;)V",
                    9
                ),
            ]
        );
    }
    fn check_access_controller(class: &RuntimeClass) {
        let [method] = class.definition.methods.as_slice() else {
            panic!("expected getContext")
        };
        assert_eq!(method.name.as_str(), "getContext");
        assert_eq!(method.descriptor, "()Ljava/security/AccessControlContext;");
        assert_eq!(method.access_flags, 9);
        assert!(method.code.is_none());
    }
    fn check_long_methods(class: &RuntimeClass) {
        assert_eq!(class.definition.methods.len(), 8);
        let equals = &class.definition.methods[0];
        assert_eq!(equals.name, "equals");
        assert_eq!(equals.descriptor, "(Ljava/lang/Object;)Z");
        assert_eq!(equals.access_flags, 1);
        assert!(equals.code.is_none());
        assert_eq!(class.definition.methods[1].name, "valueOf");
        assert_eq!(class.definition.methods[1].descriptor, "(J)Ljava/lang/Long;");
        assert_eq!(class.definition.methods[1].access_flags, 9);
        for (method, expected) in class.definition.methods[2..].iter().zip([
            ("byteValue", "()B"),
            ("shortValue", "()S"),
            ("intValue", "()I"),
            ("longValue", "()J"),
            ("floatValue", "()F"),
            ("doubleValue", "()D"),
        ]) {
            assert_eq!((method.name.as_str(), method.descriptor.as_str()), expected);
            assert_eq!(method.access_flags, 1);
            assert!(method.code.is_none());
        }
    }

    fn check_os_methods(name: &str, class: &RuntimeClass) {
        if name == "android/os/Looper" {
            assert_eq!(class.definition.methods.len(), 3);
            let thread = &class.definition.methods[2];
            assert_eq!(thread.name, "getThread");
            assert_eq!(thread.descriptor, "()Ljava/lang/Thread;");
            assert_eq!(thread.access_flags, 1);
            assert!(thread.code.is_none());
            for (method, expected) in class
                .definition
                .methods
                .iter()
                .zip(["getMainLooper", "myLooper"])
            {
                assert_eq!(method.name, expected);
                assert_eq!(method.descriptor, "()Landroid/os/Looper;");
                assert_eq!(method.access_flags, 9);
            }
        } else if name == "android/os/Environment" {
            assert_eq!(class.definition.methods.len(), 4);
            for (method, name) in class.definition.methods.iter().zip([
                "getExternalStorageDirectory",
                "getDataDirectory",
                "getRootDirectory",
                "getDownloadCacheDirectory",
            ]) {
                assert_eq!(method.name, name);
                assert_eq!(method.descriptor, "()Ljava/io/File;");
                assert_eq!(method.access_flags, 9);
                assert!(method.code.is_none());
            }
        }
    }

    fn check_base_context_methods(name: &str, class: &RuntimeClass) {
        for (method, descriptor, flags) in [
            ("attachBaseContext", "(Landroid/content/Context;)V", 4),
            ("getBaseContext", "()Landroid/content/Context;", 1),
        ] {
            let mut matches = class.definition.methods.iter().filter(|m| m.name == method);
            if name == "android/content/ContextWrapper" {
                let declared = matches.next().unwrap();
                assert_eq!(declared.descriptor, descriptor);
                assert_eq!(declared.access_flags, flags);
                assert!(declared.code.is_none());
            }
            assert!(matches.next().is_none());
        }
    }
    fn check_context_methods(name: &str, class: &RuntimeClass) {
        let find = |method: &str| {
            class
                .definition
                .methods
                .iter()
                .find(|m| m.name == method)
                .unwrap_or_else(|| panic!("missing Context {method}"))
        };
        let expected_flags = if name == "android/content/Context" {
            0x401
        } else {
            1
        };
        for (method, descriptor) in [
            ("registerReceiver", "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;)Landroid/content/Intent;"),
            ("startService", "(Landroid/content/Intent;)Landroid/content/ComponentName;"),
            ("startForegroundService", "(Landroid/content/Intent;)Landroid/content/ComponentName;"),
            ("getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;"),
            ("getApplicationContext", "()Landroid/content/Context;"),
            ("getClassLoader", "()Ljava/lang/ClassLoader;"),
            ("getApplicationInfo", "()Landroid/content/pm/ApplicationInfo;"),
            ("getCacheDir", "()Ljava/io/File;"),
            ("getDatabasePath", "(Ljava/lang/String;)Ljava/io/File;"),
            ("getFilesDir", "()Ljava/io/File;"),
            ("getTheme", "()Landroid/content/res/Resources$Theme;"),
            ("getResources", "()Landroid/content/res/Resources;"),
            ("getContentResolver", "()Landroid/content/ContentResolver;"),
        ] {
            let declaration = find(method);
            assert_eq!(declaration.descriptor, descriptor, "{name}.{method}");
            assert_eq!(declaration.access_flags, expected_flags, "{name}.{method}");
            assert!(declaration.code.is_none(), "{name}.{method}");
        }
        for descriptor in [
            crate::java::native_methods::REGISTER_FLAGS,
            crate::java::native_methods::REGISTER_PERMISSION,
            crate::java::native_methods::REGISTER_PERMISSION_FLAGS,
        ] {
            assert!(class
                .definition
                .methods
                .iter()
                .any(|m| m.name == "registerReceiver"
                    && m.descriptor == descriptor
                    && m.access_flags == expected_flags
                    && m.code.is_none()));
        }
        check_base_context_methods(name, class);
        // No other declaration may ride along with the pinned ones.
        let pinned = [
            "registerReceiver",
            "startService",
            "startForegroundService",
            "getSystemService",
            "getClassLoader",
            "getApplicationInfo",
            "getApplicationContext",
            "getFilesDir",
            "getCacheDir",
            "getDatabasePath",
            "getResources",
            "getTheme",
            "getPackageName",
            "getPackageManager",
            "getContentResolver",
            "getSharedPreferences",
        ];
        let extra = class
            .definition
            .methods
            .iter()
            .filter(|m| {
                !pinned.contains(&m.name.as_str())
                    && !matches!(m.name.as_str(), "attachBaseContext" | "getBaseContext")
            })
            .count();
        assert_eq!(
            extra,
            usize::from(name == "android/content/Context"),
            "unexpected Context declaration"
        );
        if name == "android/content/Context" {
            let text = find("getString");
            assert_eq!(text.descriptor, "(I)Ljava/lang/String;");
            assert_eq!(text.access_flags, 17);
            assert!(text.code.is_none());
        }
    }
    fn check_charset_methods(class: &RuntimeClass) {
        let methods: Vec<_> = class
            .definition
            .methods
            .iter()
            .map(|m| (m.name.as_str(), m.descriptor.as_str(), m.access_flags))
            .collect();
        assert_eq!(
            methods,
            [
                (
                    "forName",
                    "(Ljava/lang/String;)Ljava/nio/charset/Charset;",
                    9
                ),
                ("defaultCharset", "()Ljava/nio/charset/Charset;", 9)
            ]
        );
    }
    fn pinned_method_count(name: &str) -> usize {
        crate::java::bytecode::cow::definitions(name)
            .chain(super::super::providers::definitions(name))
            .chain(crate::java::atomic::definitions(name))
            .chain(crate::java::bytecode::factory::definitions(name))
            .chain(crate::java::bytecode::activity_callbacks::definitions(name))
            .chain(crate::java::native_methods::activity_service_methods(name))
            .chain(crate::java::preferences::definitions(name))
            .chain(crate::java::bytecode::jni_static::preference_manager::definitions(name))
            .chain(crate::java::bootstrap::choreographer::definitions(name))
            .chain(crate::java::bootstrap::trace::definitions(name))
            .chain(crate::java::bootstrap::work_source::definitions(name))
            .chain(crate::java::native_methods::theme_method(name))
            .chain(crate::java::bootstrap::process_name::definition(name))
            .chain(crate::java::bootstrap::executors::definition(name))
            .chain(crate::java::bootstrap::handler::definition(name))
            .chain(crate::java::bytecode::message_dispatch::definition(name))
            .chain(crate::java::bootstrap::read_write_lock::definitions(name))
            .chain(crate::java::bootstrap::time_unit::definitions(name))
            .chain(crate::java::bootstrap::message::definitions(name))
            .chain(crate::java::bootstrap::handler::send::definitions(name))
            .chain(crate::java::bootstrap::hash_map::definitions(name))
            .chain(crate::java::bootstrap::intent_filter::definitions(name))
            .chain(crate::java::bootstrap::launcher_callbacks::definition(name))
            .chain(crate::java::bootstrap::activity_manager::processes::definition(name))
            .chain(crate::java::bootstrap::uri_matcher::definitions(name))
            .chain(crate::java::bootstrap::uri::builder::definitions(name))
            .chain(crate::java::map_lookup::definitions(name))
            .chain(crate::java::bootstrap::sqlite_open_helper::definition(name))
            .chain(crate::java::bootstrap::sqlite_database::definitions(name))
            .chain(crate::java::bootstrap::cursor::sqlite::definitions(name))
            .chain(crate::java::bootstrap::uri::definition(name))
            .chain(crate::java::bootstrap::uri::accessors::definitions(name))
            .chain(crate::java::bootstrap::uri::list::definitions(name))
            .count()
            + crate::java::array_list::definition(name)
                .into_iter()
                .chain(crate::java::bootstrap::enum_access::definitions(name))
                .chain(crate::java::bootstrap::reference::definition(name))
                .chain(crate::java::json_array::definitions(name))
                .chain(crate::java::bootstrap::streams::input::definitions(name))
                .chain(crate::java::arrays::copy_of::definitions(name))
                .chain(crate::java::bootstrap::unmodifiable_map::definition(name))
                .chain(crate::java::bootstrap::readers::definitions(name))
                .chain(crate::java::bootstrap::paint::instance::definitions(name))
                .chain(crate::java::bootstrap::color::definition(name))
                .chain(crate::java::bootstrap::character::definitions(name))
                .chain(crate::java::bootstrap::math_random::definition(name))
                .chain(crate::java::bootstrap::provider::definitions(name))
                .chain(crate::java::bootstrap::binder::definitions(name))
                .chain(crate::java::bootstrap::bundle::definitions(name))
                .chain(crate::java::asset_tables::xml::definitions(name))
                .chain(crate::java::native_methods::metadata_method(name))
                .chain(crate::java::bytecode::synchronized_list::definitions(name))
                .chain(
                    crate::java::bytecode::hash_set::definitions(name)
                        .filter(|_| !matches!(name, "java/util/HashSet" | "java/util/Set")),
                )
                .chain(crate::java::dex_file::definitions(name))
                .chain(crate::java::dex_path::definitions(name))
                .chain(crate::java::dex_path::lookup::definition(name))
                .count()
    }
    fn check_equals_methods(name: &str, class: &RuntimeClass) {
        if super::super::date_format::definitions(name)
            .next()
            .is_some()
        {
            assert_eq!(
                class.definition.methods.len(),
                super::super::date_format::definitions(name).count()
            );
            return;
        }
        let expected = crate::java::object_equals::definition(name);
        assert_eq!(
            class.definition.methods.len(),
            usize::from(expected.is_some()) + if name == "java/lang/Double" { 7 } else { 0 }
        );
        if name == "java/lang/Double" {
            let method = &class.definition.methods[1];
            assert_eq!(method.name, "valueOf");
            assert_eq!(method.descriptor, "(D)Ljava/lang/Double;");
            assert_eq!(method.access_flags, 9);
            assert!(method.code.is_none());
            for (method, expected) in class.definition.methods[2..].iter().zip([
                ("byteValue", "()B"),
                ("shortValue", "()S"),
                ("intValue", "()I"),
                ("longValue", "()J"),
                ("floatValue", "()F"),
                ("doubleValue", "()D"),
            ]) {
                assert_eq!((method.name.as_str(), method.descriptor.as_str()), expected);
                assert_eq!(method.access_flags, 1);
                assert!(method.code.is_none());
            }
        }
        if let Some(expected) = expected {
            let actual = &class.definition.methods[0];
            assert_eq!(
                (&actual.name, &actual.descriptor, actual.access_flags),
                (&expected.name, &expected.descriptor, expected.access_flags)
            );
            assert!(actual.code.is_none());
        }
    }
    fn check_pinned_count(name: &str, class: &RuntimeClass, count: usize) {
        let expected = count + usize::from(crate::java::object_equals::definition(name).is_some());
        assert_eq!(class.definition.methods.len(), expected, "{name}");
    }
    fn check_package_methods(name: &str, class: &RuntimeClass) {
        let methods = &class.definition.methods;
        let expected = crate::java::native_methods::PACKAGE_METHODS;
        assert_eq!(methods.len(), expected.len());
        for (method, &(key, signature)) in methods.iter().zip(expected) {
            assert_eq!(method.name, key);
            assert_eq!(method.descriptor, signature);
            assert_eq!(
                method.access_flags,
                if name == "android/content/pm/PackageManager" {
                    0x401
                } else {
                    1
                }
            );
            assert!(method.code.is_none());
        }
    }

    fn check_resource_methods(class: &RuntimeClass) {
        let methods = &class.definition.methods;
        assert_eq!(methods.len(), 3);
        for (method, (name, signature)) in methods.iter().zip([
            ("getXml", "(I)Landroid/content/res/XmlResourceParser;"),
            ("getDisplayMetrics", "()Landroid/util/DisplayMetrics;"),
            ("getString", "(I)Ljava/lang/String;"),
        ]) {
            assert_eq!(method.name, name);
            assert_eq!(method.descriptor, signature);
            assert_eq!(method.access_flags, 1);
            assert!(method.code.is_none());
        }
    }

    fn check_method_shapes(name: &str, class: &RuntimeClass) {
        // Application adds onCreate and package-private final attach.
        let count = pinned_method_count(name) + 2 * usize::from(name == "android/app/Application");
        if count != 0 {
            check_pinned_count(name, class, count);
        } else if name == "java/lang/String" {
            check_string_methods(class);
        } else if name == "java/lang/Thread" {
            check_thread_methods(class);
        } else if name == "java/security/AccessController" {
            check_access_controller(class);
        } else if name == "java/io/FileDescriptor" {
            assert_eq!(class.definition.methods.len(), 6);
        } else if matches!(
            name,
            "android/content/Context"
                | "android/content/ContextWrapper"
                | "android/app/ContextImpl"
        ) {
            check_context_methods(name, class);
        } else if matches!(
            name,
            "android/content/pm/PackageManager" | "android/app/ApplicationPackageManager"
        ) {
            check_package_methods(name, class);
        } else if name == "android/content/res/Resources" {
            check_resource_methods(class);
        } else if name == "java/util/UUID" {
            assert_eq!(class.definition.methods.len(), 6);
            assert_eq!(class.definition.fields.len(), 3);
        } else if name == "android/os/Process" {
            assert_eq!(class.definition.methods.len(), 27);
            assert_eq!(class.definition.fields.len(), 24);
        } else if name == "android/util/Log" {
            assert_eq!(class.definition.methods.len(), 11);
        } else if name == "java/nio/charset/Charset" {
            check_charset_methods(class);
        } else if matches!(name, "android/os/Looper" | "android/os/Environment") {
            check_os_methods(name, class);
        } else if name == "android/text/TextUtils" {
            check_text_method(class);
        } else if matches!(
            name,
            crate::java::map_lookup::MAP
                | crate::java::bootstrap::properties::OWNER
                | "android/provider/Settings$System"
        ) {
            assert_eq!(class.definition.methods.len(), 1);
        } else if name == "java/lang/Throwable" {
            assert_eq!(class.definition.methods.len(), 4);
        } else if name == "java/lang/reflect/InvocationTargetException" {
            assert_eq!(class.definition.methods.len(), 2);
        } else if name == "java/lang/StringBuffer" {
            assert_eq!(class.definition.methods.len(), 3);
        } else if name == "java/lang/StringBuilder" {
            assert_eq!(class.definition.methods.len(), 12);
        } else if name == "java/io/File" {
            check_file_methods(class);
        } else if matches!(name, "android/os/SystemClock" | "java/lang/System") {
            let expected: Vec<_> = crate::java::system_clock::definitions(name)
                .chain(crate::java::system_methods::definitions(name))
                .collect();
            assert_eq!(class.definition.methods.len(), expected.len());
            for (actual, method) in class.definition.methods.iter().zip(expected) {
                assert_eq!(actual.name, method.name);
                assert_eq!(actual.descriptor, method.descriptor);
                assert_eq!(actual.access_flags, method.access_flags);
                assert!(actual.code.is_none());
            }
        } else if name == "java/lang/Boolean" {
            check_boolean_methods(class);
        } else if name == "java/lang/Number" {
            assert_eq!(class.definition.methods.len(), 6);
            assert!(class.definition.methods.iter().zip([
                ("byteValue", "()B"),
                ("shortValue", "()S"),
                ("intValue", "()I"),
                ("longValue", "()J"),
                ("floatValue", "()F"),
                ("doubleValue", "()D"),
            ]).all(|(method, expected)| {
                (method.name.as_str(), method.descriptor.as_str()) == expected
                    && method.access_flags == 0x401
                    && method.code.is_none()
            }));
        } else if name == "java/lang/Long" {
            check_long_methods(class);
        } else if name == "java/lang/Integer" {
            assert_eq!(class.definition.methods.len(), 13);
            assert!(class
                .definition
                .methods
                .iter()
                .all(|method| method.code.is_none()));
        } else {
            check_interface_or_empty(name, class);
        }
    }

    fn check_interface_or_empty(name: &str, class: &RuntimeClass) {
        if name == "java/lang/Comparable" {
            let [method] = class.definition.methods.as_slice() else {
                panic!("expected Comparable.compareTo declaration");
            };
            assert_eq!(method.name, "compareTo");
            assert_eq!(method.descriptor, "(Ljava/lang/Object;)I");
            assert_eq!(method.access_flags, 0x401);
            assert!(method.code.is_none());
            assert!(!class.declares_defaults());
        } else if name == "android/widget/AbsListView$OnScrollListener" {
            assert_eq!(class.definition.methods.len(), 2);
            assert!(class
                .definition
                .methods
                .iter()
                .all(|m| m.access_flags == 0x401 && m.code.is_none()));
            assert!(!class.declares_defaults());
        } else if matches!(name, "android/text/InputFilter" | "android/text/Spanned") {
            let methods = &class.definition.methods;
            assert_eq!(
                methods.len(),
                if name == "android/text/InputFilter" {
                    1
                } else {
                    5
                }
            );
            assert!(methods
                .iter()
                .all(|m| m.access_flags == 0x401 && m.code.is_none()));
            assert!(!class.declares_defaults());
        } else if matches!(
            name,
            "java/lang/CharSequence"
                | "java/lang/Runnable"
                | "java/lang/Thread$UncaughtExceptionHandler"
        ) {
            let methods = &class.definition.methods;
            assert_eq!(
                methods.len(),
                if name == "java/lang/CharSequence" {
                    4
                } else {
                    1
                }
            );
            assert!(methods
                .iter()
                .all(|m| m.access_flags == 0x401 && m.code.is_none()));
            assert_eq!(class.declares_defaults(), name == "java/lang/CharSequence");
        } else {
            check_class_or_empty(name, class);
        }
    }

    fn check_class_or_empty(name: &str, class: &RuntimeClass) {
        if name == "android/content/BroadcastReceiver" {
            let [method] = class.definition.methods.as_slice() else {
                panic!("expected onReceive declaration");
            };
            assert_eq!(method.name, "onReceive");
            assert_eq!(
                method.descriptor,
                "(Landroid/content/Context;Landroid/content/Intent;)V"
            );
            assert_eq!(method.access_flags, 0x401);
            assert!(method.code.is_none());
        } else if name == super::super::random::OWNER {
            let expected: Vec<_> = super::super::random::definitions(name).collect();
            assert_eq!(class.definition.methods.len(), expected.len());
            for (actual, wanted) in class.definition.methods.iter().zip(expected) {
                assert_eq!(
                    (&actual.name, &actual.descriptor, actual.access_flags),
                    (&wanted.name, &wanted.descriptor, wanted.access_flags)
                );
                assert!(actual.code.is_none());
            }
        } else if name == "android/util/Base64" {
            assert_eq!(class.definition.methods.len(), 7);
        } else if name == "java/net/NetworkInterface" {
            assert_eq!(class.definition.methods.len(), 4);
            for method in &class.definition.methods {
                assert!(
                    crate::java::bytecode::network_interface::definitions(name).any(|m| m.name
                        == method.name
                        && m.descriptor == method.descriptor
                        && m.access_flags == method.access_flags
                        && method.code.is_none())
                );
            }
        } else if name == crate::java::bootstrap::reentrant_lock::LOCK {
            assert_eq!(class.definition.methods.len(), 7);
            for method in &class.definition.methods {
                assert_eq!(method.access_flags, 1);
                assert!(method.code.is_none());
                assert!(matches!(
                    (method.name.as_str(), method.descriptor.as_str()),
                    ("tryLock", "(JLjava/util/concurrent/TimeUnit;)Z")
                        | ("<init>" | "lock" | "unlock", "()V")
                        | ("tryLock" | "isLocked", "()Z")
                        | ("getHoldCount", "()I")
                ));
            }
        } else if name == "java/lang/Class" {
            let [methods @ .., assignable] = class.definition.methods.as_slice() else {
                panic!("expected Class.forName and Class.isAssignableFrom")
            };
            assert_eq!(assignable.name, "isAssignableFrom");
            assert_eq!(assignable.descriptor, "(Ljava/lang/Class;)Z");
            assert_eq!(assignable.access_flags, 1);
            assert!(assignable.code.is_none());
            assert_eq!(methods.len(), 3);
            for (method, desc) in methods.iter().zip([
                "(Ljava/lang/String;)Ljava/lang/Class;",
                "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;",
                "(Ljava/lang/String;Ljava/lang/ClassLoader;)Ljava/lang/Class;",
            ]) {
                assert_eq!(method.name, "forName");
                assert_eq!(method.descriptor, desc);
                assert_eq!(method.access_flags, 9);
                assert!(method.code.is_none());
            }
        } else if matches!(name, "java/util/HashSet" | "java/util/Set") {
            // The modeled element methods; every one answers from the engine's
            // own element table rather than from bytecode.
            for method in &class.definition.methods {
                assert!(
                    crate::java::bytecode::hash_set::definitions(name).any(|declared| {
                        declared.name == method.name
                            && declared.descriptor == method.descriptor
                            && declared.access_flags == method.access_flags
                    }),
                    "unexpected HashSet method {}:{}:{}",
                    method.name,
                    method.descriptor,
                    method.access_flags
                );
                assert!(method.code.is_none());
            }
        } else {
            check_equals_methods(name, class);
        }
    }
    #[test]
    fn print_stream_initialization_leaves_character_writers_lazy() {
        use crate::java::classes::initialize_engine;
        let mut e = Engine::new().unwrap();
        let printer = "java/io/PrintStream";
        let writer = "java/io/Writer";
        let buffer = "java/io/BufferedWriter";
        let size = ("defaultCharBufferSize".into(), "I".into());
        initialize_engine(&mut e, printer, 1).unwrap();
        assert_eq!(
            e.java_methods.classes["java/io/FilterOutputStream"].state,
            State::Initialized
        );
        for name in [writer, buffer, "java/io/OutputStreamWriter"] {
            assert_ne!(e.java_methods.classes[name].state, State::Initialized);
        }
        assert_eq!(e.java_methods.classes[buffer].fields[&size], Value::Int(0));
        initialize_engine(&mut e, buffer, 1).unwrap();
        assert_eq!(e.java_methods.classes[writer].state, State::Initialized);
        assert_eq!(
            e.java_methods.classes[writer].fields[&("WRITE_BUFFER_SIZE".into(), "I".into())],
            Value::Int(1024)
        );
        assert_eq!(
            e.java_methods.classes[buffer].fields[&size],
            Value::Int(8192)
        );
    }
    #[test]
    fn dex_loader_initialization_does_not_construct_an_application_loader() {
        use crate::java::{classes::initialize_engine, instances};
        let mut e = Engine::new().unwrap();
        let base = "dalvik/system/BaseDexClassLoader";
        let path = "dalvik/system/PathClassLoader";
        let list = "dalvik/system/DexPathList";
        let file = "dalvik/system/DexFile";
        let key = (
            "reporter".into(),
            "Ldalvik/system/BaseDexClassLoader$Reporter;".into(),
        );
        e.java_methods
            .classes
            .get_mut(base)
            .unwrap()
            .fields
            .insert(key.clone(), Value::Reference(99));
        initialize_engine(&mut e, path, 1).unwrap();
        assert_eq!(
            e.java_methods.classes[base].fields[&key],
            Value::Reference(0)
        );
        for class in [path, base, "java/lang/ClassLoader"] {
            assert_eq!(e.java_methods.classes[class].state, State::Initialized);
            assert!(!e.java_instances.values.values().any(|v| v.class == class));
        }
        for class in [list, file] {
            assert_eq!(e.java_methods.classes[class].state, State::Uninitialized);
            initialize_engine(&mut e, class, 1).unwrap();
        }
        let Value::Reference(suffix) = e.java_methods.classes[list].fields
            [&("DEX_SUFFIX".into(), "Ljava/lang/String;".into())]
        else {
            panic!()
        };
        assert_eq!(
            suffix,
            e.intern_utf16_string(&".dex".encode_utf16().collect::<Vec<_>>())
                .unwrap()
        );
        let object = instances::allocate(&mut e, file, "Ldalvik/system/DexFile;").unwrap();
        assert!(e.java_instances.values[&object].finalizer.is_some());
    }
    #[test]
    fn pinned_shapes_include_android16_sequenced_collection_and_owned_bootstrap_names() {
        let classes = definitions();
        let count = classes.len();
        assert_eq!(count, 705);
        let map: std::collections::HashMap<_, _> = classes.into_iter().collect();
        assert_eq!(map.len(), count, "duplicate bootstrap class name");
        assert!(map.contains_key("java/lang/InstantiationException"));
        assert!(map.contains_key("java/lang/IllegalAccessException"));
        assert!(map.contains_key("android/os/Build"));
        assert!(map.contains_key("android/os/Build$VERSION"));
        assert!(map.contains_key("android/app/ActivityThread$AppBindData"));
        for name in [
            "android/graphics/Rect",
            "java/lang/reflect/Method",
            "android/app/WindowConfiguration",
            "android/os/Message",
        ] {
            assert!(map.contains_key(name));
            assert!(map.contains_key(&format!("{name}$1")));
        }
        for (name, class) in &map {
            assert!(super::super::owns(name));
            assert_eq!(class.state, State::Uninitialized);
            assert!(class.source.is_none());
            // Boot lookup must never need an APK to resolve a superclass
            // or an implemented interface.
            for ty in class
                .definition
                .parent
                .iter()
                .chain(&class.definition.interfaces)
            {
                let ancestor = crate::java::classes::name(ty).unwrap();
                assert!(
                    super::super::owns(&ancestor),
                    "{name} depends on {ancestor}"
                );
            }
            check_method_shapes(name, class);
        }
        assert!(map["java/util/SequencedCollection"].declares_defaults());
        assert!(!map["java/util/RandomAccess"].declares_defaults());
    }
}
