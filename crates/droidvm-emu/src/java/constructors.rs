//! Selected source-backed constructor bodies, including explicit superclass effects.
use super::{instances::Construction, values::Value};
mod application;
mod application_copy;
pub(super) mod charset;
pub(super) mod class_value;
pub(super) mod file;
pub(super) mod filter_streams;
pub(super) mod loader;
pub(in crate::java) mod lru_cache;
pub(super) mod path_element;
pub(super) mod thread_peer;
pub(super) mod throwable;
use crate::{Engine, Error};
use serde::Deserialize;
use std::sync::OnceLock;
#[derive(Deserialize)]
struct Profile {
    schema: u32,
    constructors: Vec<Declaration>,
}
#[derive(Deserialize)]
struct Declaration {
    class: String,
    descriptor: String,
    access_flags: u32,
    #[serde(rename = "super")]
    parent: Option<String>,
}
fn declarations() -> &'static [Declaration] {
    static PROFILE: OnceLock<Profile> = OnceLock::new();
    &PROFILE
        .get_or_init(|| {
            let mut profile: Profile = serde_json::from_str(include_str!(
                "../../../../profiles/android-36/constructors.json"
            ))
            .expect("fixed constructor profile");
            assert_eq!(profile.schema, 1);
            profile.constructors.push(Declaration {
                class: "android/os/Process".into(),
                descriptor: "()V".into(),
                access_flags: 1,
                parent: Some("java/lang/Object".into()),
            });
            profile
        })
        .constructors
}
// Integer retains its separate boxed-class declaration checks. Protected
// superclass constructors are only entered from the pinned constructor chain.
pub(super) fn declared(engine: &Engine, key: &super::Key) -> Result<bool, Error> {
    if key.is_static || key.name != "<init>" || key.class == "java/lang/Integer" {
        return Ok(false);
    }
    if super::bootstrap::providers::resolve(engine, &key.class, &key.name, &key.descriptor, false)?
        .is_some()
    {
        return Ok(true);
    }
    if key.class == super::bootstrap::reentrant_lock::LOCK {
        return super::bootstrap::reentrant_lock::declared(
            engine,
            &key.class,
            &key.name,
            &key.descriptor,
            false,
        );
    }
    if super::bootstrap::date_format::declared(engine, &key.class, &key.name, &key.descriptor)? {
        return Ok(true);
    }
    if key.class == super::bootstrap::random::OWNER {
        return super::bootstrap::random::declared(engine, &key.class, &key.name, &key.descriptor);
    }
    if key.class == super::bootstrap::uuid::OWNER {
        return super::bootstrap::uuid::declared(
            engine,
            &key.class,
            &key.name,
            &key.descriptor,
            false,
        );
    }
    let Some(decl) = declarations().iter().find(|d| {
        d.class == key.class && d.descriptor == key.descriptor && d.access_flags & 1 != 0
    }) else {
        return Ok(false);
    };
    let class = engine
        .java_methods
        .classes
        .get(&key.class)
        .ok_or_else(|| invalid("missing bootstrap constructor class"))?;
    if !super::bootstrap::owns(&key.class)
        || class.source.is_some()
        || class.definition.name != format!("L{};", key.class)
        || class.definition.parent != decl.parent.as_ref().map(|p| format!("L{p};"))
        || (key.class == "java/lang/Object") != class.bootstrap_shape.is_none()
    {
        return Err(invalid("untrusted bootstrap constructor declaration"));
    }
    Ok(true)
}

fn invalid(message: &str) -> Error {
    Error::InvalidJavaObject(message.into())
}
pub(super) fn assign(
    engine: &mut Engine,
    object: u64,
    owner: &str,
    field: &str,
    descriptor: &str,
    value: Value,
) -> Result<(), Error> {
    let slot = engine
        .java_instances
        .values
        .get_mut(&object)
        .ok_or_else(|| invalid("constructor receiver is not a typed instance"))?
        .fields
        .get_mut(&(owner.into(), field.into(), descriptor.into()))
        .ok_or_else(|| invalid("constructor field unavailable"))?;
    *slot = value;
    Ok(())
}

pub(super) struct Arguments {
    pub(super) first: Option<Value>,
    pub(super) second_reference: Option<u64>,
}

impl From<Option<Value>> for Arguments {
    fn from(first: Option<Value>) -> Self {
        Self {
            first,
            second_reference: None,
        }
    }
}

/// Called only after checking that this is the active DEX frame's direct parent.
/// The outermost DEX frame still owns the receiver's completion state.
pub(super) fn invoke_super(
    engine: &mut Engine,
    receiver: u64,
    owner: &str,
    descriptor: &str,
    argument: impl Into<Arguments>,
) -> Result<(), Error> {
    let decl = declarations()
        .iter()
        .find(|d| d.class == owner && d.descriptor == descriptor && d.access_flags & 5 != 0)
        .ok_or_else(|| {
            Error::JavaLinkingUnavailable("unknown bootstrap superclass constructor".into())
        })?;
    let class = engine
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| invalid("missing bootstrap superclass"))?;
    if class.definition.name != format!("L{owner};")
        || class.definition.access_flags & (1 | 0x10 | 0x200) != 1
        || (owner == "java/lang/Object") != class.bootstrap_shape.is_none()
        || class.state != super::classes::State::Initialized
    {
        return Err(invalid("invalid or uninitialized bootstrap superclass"));
    }
    run_owner(engine, receiver, decl, argument)
}

fn super_arguments(
    engine: &mut Engine,
    declaration: &Declaration,
    argument: Option<&Value>,
) -> Result<(&'static str, Option<Value>), Error> {
    Ok(
        if declaration.class == super::bootstrap::properties::OWNER {
            ("(Ljava/lang/Void;)V", Some(Value::Reference(0)))
        } else if matches!(
            declaration.class.as_str(),
            "java/io/InputStreamReader" | "java/io/BufferedReader" | "java/lang/ref/WeakReference"
        ) {
            ("(Ljava/lang/Object;)V", argument.cloned())
        } else if matches!(
            declaration.class.as_str(),
            application::APP | application::APP_SERVICE
        ) {
            (application::WRAPPER_CTOR, Some(Value::Reference(0)))
        } else if declaration.class == loader::BOOT {
            (loader::PARENT_CTOR, Some(Value::Reference(0)))
        } else if matches!(
            declaration.class.as_str(),
            "java/util/LinkedHashMap" | "android/text/TextPaint"
        ) && declaration.descriptor == "(I)V"
        {
            ("(I)V", argument.cloned())
        } else if declaration.class == "java/util/LinkedHashSet" {
            // The empty and capacity overloads supply 0.75f and true.
            ("(IFZ)V", Some(argument.cloned().unwrap_or(Value::Int(16))))
        } else if super::builder::is_builder(&declaration.class) {
            let length = match argument {
                None => 0,
                Some(Value::Reference(0)) => {
                    return Err(Error::UncaughtJavaException {
                        object: throwable::throw_null(engine)?,
                    })
                }
                Some(Value::Reference(value)) => {
                    crate::strings::contents(engine, *value)?.len() as i32
                }
                _ => return Err(invalid("invalid StringBuilder argument")),
            };
            ("(I)V", Some(Value::Int(16 + length)))
        } else {
            ("()V", None)
        },
    )
}

fn validate_owner(engine: &Engine, object: u64, declaration: &Declaration) -> Result<(), Error> {
    let instance = &engine.java_instances.values[&object];
    if instance.construction != Construction::Running(engine.current_tid)
        || instance.constructed_owners.contains(&declaration.class)
    {
        return Err(invalid(
            "constructor owner repeated or running on another thread",
        ));
    }
    let class = engine
        .java_methods
        .classes
        .get(&declaration.class)
        .ok_or_else(|| invalid("constructor class unavailable"))?;
    let expected_parent = declaration
        .parent
        .as_ref()
        .map(|parent| format!("L{parent};"));
    if class.source.is_some()
        || !super::bootstrap::owns(&declaration.class)
        || class.definition.parent != expected_parent
    {
        return Err(invalid("constructor hierarchy differs from pinned source"));
    }
    Ok(())
}

fn run_owner(
    engine: &mut Engine,
    object: u64,
    declaration: &Declaration,
    argument: impl Into<Arguments>,
) -> Result<(), Error> {
    use super::bytecode::hash_set::linked;
    let Arguments {
        first: argument,
        second_reference,
    } = argument.into();
    if second_reference.is_some() != (declaration.descriptor == super::bootstrap::handler::PAIR) {
        return Err(invalid(
            "constructor argument count differs from descriptor",
        ));
    }
    validate_owner(engine, object, declaration)?;
    // Thread(Runnable) evaluates the default name before calling Object.<init>.
    if declaration.class == "java/lang/Thread" {
        return thread_peer::runnable(engine, object, argument.as_ref());
    }
    // LinkedHashSet(Collection) takes its capacity from the source size
    // before super(), then inserts elements in source order after super().
    let source = if declaration.class == "java/util/LinkedHashSet"
        && declaration.descriptor == "(Ljava/util/Collection;)V"
    {
        Some(linked::source(engine, object, argument.as_ref())?)
    } else {
        None
    };
    if declaration.class == "java/io/FileReader" {
        super::bootstrap::readers::file_reader(
            engine,
            object,
            &declaration.descriptor,
            argument.as_ref(),
        )?;
    } else if let Some(parent) = &declaration.parent {
        let (signature, input) = match &source {
            Some(values) => ("(IFZ)V", Some(Value::Int(linked::capacity(values.len())))),
            None => super_arguments(engine, declaration, argument.as_ref())?,
        };
        let parent = declarations()
            .iter()
            .find(|d| d.class == *parent && d.descriptor == signature)
            .ok_or_else(|| invalid("super constructor backend unavailable"))?;
        run_owner(engine, object, parent, input)?;
    }
    if let Some(values) = source {
        linked::populate(engine, object, values)?;
    } else if declaration.class == "android/os/Handler" {
        engine.initialize_handler(
            object,
            &declaration.descriptor,
            argument.as_ref(),
            second_reference,
        )?;
    } else if application::handles(&declaration.class) {
        application::initialize(engine, object, &declaration.class, argument)?;
    } else if matches!(
        declaration.class.as_str(),
        "java/io/FilterInputStream" | "java/io/FilterOutputStream"
    ) {
        filter_streams::wrap(engine, object, &declaration.class, argument.as_ref())?;
    } else if matches!(
        declaration.class.as_str(),
        "java/io/FileInputStream" | "java/io/FileOutputStream"
    ) {
        super::bootstrap::streams::file_stream(
            engine,
            object,
            &declaration.class,
            &declaration.descriptor,
            argument.as_ref(),
        )?;
    } else if declaration.class == "java/io/FileDescriptor" {
        descriptor_fields(engine, object, argument.as_ref())?;
    } else if matches!(
        declaration.class.as_str(),
        path_element::RESOURCE | path_element::NATIVE
    ) {
        path_element::initialize(engine, object, &declaration.class, argument.as_ref())?;
    } else if declaration.class == loader::CLASS {
        loader::initialize(engine, object, argument.as_ref())?;
    } else if declaration.class == "java/lang/Runtime" {
        runtime_fields(engine, object)?;
    } else if super::builder::is_builder(&declaration.class) {
        if let Some(Value::Reference(id)) = argument {
            super::builder::append_to(engine, object, &declaration.class, id)?;
        }
    } else {
        apply_body(engine, object, declaration, argument)?;
    }
    engine
        .java_instances
        .values
        .get_mut(&object)
        .unwrap()
        .constructed_owners
        .insert(declaration.class.clone());
    Ok(())
}

fn apply_body(
    engine: &mut Engine,
    object: u64,
    declaration: &Declaration,
    argument: Option<Value>,
) -> Result<(), Error> {
    match declaration.class.as_str() {
        "java/lang/Object"
        | "android/database/DefaultDatabaseErrorHandler"
        | "android/os/Process"
        | "android/net/Uri$Builder"
        | "android/app/PropertyInvalidatedCache$QueryHandler"
        | "android/os/IpcDataCache$QueryHandler"
        | "java/text/Format"
        | "java/text/DateFormat"
        | "java/lang/ref/WeakReference"
        | "java/util/Dictionary"
        | "java/util/Hashtable"
        | "java/io/FileReader"
        | "java/io/InputStream"
        | "java/io/OutputStream"
        | "java/io/FileSystem"
        | "java/lang/Number"
        | "java/util/AbstractCollection"
        | "java/util/AbstractSequentialList"
        | "java/util/AbstractQueue"
        | "java/util/AbstractSet"
        | "java/util/LinkedHashSet"
        | "java/util/concurrent/atomic/AtomicReferenceFieldUpdater"
        | "java/util/concurrent/atomic/AtomicReference"
        | loader::BOOT
        | "android/app/AppComponentFactory"
        // BroadcastReceiver.java:366–367 and LauncherApps.java:210 (implicit).
        | "android/content/BroadcastReceiver" | "android/content/pm/LauncherApps$Callback"
        | "android/util/DisplayMetrics"
        | "java/util/AbstractMap" => {} // Their source bodies have no assignments.
        "java/io/Reader" | "java/io/InputStreamReader" | "java/io/BufferedReader" =>
            super::bootstrap::readers::initialize(engine, object, &declaration.class, argument.as_ref())?,
        "java/lang/ref/Reference" => reference_fields(engine,object,argument.as_ref())?,
        super::bootstrap::read_write_lock::OWNER => super::bootstrap::read_write_lock::initialize(engine,object)?,
        "java/lang/ThreadLocal" => super::thread_local::initialize_key(engine, object)?,
        "android/graphics/Paint" | "android/text/TextPaint" => super::bootstrap::paint::instance::initialize(engine,object,&declaration.class,argument.as_ref())?,
        super::bootstrap::sqlite_database::CLOSABLE => super::bootstrap::sqlite_database::initialize_closable(engine, object)?,
        "android/os/Message" => super::bootstrap::message::construct(engine, object)?,
        "android/util/TypedValue" => assign(
            engine,
            object,
            &declaration.class,
            "changingConfigurations",
            "I",
            Value::Int(-1),
        )?,
        super::bootstrap::properties::OWNER => {
            super::bootstrap::properties::construct(engine, object, argument.as_ref())?;
        }
        super::map_lookup::MAP => concurrent_capacity(engine, object, argument.as_ref())?,
        "java/lang/AbstractStringBuilder" => {
            builder_buffer(engine, object, declaration, argument.as_ref())?;
        }
        super::bootstrap::blocking_queue::OWNER => super::bootstrap::blocking_queue::initialize(engine, object)?,
        "java/util/concurrent/CopyOnWriteArrayList" => copy_on_write_list(engine, object)?,
        "java/util/HashSet" if declaration.descriptor == "(IFZ)V" => {
            super::bytecode::hash_set::linked::initialize(engine, object, argument.as_ref())?;
        }
        "java/util/HashSet" => hash_set(engine, object, &declaration.class)?,
        "android/util/ArrayMap" => super::bootstrap::array_map::initialize_storage(engine, object, 0)?,
        super::bootstrap::intent_filter::OWNER => super::bootstrap::intent_filter::construct(engine, object, argument.as_ref())?,
        super::bootstrap::uri_matcher::OWNER => super::bootstrap::uri_matcher::construct(engine, object, argument.as_ref())?,
        "java/util/WeakHashMap" | "android/util/ArraySet" => {
            super::bootstrap::resource_collections::empty(engine, object, &declaration.class)?;
        }
        "java/util/HashMap" => hash_map(engine, object, argument.as_ref())?,
        lru_cache::OWNER => lru_cache::initialize(engine, object, argument.as_ref())?,
        "java/util/LinkedHashMap" => linked_hash_map(engine, object, &declaration.class, false)?,
        "java/lang/Boolean" => {
            let Some(value @ Value::Boolean(_)) = argument else {
                return Err(invalid("Boolean constructor requires a boolean"));
            };
            assign(engine, object, &declaration.class, "value", "Z", value)?;
        }
        "java/lang/Integer" => {
            let Some(value @ Value::Int(_)) = argument else {
                return Err(invalid("Integer constructor requires an int"));
            };
            assign(engine, object, &declaration.class, "value", "I", value)?;
        }
        owner @ ("java/util/LinkedList" | "java/util/AbstractList") => {
            let field = if owner == "java/util/LinkedList" { "size" } else { "modCount" };
            assign(engine, object, owner, field, "I", Value::Int(0))?;
        }
        super::bootstrap::json_object::OWNER => super::bootstrap::json_object::construct(engine, object)?,
        super::json_array::OWNER => super::json_array::initialize(engine, object, &declaration.descriptor, argument.as_ref())?,
        "java/util/ArrayList" => {
            array_list_storage(engine, object, declaration, argument.as_ref())?;
        }
        super::bootstrap::provider::OWNER => super::bootstrap::provider::initialize(engine, object)?,
        "android/util/SparseArray" | "android/util/SparseBooleanArray" => sparse_array_zero(engine, object, &declaration.class)?,
        "java/util/concurrent/atomic/AtomicInteger"
        | "java/util/concurrent/atomic/AtomicBoolean" => {
            atomic_value(engine, object, declaration, argument.as_ref())?;
        }
        _ => return Err(invalid("constructor body backend unavailable")),
    }
    Ok(())
}

// ArrayList.java:161-177. The no-arg and zero-capacity constructors share two
// distinct empty arrays; keeping their identity apart is what makes a later
// grow() pick 10 for one and 1 for the other.
fn array_list_storage(
    engine: &mut Engine,
    object: u64,
    declaration: &Declaration,
    argument: Option<&Value>,
) -> Result<(), Error> {
    const ARRAY: &str = "[Ljava/lang/Object;";
    let shared = match (declaration.descriptor.as_str(), argument) {
        ("(Ljava/util/Collection;)V", Some(Value::Reference(source))) => {
            return super::array_list::initialize_from_collection(engine, object, *source);
        }
        ("()V", None) => "DEFAULTCAPACITY_EMPTY_ELEMENTDATA",
        ("(I)V", Some(Value::Int(0))) => "EMPTY_ELEMENTDATA",
        ("(I)V", Some(Value::Int(capacity))) if *capacity > 0 => {
            let data = super::arrays::allocate(engine, &declaration.class, ARRAY, *capacity)?;
            return assign(
                engine,
                object,
                &declaration.class,
                "elementData",
                ARRAY,
                Value::Reference(data),
            );
        }
        // Never take the magnitude of a negative capacity: the message has to
        // carry the signed value the guest passed.
        ("(I)V", Some(Value::Int(capacity))) => {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_with_message(
                    engine,
                    &format!("Illegal Capacity: {capacity}"),
                )?,
            })
        }
        _ => return Err(invalid("invalid ArrayList constructor argument")),
    };
    let Some(Value::Reference(data)) = engine.java_methods.classes[&declaration.class]
        .fields
        .get(&(shared.into(), ARRAY.into()))
        .cloned()
    else {
        return Err(invalid("ArrayList shared array field unavailable"));
    };
    assign(
        engine,
        object,
        &declaration.class,
        "elementData",
        ARRAY,
        Value::Reference(data),
    )
}
// HashMap.java:376–381,444–478. Keep the table null until the first put.
fn hash_map(e: &mut Engine, id: u64, arg: Option<&Value>) -> Result<(), Error> {
    let owner = "java/util/HashMap";
    let threshold = match arg {
        None => None,
        Some(&Value::Int(cap)) if cap < 0 => {
            return Err(Error::UncaughtJavaException {
                object: throwable::argument_with_message(
                    e,
                    &format!("Illegal initial capacity: {cap}"),
                )?,
            })
        }
        Some(&Value::Int(cap)) => Some((cap.min(1 << 30) as u32).next_power_of_two() as i32),
        _ => return Err(invalid("expected HashMap capacity")),
    };
    assign(
        e,
        id,
        owner,
        "loadFactor",
        "F",
        Value::FloatBits(0.75_f32.to_bits()),
    )?;
    if let Some(n) = threshold {
        assign(e, id, owner, "threshold", "I", Value::Int(n))?;
    }
    Ok(())
}

// LinkedHashMap.java:472–475,484–487.
fn linked_hash_map(
    engine: &mut Engine,
    object: u64,
    owner: &str,
    access_order: bool,
) -> Result<(), Error> {
    assign(engine, object, owner, "putMode", "I", Value::Int(0))?;
    assign(
        engine,
        object,
        owner,
        "accessOrder",
        "Z",
        Value::Boolean(access_order),
    )
}

// ConcurrentHashMap.java:704–706,841–843,892–902. The JVM divides as
// float first, then promotes the result to double before adding one.
fn concurrent_capacity(e: &mut Engine, id: u64, argument: Option<&Value>) -> Result<(), Error> {
    let capacity = match argument {
        None => return Ok(()),
        Some(Value::Int(n)) if *n < 0 => {
            return Err(Error::UncaughtJavaException {
                object: throwable::from_reference(e, "java/lang/IllegalArgumentException", 0)?,
            })
        }
        Some(Value::Int(n)) => (*n).max(1),
        _ => return Err(invalid("expected integer map capacity")),
    };
    #[allow(clippy::cast_precision_loss)] // Java long-to-float conversion is intentionally lossy.
    let size = (1.0 + f64::from(capacity as f32 / 0.75_f32)) as u32;
    let control = size.min(1 << 30).next_power_of_two();
    assign(
        e,
        id,
        super::map_lookup::MAP,
        "sizeCtl",
        "I",
        Value::Int(control as i32),
    )
}

pub(in crate::java) fn hash_set(e: &mut Engine, id: u64, owner: &str) -> Result<(), Error> {
    // libcore's `HashSet()` allocates a backing `HashMap`; the elements live in
    // that map's node table. This engine models the element identity itself, so
    // only the backing map is published here and the element order is kept
    // beside the instance rather than in a field.
    let ty = "Ljava/util/HashMap;";
    let map = super::bootstrap::new_default(e, owner, ty)?;
    assign(e, id, owner, "map", ty, Value::Reference(map))
}

// Reference.java:223–230. The one-argument constructor delegates with a
// null queue. The referent is a volatile instance field on Reference.
fn reference_fields(e: &mut Engine, object: u64, arg: Option<&Value>) -> Result<(), Error> {
    use super::fields::{self, Operand};
    const OWNER: &str = "java/lang/ref/Reference";
    let Some(Value::Reference(id)) = arg else {
        return Err(invalid("missing reference constructor argument"));
    };
    fields::write_instance(
        e,
        OWNER,
        "<init>",
        &droidvm_apk::dex::MemberReference {
            owner: format!("L{OWNER};"),
            name: "referent".into(),
            descriptor: "Ljava/lang/Object;".into(),
        },
        2,
        object,
        Operand::Reference(*id),
    )?;
    assign(
        e,
        object,
        OWNER,
        "queue",
        "Ljava/lang/ref/ReferenceQueue;",
        Value::Reference(0),
    )
}

fn copy_on_write_list(e: &mut Engine, object: u64) -> Result<(), Error> {
    use super::fields::{self, Operand};
    use droidvm_apk::dex::MemberReference;
    let owner = "java/util/concurrent/CopyOnWriteArrayList";
    let lock = super::bootstrap::new_default(e, owner, "Ljava/lang/Object;")?;
    assign(
        e,
        object,
        owner,
        "lock",
        "Ljava/lang/Object;",
        Value::Reference(lock),
    )?;
    let ty = "[Ljava/lang/Object;";
    let array = super::arrays::allocate(e, owner, ty, 0)?;
    fields::write_instance(
        e,
        owner,
        "setArray",
        &MemberReference {
            owner: format!("L{owner};"),
            name: "array".into(),
            descriptor: ty.into(),
        },
        2,
        object,
        Operand::Reference(array),
    )
}

fn atomic_value(
    engine: &mut Engine,
    object: u64,
    declaration: &Declaration,
    argument: Option<&Value>,
) -> Result<(), Error> {
    let value = match (declaration.descriptor.as_str(), argument) {
        ("()V", None) | ("(Z)V", Some(Value::Boolean(false))) => return Ok(()),
        ("(Z)V", Some(Value::Boolean(true))) => 1,
        ("(I)V", Some(Value::Int(value))) => *value as u32,
        _ => return Err(invalid("invalid atomic constructor argument")),
    };
    super::fields::write_instance(
        engine,
        &declaration.class,
        "<init>",
        &droidvm_apk::dex::MemberReference {
            owner: format!("L{};", declaration.class),
            name: "value".into(),
            descriptor: "I".into(),
        },
        0,
        object,
        super::fields::Operand::Word(value),
    )
}

fn builder_buffer(
    engine: &mut Engine,
    object: u64,
    declaration: &Declaration,
    argument: Option<&Value>,
) -> Result<(), Error> {
    let Some(Value::Int(capacity)) = argument else {
        return Err(invalid("missing builder capacity"));
    };
    let array = super::arrays::allocate(engine, &declaration.class, "[B", *capacity)?;
    assign(
        engine,
        object,
        &declaration.class,
        "value",
        "[B",
        Value::Reference(array),
    )?;
    assign(
        engine,
        object,
        &declaration.class,
        "coder",
        "B",
        Value::Byte(0),
    )?;
    Ok(())
}

// Android 16 SparseBooleanArray.java:52–71,345–349. Both no-arg
// constructors delegate to zero capacity and share EmptyArray storage.
fn sparse_array_zero(engine: &mut Engine, object: u64, owner: &str) -> Result<(), Error> {
    let (values, ty) = if owner == "android/util/SparseArray" {
        assign(engine, object, owner, "mGarbage", "Z", Value::Int(0))?;
        ("OBJECT", "[Ljava/lang/Object;")
    } else {
        ("BOOLEAN", "[Z")
    };
    super::classes::initialize_engine(engine, "libcore/util/EmptyArray", engine.current_tid)?;
    for (field, shared, descriptor) in [("mKeys", "INT", "[I"), ("mValues", values, ty)] {
        let Some(&Value::Reference(id)) = engine.java_methods.classes["libcore/util/EmptyArray"]
            .fields
            .get(&(shared.into(), descriptor.into()))
        else {
            return Err(invalid("EmptyArray shared field unavailable"));
        };
        if super::arrays::descriptor(engine, id) != Some(descriptor)
            || super::arrays::length(engine, id)? != 0
        {
            return Err(invalid("expected typed empty sparse array storage"));
        }
        assign(
            engine,
            object,
            owner,
            field,
            descriptor,
            Value::Reference(id),
        )?;
    }
    assign(engine, object, owner, "mSize", "I", Value::Int(0))
}

/// Internal bootstrap constructors may run recursively during their own
/// class initialization. This is not an entry point for guest invoke-direct.
pub(super) fn bootstrap(
    engine: &mut Engine,
    object: u64,
    owner: &str,
    fields: &[(&str, &str, Value)],
) -> Result<(), Error> {
    use super::classes::State;
    let class = engine
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| invalid("internal constructor class unavailable"))?;
    let instance = engine
        .java_instances
        .values
        .get(&object)
        .ok_or_else(|| invalid("internal constructor receiver unavailable"))?;
    if !super::bootstrap::owns(owner)
        || class.source.is_some()
        || class.definition.name != format!("L{owner};")
        || instance.class != owner
        || instance.construction != Construction::Allocated
        || (class.state != State::Initialized
            && class.state != State::Initializing(engine.current_tid))
    {
        return Err(invalid("invalid bootstrap constructor owner or state"));
    }
    let parent = bootstrap_parent(engine, object, owner, fields)?;
    if class.definition.parent.as_deref() != Some(format!("L{parent};").as_str())
        || engine
            .java_methods
            .classes
            .get(parent)
            .is_none_or(|p| p.state != State::Initialized)
    {
        return Err(invalid("bootstrap superclass differs from constructor"));
    }
    let parent = declarations()
        .iter()
        .find(|d| d.class == parent && d.descriptor == "()V")
        .ok_or_else(|| invalid("bootstrap parent constructor unavailable"))?;
    let instance = engine.java_instances.values.get_mut(&object).unwrap();
    instance.construction = Construction::Running(engine.current_tid);
    instance.constructed_owners.clear();
    let result = (|| {
        run_owner(engine, object, parent, None)?;
        for (name, descriptor, value) in fields {
            assign(engine, object, owner, name, descriptor, value.clone())?;
        }
        Ok(())
    })();
    let instance = engine.java_instances.values.get_mut(&object).unwrap();
    instance.construction = if result.is_ok() {
        instance.constructed_owners.insert(owner.into());
        Construction::Complete
    } else {
        Construction::Allocated
    };
    result
}

fn bootstrap_parent(
    engine: &Engine,
    object: u64,
    owner: &str,
    fields: &[(&str, &str, Value)],
) -> Result<&'static str, Error> {
    let parent = match (owner, fields) {
        (
            "java/io/File",
            [("path", "Ljava/lang/String;", Value::Reference(path)), ("prefixLength", "I", Value::Int(0 | 1))],
        ) if crate::strings::is_string(engine, *path) => "java/lang/Object",
        // AccessController.getContext passes a null ProtectionDomain[].
        // The Android 16 constructor only delegates to Object.
        (
            "java/security/AccessControlContext"
            | "jdk/internal/misc/Unsafe"
            | "android/app/AppComponentFactory"
            | "java/io/FileDescriptor$1"
            | "java/lang/JavaLangAccess"
            | "android/text/TextUtils$1"
            | "android/util/Log$1"
            | "java/lang/String$CaseInsensitiveComparator",
            [],
        )
        | ("java/lang/ThreadLocal", [("threadLocalHashCode", "I", Value::Int(_))])
        | ("android/os/Environment$UserEnvironment", [("mUserId", "I", Value::Int(_))]) => {
            "java/lang/Object"
        }
        (
            "java/lang/invoke/MethodHandles$Lookup",
            [("lookupClass", "Ljava/lang/Class;", Value::Reference(mirror)), ("allowedModes", "I", Value::Int(1 | 15))],
        ) if super::types::is_mirror(engine, *mirror) => "java/lang/Object",
        (
            "java/lang/StackTraceElement",
            [("declaringClass", "Ljava/lang/String;", Value::Reference(class)), ("methodName", "Ljava/lang/String;", Value::Reference(method)), ("fileName", "Ljava/lang/String;", Value::Reference(file)), ("lineNumber", "I", Value::Int(_))],
        ) if crate::strings::is_string(engine, *class)
            && crate::strings::is_string(engine, *method)
            && (*file == 0 || crate::strings::is_string(engine, *file)) =>
        {
            "java/lang/Object"
        }
        (
            "java/io/ObjectStreamField",
            [("name", "Ljava/lang/String;", Value::Reference(name)), ("type", "Ljava/lang/Class;", Value::Reference(ty)), ("unshared", "Z", Value::Boolean(false)), ("field", "Ljava/lang/reflect/Field;", Value::Reference(0)), ("signature", "Ljava/lang/String;", Value::Reference(0))],
        ) if crate::strings::is_string(engine, *name) && super::types::is_mirror(engine, *ty) => {
            "java/lang/Object"
        }
        (
            "java/lang/ThreadGroup",
            [("name", "Ljava/lang/String;", Value::Reference(name)), ("maxPriority", "I", Value::Int(10)), ("daemon", "Z", Value::Boolean(false)), ("parent", "Ljava/lang/ThreadGroup;", Value::Reference(parent))],
        ) if crate::strings::is_string(engine, *name)
            && (*parent == 0
                || engine
                    .java_instances
                    .values
                    .get(parent)
                    .is_some_and(|group| {
                        group.class == owner && group.construction == Construction::Complete
                    })) =>
        {
            "java/lang/Object"
        }
        ("java/util/HashMap", [("loadFactor", "F", Value::FloatBits(bits))])
            if *bits == 0.75_f32.to_bits() =>
        {
            "java/util/AbstractMap"
        }
        ("java/util/Collections$EmptySet", []) => "java/util/AbstractSet",
        ("java/util/Collections$EmptyList", []) => "java/util/AbstractList",
        (
            loader::SYNC,
            [("m", loader::MAP, Value::Reference(id)), ("mutex", "Ljava/lang/Object;", Value::Reference(mutex))],
        ) if *mutex == object
            && engine.java_instances.values.get(id).is_some_and(|m| {
                m.class == "java/util/HashMap" && m.construction == Construction::Complete
            }) =>
        {
            "java/lang/Object"
        }
        (super::bootstrap::reference_updater::IMPL, values)
            if super::bootstrap::reference_updater::valid_binding(engine, values) =>
        {
            "java/util/concurrent/atomic/AtomicReferenceFieldUpdater"
        }
        ("java/util/Collections$EmptyMap", []) => "java/util/AbstractMap",
        _ => return Err(invalid("unsupported internal bootstrap constructor")),
    };
    Ok(parent)
}

/// Internal `RuntimePermission(String)` path for `Thread.<clinit>`.
/// Android `BasicPermission` discards the supplied name and calls `Permission("")`.
pub(super) fn runtime_permission(engine: &mut Engine, object: u64, name: u64) -> Result<(), Error> {
    const RUNTIME: &str = "java/lang/RuntimePermission";
    const BASIC: &str = "java/security/BasicPermission";
    const BASE: &str = "java/security/Permission";
    if !crate::strings::is_string(engine, name)
        || !engine
            .java_instances
            .values
            .get(&object)
            .is_some_and(|instance| {
                instance.class == RUNTIME && instance.construction == Construction::Allocated
            })
    {
        return Err(invalid("invalid RuntimePermission receiver or name"));
    }
    for (owner, parent) in [(RUNTIME, BASIC), (BASIC, BASE), (BASE, "java/lang/Object")] {
        let class = engine
            .java_methods
            .classes
            .get(owner)
            .ok_or_else(|| invalid("missing permission class"))?;
        if class.source.is_some()
            || !super::bootstrap::owns(owner)
            || class.state != super::classes::State::Initialized
            || class.definition.parent != Some(format!("L{parent};"))
        {
            return Err(invalid(
                "permission constructor hierarchy or state mismatch",
            ));
        }
    }
    let parent = declarations()
        .iter()
        .find(|d| d.class == "java/lang/Object" && d.descriptor == "()V")
        .ok_or_else(|| invalid("Object constructor unavailable"))?;
    let empty = engine.intern_utf16_string(&[])?;
    let instance = engine.java_instances.values.get_mut(&object).unwrap();
    instance.construction = Construction::Running(engine.current_tid);
    instance.constructed_owners.clear();
    let result = run_owner(engine, object, parent, None).and_then(|()| {
        assign(
            engine,
            object,
            BASE,
            "name",
            "Ljava/lang/String;",
            Value::Reference(empty),
        )
    });
    let instance = engine.java_instances.values.get_mut(&object).unwrap();
    instance.construction = if result.is_ok() {
        instance
            .constructed_owners
            .extend([BASE, BASIC, RUNTIME].map(String::from));
        Construction::Complete
    } else {
        Construction::Allocated
    };
    result
}

const HANDLE: &str = "java/lang/invoke/FieldVarHandle";
const BASE: &str = "java/lang/invoke/VarHandle";

fn validate_handle(
    engine: &Engine,
    object: u64,
    resolved: &super::field_lookup::Resolved,
) -> Result<(), Error> {
    use super::classes::State;
    for (owner, parent) in [(HANDLE, BASE), (BASE, "java/lang/Object")] {
        let class = engine
            .java_methods
            .classes
            .get(owner)
            .ok_or_else(|| invalid("missing VarHandle class"))?;
        if class.state != State::Initialized
            || class.source.is_some()
            || !super::bootstrap::owns(owner)
            || class.definition.parent.as_deref() != Some(format!("L{parent};").as_str())
        {
            return Err(invalid("unexpected VarHandle hierarchy or state"));
        }
    }
    let instance = engine
        .java_instances
        .values
        .get(&object)
        .ok_or_else(|| invalid("missing FieldVarHandle receiver"))?;
    if instance.class != HANDLE
        || instance.construction != Construction::Allocated
        || !super::types::is_mirror(engine, resolved.coordinate)
        || !super::types::is_mirror(engine, resolved.var_type)
        || engine.classes.get(&resolved.owner) != Some(&resolved.coordinate)
        || engine.java_methods.field_handles.contains_key(&object)
        || !engine
            .java_methods
            .classes
            .get(&resolved.owner)
            .is_some_and(|class| {
                class.definition.fields.iter().any(|field| {
                    !field.is_static
                        && field.name == resolved.name
                        && field.descriptor == resolved.descriptor
                        && field.access_flags == resolved.access_flags
                })
            })
    {
        return Err(invalid(
            "invalid FieldVarHandle target or construction state",
        ));
    }
    Ok(())
}

/// Construct `FieldVarHandle` through `Object` and the one-coordinate
/// `VarHandle` constructor. The field binding lives in the VM.
pub(super) fn construct_field_handle(
    engine: &mut Engine,
    object: u64,
    resolved: super::field_lookup::Resolved,
) -> Result<(), Error> {
    const CLASS: &str = "Ljava/lang/Class;";
    validate_handle(engine, object, &resolved)?;
    let root = declarations()
        .iter()
        .find(|d| d.class == "java/lang/Object" && d.descriptor == "()V")
        .ok_or_else(|| invalid("Object constructor unavailable"))?;
    let instance = engine.java_instances.values.get_mut(&object).unwrap();
    instance.construction = Construction::Running(engine.current_tid);
    instance.constructed_owners.clear();
    let result = (|| {
        run_owner(engine, object, root, None)?;
        assign(
            engine,
            object,
            BASE,
            "varType",
            CLASS,
            Value::Reference(resolved.var_type),
        )?;
        assign(
            engine,
            object,
            BASE,
            "coordinateType0",
            CLASS,
            Value::Reference(resolved.coordinate),
        )?;
        assign(
            engine,
            object,
            BASE,
            "coordinateType1",
            CLASS,
            Value::Reference(0),
        )?;
        assign(
            engine,
            object,
            BASE,
            "accessModesBitMask",
            "I",
            Value::Int(
                i32::try_from(resolved.access_modes)
                    .map_err(|_| invalid("invalid VarHandle mode mask"))?,
            ),
        )?;
        let instance = engine.java_instances.values.get_mut(&object).unwrap();
        instance.constructed_owners.insert(BASE.into());
        // The Rust VM has no ART field address. Remove the zero-initialized raw
        // slot so normal field access cannot observe it as a valid pointer.
        instance
            .fields
            .remove(&(HANDLE.into(), "artField".into(), "J".into()))
            .ok_or_else(|| invalid("missing FieldVarHandle field binding"))?;
        engine.java_methods.field_handles.insert(object, resolved);
        instance.constructed_owners.insert(HANDLE.into());
        Ok(())
    })();
    let instance = engine.java_instances.values.get_mut(&object).unwrap();
    instance.construction = if result.is_ok() {
        Construction::Complete
    } else {
        Construction::Allocated
    };
    result
}

pub(super) fn invoke(
    engine: &mut Engine,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
) -> Result<bool, Error> {
    invoke_with_boolean(engine, target, receiver, None)
}

pub(super) fn invoke_with_boolean(
    engine: &mut Engine,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
    boolean: Option<bool>,
) -> Result<bool, Error> {
    invoke_argument(engine, target, receiver, boolean.map(Value::Boolean))
}

pub(super) fn invoke_with_int(
    engine: &mut Engine,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
    value: i32,
) -> Result<bool, Error> {
    invoke_argument(engine, target, receiver, Some(Value::Int(value)))
}

pub(super) fn string_argument(
    e: &mut Engine,
    owner: &str,
    receiver: u64,
    input: u64,
) -> Result<(), Error> {
    if owner == "java/io/File" {
        return super::file::initialize(e, receiver, input);
    }
    let target = droidvm_apk::dex::MemberReference {
        owner: format!("L{owner};"),
        name: "<init>".into(),
        descriptor: "(Ljava/lang/String;)V".into(),
    };
    if !matches!(
        owner,
        super::builder::OWNER
            | super::builder::BUFFER
            | super::json_array::OWNER
            | super::bootstrap::intent_filter::OWNER
            | "java/io/FileInputStream"
            | "java/io/FileReader"
    ) || !invoke_argument(e, &target, receiver, Some(Value::Reference(input)))?
    {
        return Err(invalid("unknown String constructor target"));
    }
    Ok(())
}

// Android 16 Runtime.java:68, 76, 104 and 1105. Only the class initializer
// may invoke this private constructor through the bootstrap path.
pub(super) fn runtime(engine: &mut Engine, receiver: u64) -> Result<(), Error> {
    private_initializer(engine, receiver, "java/lang/Runtime", "()V", None)
}

pub(super) fn standard_descriptor(e: &mut Engine, id: u64, fd: i32) -> Result<(), Error> {
    private_initializer(
        e,
        id,
        "java/io/FileDescriptor",
        "(I)V",
        Some(Value::Int(fd)),
    )
}

fn private_initializer(
    engine: &mut Engine,
    receiver: u64,
    owner: &str,
    signature: &str,
    arg: Option<Value>,
) -> Result<(), Error> {
    let declaration = declarations()
        .iter()
        .find(|d| d.class == owner && d.descriptor == signature && d.access_flags == 2)
        .ok_or_else(|| invalid("bootstrap private constructor unavailable"))?;
    if engine
        .java_methods
        .classes
        .get(owner)
        .is_none_or(|class| class.state != super::classes::State::Initializing(engine.current_tid))
        || engine
            .java_instances
            .values
            .get(&receiver)
            .is_none_or(|instance| {
                instance.class != owner || instance.construction != Construction::Allocated
            })
    {
        return Err(invalid("invalid bootstrap constructor receiver or thread"));
    }
    construct_allocated(engine, receiver, declaration, arg)
}

fn descriptor_fields(e: &mut Engine, object: u64, arg: Option<&Value>) -> Result<(), Error> {
    const FD: &str = "java/io/FileDescriptor";
    let lock = super::bootstrap::new_default(e, FD, "Ljava/lang/Object;")?;
    assign(
        e,
        object,
        FD,
        "releaseLock",
        "Ljava/lang/Object;",
        Value::Reference(lock),
    )?;
    let fd = match arg {
        None => -1,
        Some(Value::Int(fd)) => *fd,
        _ => return Err(invalid("invalid descriptor argument")),
    };
    assign(e, object, FD, "descriptor", "I", Value::Int(fd))?;
    if arg.is_some() {
        // FileDescriptor_md.c tests O_APPEND even on F_GETFL failure (-1).
        let append = super::file_descriptor::append(e, fd);
        assign(e, object, FD, "append", "Z", Value::Boolean(append))?;
    }
    Ok(())
}

fn runtime_fields(e: &mut Engine, object: u64) -> Result<(), Error> {
    use super::fields::{self, Operand};
    use droidvm_apk::dex::MemberReference;
    let list = MemberReference {
        owner: "Ljava/util/ArrayList;".into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    let owner = "java/lang/Runtime";
    let hooks = super::instances::allocate(e, owner, &list.owner)?;
    if !invoke(e, &list, hooks)? {
        return Err(invalid(
            "Runtime shutdown hook list constructor unavailable",
        ));
    }
    for (name, descriptor, value) in [
        ("shutdownHooks", "Ljava/util/List;", hooks),
        ("mLibPaths", "[Ljava/lang/String;", 0),
    ] {
        fields::write_instance(
            e,
            owner,
            "<init>",
            &MemberReference {
                owner: "Ljava/lang/Runtime;".into(),
                name: name.into(),
                descriptor: descriptor.into(),
            },
            2,
            object,
            Operand::Reference(value),
        )?;
    }
    Ok(())
}

pub(super) fn invoke_argument(
    engine: &mut Engine,
    target: &droidvm_apk::dex::MemberReference,
    receiver: u64,
    argument: impl Into<Arguments>,
) -> Result<bool, Error> {
    if target.name != "<init>" {
        return Ok(false);
    }
    super::validate_lookup(&target.name, &target.descriptor, false)?;
    let owner = super::classes::name(&target.owner)?;
    let Some(declaration) = declarations()
        .iter()
        .find(|candidate| candidate.class == owner && candidate.descriptor == target.descriptor)
    else {
        return Ok(false);
    };
    let argument = argument.into();
    if !matches!(
        (declaration.descriptor.as_str(), &argument.first),
        ("()V", None)
            | ("(Z)V", Some(Value::Boolean(_)))
            | ("(I)V", Some(Value::Int(_)))
            | (
                "(Ljava/lang/String;)V"
                    | "(Ljava/lang/Object;)V"
                    | "(Ljava/lang/Runnable;)V"
                    | "(Ljava/io/File;)V"
                    | "(Ljava/io/FileDescriptor;)V"
                    | "(Ljava/io/OutputStream;)V"
                    | "(Ljava/io/InputStream;)V"
                    | "(Ljava/io/Reader;)V"
                    | "(Ljava/util/Collection;)V"
                    | "(Ljava/util/Properties;)V"
                    | "(Landroid/os/Looper;)V"
                    | "(Landroid/os/Handler$Callback;)V"
                    | super::bootstrap::handler::PAIR
                    | application::WRAPPER_CTOR,
                Some(Value::Reference(_))
            )
    ) {
        return Err(invalid("constructor arguments differ from descriptor"));
    }
    // Protected base constructors are entered only through the verified super chain.
    if declaration.access_flags & 1 == 0 {
        return Err(invalid(
            "direct entry to protected base constructor is unsupported",
        ));
    }
    let instance = engine
        .java_instances
        .values
        .get(&receiver)
        .ok_or_else(|| invalid("constructor receiver is not a typed instance"))?;
    if instance.class != owner || instance.construction != Construction::Allocated {
        return Err(invalid(
            "constructor receiver class or construction state mismatch",
        ));
    }
    // A class initializer can construct its own instances (e.g. Boolean.TRUE).
    // Only its initializing thread may enter before initialization completes.
    let state = engine.java_methods.classes[&owner].state;
    if state != super::classes::State::Initialized
        && state != super::classes::State::Initializing(engine.current_tid)
    {
        return Err(invalid("constructor class initialization is incomplete"));
    }
    construct_allocated(engine, receiver, declaration, argument).map(|()| true)
}

fn construct_allocated(
    engine: &mut Engine,
    receiver: u64,
    declaration: &Declaration,
    argument: impl Into<Arguments>,
) -> Result<(), Error> {
    let instance = engine.java_instances.values.get_mut(&receiver).unwrap();
    instance.construction = Construction::Running(engine.current_tid);
    instance.constructed_owners.clear();
    let result = run_owner(engine, receiver, declaration, argument);
    let instance = engine.java_instances.values.get_mut(&receiver).unwrap();
    instance.construction = match &result {
        Ok(()) => Construction::Complete,
        Err(Error::UncaughtJavaException { .. }) => Construction::Failed,
        Err(_) => Construction::Allocated,
    };
    result
}

#[cfg(test)]
mod integer_tests;

#[cfg(test)]
mod tests {
    use super::*;
    fn target(owner: &str) -> droidvm_apk::dex::MemberReference {
        droidvm_apk::dex::MemberReference {
            owner: format!("L{owner};"),
            name: "<init>".into(),
            descriptor: "()V".into(),
        }
    }
    #[test]
    fn default_database_error_handler_has_only_an_interned_tag_and_no_corruption_body() {
        use crate::java::{assignability, bootstrap, classes::State, linking};
        let owner = "android/database/DefaultDatabaseErrorHandler";
        let interface = "Landroid/database/DatabaseErrorHandler;";
        let mut e = Engine::new().unwrap();
        let ctor = target(owner);
        let first = bootstrap::new_default(&mut e, owner, &ctor.owner).unwrap();
        let second = bootstrap::new_default(&mut e, owner, &ctor.owner).unwrap();
        assert_ne!(first, second);
        assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
        let tag = e
            .intern_utf16_string(
                &"DefaultDatabaseErrorHandler"
                    .encode_utf16()
                    .collect::<Vec<_>>(),
            )
            .unwrap();
        assert_eq!(
            e.java_methods.classes[owner].fields[&("TAG".into(), "Ljava/lang/String;".into())],
            Value::Reference(tag)
        );
        for id in [first, second] {
            assert!(assignability::reference(&mut e, id, interface).unwrap());
            let obj = &e.java_instances.values[&id];
            assert_eq!(obj.construction, Construction::Complete);
            assert!(obj
                .fields
                .keys()
                .all(|(class, _, _)| class == "java/lang/Object"));
            assert!(obj.constructed_owners.contains(owner));
            assert!(obj.constructed_owners.contains("java/lang/Object"));
            assert!(invoke(&mut e, &ctor, id).is_err());
        }
        let callback = droidvm_apk::dex::MemberReference {
            owner: ctor.owner,
            name: "onCorruption".into(),
            descriptor: "(Landroid/database/sqlite/SQLiteDatabase;)V".into(),
        };
        assert!(matches!(
            linking::virtual_method(&mut e, owner, &callback, first, linking::Dispatch::Virtual),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }

    #[test]
    fn builders_have_independent_compact_arrays_after_parent_initialization() {
        use crate::java::{arrays, instances};
        let sb = "java/lang/StringBuilder";
        let base = "java/lang/AbstractStringBuilder";
        let mut e = Engine::new().unwrap();
        let mut ids = std::collections::HashSet::new();
        for _ in 0..2 {
            let ctor = target(sb);
            let id = instances::allocate(&mut e, sb, &ctor.owner).unwrap();
            assert!(invoke(&mut e, &ctor, id).unwrap());
            let obj = &e.java_instances.values[&id];
            assert!(obj.constructed_owners.contains(base));
            assert_eq!(obj.construction, Construction::Complete);
            let field = |n: &str, d: &str| &obj.fields[&(base.into(), n.into(), d.into())];
            assert_eq!(field("count", "I"), &Value::Int(0));
            assert_eq!(field("coder", "B"), &Value::Byte(0));
            let Value::Reference(array) = field("value", "[B") else {
                panic!()
            };
            assert!(ids.insert(*array));
            assert_eq!(arrays::primitive_bytes(&e, *array).unwrap(), [0; 16]);
        }
        let Value::Reference(empty) =
            e.java_methods.classes[base].fields[&("EMPTYVALUE".into(), "[B".into())]
        else {
            panic!()
        };
        assert_eq!(arrays::length(&e, empty).unwrap(), 0);
        assert_eq!(
            e.java_methods.classes[sb].fields[&("serialVersionUID".into(), "J".into())],
            Value::Long(4_383_685_877_147_921_099)
        );
    }
    #[test]
    fn copy_on_write_lists_have_independent_locks_and_empty_arrays() {
        let mut e = Engine::new().unwrap();
        let owner = "java/util/concurrent/CopyOnWriteArrayList";
        let ctor = target(owner);
        let mut seen = std::collections::HashSet::new();
        for _ in 0..3 {
            let id = crate::java::instances::allocate(&mut e, owner, &ctor.owner).unwrap();
            assert!(invoke(&mut e, &ctor, id).unwrap());
            let instance = &e.java_instances.values[&id];
            let get = |name: &str, ty: &str| {
                let Value::Reference(value) =
                    instance.fields[&(owner.into(), name.into(), ty.into())]
                else {
                    panic!()
                };
                value
            };
            let lock = get("lock", "Ljava/lang/Object;");
            let array = get("array", "[Ljava/lang/Object;");
            assert!(seen.insert(lock) && seen.insert(array));
            assert_eq!(
                e.java_instances.values[&lock].construction,
                Construction::Complete
            );
            assert_eq!(crate::java::arrays::length(&e, array).unwrap(), 0);
        }
    }
    #[test]
    fn default_sets_have_distinct_lazy_backing_maps() {
        let mut e = Engine::new().unwrap();
        let owner = "java/util/HashSet";
        let ctor = target(owner);
        let mut previous = 0;
        for _ in 0..2 {
            let id = crate::java::instances::allocate(&mut e, owner, &ctor.owner).unwrap();
            assert!(invoke(&mut e, &ctor, id).unwrap());
            let set = &e.java_instances.values[&id];
            assert_eq!(set.construction, Construction::Complete);
            for parent in [
                "java/util/AbstractSet",
                "java/util/AbstractCollection",
                "java/lang/Object",
            ] {
                assert!(set.constructed_owners.contains(parent));
            }
            let Value::Reference(map) =
                set.fields[&(owner.into(), "map".into(), "Ljava/util/HashMap;".into())]
            else {
                panic!()
            };
            assert_ne!(map, previous);
            previous = map;
            let m = &e.java_instances.values[&map];
            assert_eq!(m.construction, Construction::Complete);
            assert_eq!(
                m.fields[&("java/util/HashMap".into(), "threshold".into(), "I".into())],
                Value::Int(0)
            );
            assert_eq!(
                m.fields[&(
                    "java/util/HashMap".into(),
                    "table".into(),
                    "[Ljava/util/HashMap$Node;".into()
                )],
                Value::Reference(0)
            );
        }
    }
    #[test]
    fn map_capacity_rounds_before_first_insertion_and_rejects_negative_sizes() {
        use crate::java::instances;
        let mut e = Engine::new().unwrap();
        let base = "java/util/HashMap";
        for owner in [base, "java/util/LinkedHashMap"] {
            let mut ctor = target(owner);
            ctor.descriptor = "(I)V".into();
            for (cap, expected) in [
                (0, 1),
                (1, 1),
                (3, 4),
                (16, 16),
                (17, 32),
                (i32::MAX, 1 << 30),
            ] {
                let id = instances::allocate(&mut e, owner, &ctor.owner).unwrap();
                assert!(invoke_with_int(&mut e, &ctor, id, cap).unwrap());
                let map = &e.java_instances.values[&id];
                assert_eq!(map.construction, Construction::Complete);
                let get =
                    |key: &str, ty: &str| map.fields[&(base.into(), key.into(), ty.into())].clone();
                assert_eq!(get("threshold", "I"), Value::Int(expected));
                assert_eq!(get("loadFactor", "F"), Value::FloatBits(0.75f32.to_bits()));
                assert_eq!(
                    get("table", "[Ljava/util/HashMap$Node;"),
                    Value::Reference(0)
                );
                if owner != base {
                    assert_eq!(
                        map.fields[&(owner.into(), "accessOrder".into(), "Z".into())],
                        Value::Boolean(false)
                    );
                }
            }
            let id = instances::allocate(&mut e, owner, &ctor.owner).unwrap();
            let Err(Error::UncaughtJavaException { object }) =
                invoke_with_int(&mut e, &ctor, id, -1)
            else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/IllegalArgumentException"
            );
            assert_eq!(
                e.java_instances.values[&id].construction,
                Construction::Failed
            );
            assert!(invoke_with_int(&mut e, &ctor, id, 1).is_err());
        }
    }

    #[test]
    fn empty_map_constructors_keep_buckets_lazy_and_use_insertion_order() {
        use crate::java::{classes::State, instances};
        for owner in ["java/util/HashMap", "java/util/LinkedHashMap"] {
            let mut e = Engine::new().unwrap();
            let target = target(owner);
            let object = instances::allocate(&mut e, owner, &target.owner).unwrap();
            assert!(invoke(&mut e, &target, object).unwrap());
            let instance = &e.java_instances.values[&object];
            assert_eq!(instance.construction, Construction::Complete);
            for class in [
                "java/lang/Object",
                "java/util/AbstractMap",
                "java/util/HashMap",
                owner,
            ] {
                assert!(instance.constructed_owners.contains(class));
            }
            let get = |class: &str, field: &str, ty: &str| {
                instance.fields[&(class.into(), field.into(), ty.into())].clone()
            };
            assert_eq!(
                get("java/util/HashMap", "loadFactor", "F"),
                Value::FloatBits(0.75_f32.to_bits())
            );
            assert_eq!(
                get("java/util/HashMap", "table", "[Ljava/util/HashMap$Node;"),
                Value::Reference(0)
            );
            assert_eq!(get("java/util/HashMap", "threshold", "I"), Value::Int(0));
            if owner == "java/util/LinkedHashMap" {
                assert_eq!(get(owner, "accessOrder", "Z"), Value::Boolean(false));
                assert_eq!(get(owner, "putMode", "I"), Value::Int(0));
                assert_eq!(
                    e.java_methods.classes["java/util/SequencedMap"].state,
                    State::Initialized
                );
            }
            assert!(invoke(&mut e, &target, object).is_err());
        }
    }

    #[test]
    fn stack_trace_element_checks_names_and_preserves_native_or_source_locations() {
        let mut e = Engine::new().unwrap();
        let owner = "java/lang/StackTraceElement";
        let class = e.new_string("example.Worker").unwrap();
        let method = e.new_string("run").unwrap();
        let source = e.new_string("Worker.java").unwrap();
        let fields = |class, method, file, line| {
            [
                (
                    "declaringClass",
                    "Ljava/lang/String;",
                    Value::Reference(class),
                ),
                ("methodName", "Ljava/lang/String;", Value::Reference(method)),
                ("fileName", "Ljava/lang/String;", Value::Reference(file)),
                ("lineNumber", "I", Value::Int(line)),
            ]
        };
        for (file, line) in [(0, -2), (source, 42)] {
            let id = super::super::instances::allocate(
                &mut e,
                "Caller",
                "Ljava/lang/StackTraceElement;",
            )
            .unwrap();
            let mut reordered = fields(class, method, file, line);
            reordered.swap(0, 1);
            for invalid in [
                fields(0, method, file, line),
                fields(class, 0, file, line),
                fields(class, method, id, line),
                reordered,
            ] {
                assert!(bootstrap(&mut e, id, owner, &invalid).is_err());
                assert_eq!(
                    e.java_instances.values[&id].construction,
                    Construction::Allocated
                );
            }
            let expected = fields(class, method, file, line);
            bootstrap(&mut e, id, owner, &expected).unwrap();
            let instance = &e.java_instances.values[&id];
            assert_eq!(instance.construction, Construction::Complete);
            assert!(instance.constructed_owners.contains("java/lang/Object"));
            for (name, ty, value) in expected {
                assert_eq!(
                    instance.fields[&(owner.into(), name.into(), ty.into())],
                    value
                );
            }
        }
        assert_eq!(
            e.java_methods.classes[owner].fields[&("serialVersionUID".into(), "J".into())],
            Value::Long(6_992_337_162_326_171_013)
        );
    }

    #[test]
    fn atomic_boolean_requires_initialization_and_preserves_boolean_overloads() {
        let mut engine = Engine::new().unwrap();
        let owner = "java/util/concurrent/atomic/AtomicBoolean";
        let mut ctor = target(owner);
        assert_eq!(
            engine.java_methods.classes[owner].state,
            super::super::classes::State::Uninitialized
        );
        let key = (owner.to_owned(), "value".to_owned(), "I".to_owned());
        for boolean in [None, Some(false), Some(true)] {
            ctor.descriptor = if boolean.is_some() { "(Z)V" } else { "()V" }.into();
            let object =
                super::super::instances::allocate(&mut engine, "Caller", &ctor.owner).unwrap();
            assert_eq!(
                engine.java_methods.classes[owner].state,
                super::super::classes::State::Initialized
            );
            let wrong = if boolean.is_some() { None } else { Some(true) };
            assert!(invoke_with_boolean(&mut engine, &ctor, object, wrong).is_err());
            assert_eq!(
                engine.java_instances.values[&object].construction,
                Construction::Allocated
            );
            assert!(invoke_with_boolean(&mut engine, &ctor, object, boolean).unwrap());
            let instance = &engine.java_instances.values[&object];
            assert_eq!(instance.construction, Construction::Complete);
            assert_eq!(instance.constructed_owners.len(), 2);
            assert!(instance.constructed_owners.contains("java/lang/Object"));
            assert!(instance.constructed_owners.contains(owner));
            assert_eq!(
                instance.fields[&key],
                Value::Int(i32::from(boolean == Some(true)))
            );
            assert!(invoke_with_boolean(&mut engine, &ctor, object, boolean).is_err());
        }
    }
    fn array_list(engine: &mut Engine) -> u64 {
        super::super::instances::allocate(engine, "Caller", "Ljava/util/ArrayList;").unwrap()
    }
    #[test]
    fn sparse_boolean_array_shares_only_the_typed_empty_arrays() {
        let mut e = Engine::new().unwrap();
        let owner = "android/util/SparseBooleanArray";
        for _ in 0..2 {
            let id = super::super::bootstrap::new_default(
                &mut e,
                owner,
                "Landroid/util/SparseBooleanArray;",
            )
            .unwrap();
            let instance = &e.java_instances.values[&id];
            assert_eq!(instance.construction, Construction::Complete);
            assert_eq!(
                instance.fields[&(owner.into(), "mSize".into(), "I".into())],
                Value::Int(0)
            );
            for (key, name, ty) in [("mKeys", "INT", "[I"), ("mValues", "BOOLEAN", "[Z")] {
                assert_eq!(
                    instance.fields[&(owner.into(), key.into(), ty.into())],
                    e.java_methods.classes["libcore/util/EmptyArray"].fields
                        [&(name.into(), ty.into())]
                );
            }
        }
    }

    #[test]
    fn sparse_array_default_delegates_zero_capacity_and_preserves_shared_array_identity() {
        let mut engine = Engine::new().unwrap();
        let owner = "android/util/SparseArray";
        let first =
            super::super::instances::allocate(&mut engine, "Caller", "Landroid/util/SparseArray;")
                .unwrap();
        assign(&mut engine, first, owner, "mGarbage", "Z", Value::Int(1)).unwrap();
        assign(&mut engine, first, owner, "mSize", "I", Value::Int(9)).unwrap();
        let mut unsupported = target(owner);
        unsupported.descriptor = "(I)V".into();
        assert!(!invoke(&mut engine, &unsupported, first).unwrap());
        assert_eq!(
            engine.java_instances.values[&first].construction,
            Construction::Allocated
        );
        invoke(&mut engine, &target(owner), first).unwrap();
        let second =
            super::super::instances::allocate(&mut engine, "Caller", "Landroid/util/SparseArray;")
                .unwrap();
        invoke(&mut engine, &target(owner), second).unwrap();
        for reference in [first, second] {
            let instance = &engine.java_instances.values[&reference];
            assert_eq!(instance.construction, Construction::Complete);
            assert_eq!(instance.constructed_owners.len(), 2);
            assert!(instance.constructed_owners.contains("java/lang/Object"));
            assert!(instance.constructed_owners.contains(owner));
            for (field, descriptor) in [("mGarbage", "Z"), ("mSize", "I")] {
                assert_eq!(
                    instance.fields[&(owner.into(), field.into(), descriptor.into())],
                    Value::Int(0)
                );
            }
            for (field, shared, descriptor) in [
                ("mKeys", "INT", "[I"),
                ("mValues", "OBJECT", "[Ljava/lang/Object;"),
            ] {
                let value = &instance.fields[&(owner.into(), field.into(), descriptor.into())];
                assert_eq!(
                    value,
                    &engine.java_methods.classes["libcore/util/EmptyArray"].fields
                        [&(shared.into(), descriptor.into())]
                );
                assert_ne!(value, &Value::Reference(0));
            }
        }
        assert_ne!(first, second);
        assert!(engine.java_methods.ids.is_empty());
        assert!(invoke(&mut engine, &target(owner), first).is_err());
    }
    #[test]
    fn linked_list_initializes_size_and_mod_count_without_allocating_nodes() {
        const LIST: &str = "java/util/LinkedList";
        let mut e = Engine::new().unwrap();
        let id =
            super::super::instances::allocate(&mut e, "Caller", "Ljava/util/LinkedList;").unwrap();
        let counters = [(LIST, "size"), ("java/util/AbstractList", "modCount")];
        for (owner, field) in counters {
            assign(&mut e, id, owner, field, "I", Value::Int(7)).unwrap();
        }
        assert!(invoke(&mut e, &target(LIST), id).unwrap());
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.construction, Construction::Complete);
        assert!(instance
            .constructed_owners
            .contains("java/util/AbstractSequentialList"));
        for (owner, field) in counters {
            assert_eq!(
                instance.fields[&(owner.into(), field.into(), "I".into())],
                Value::Int(0)
            );
        }
        for field in ["first", "last"] {
            assert_eq!(
                instance.fields[&(
                    LIST.into(),
                    field.into(),
                    "Ljava/util/LinkedList$Node;".into()
                )],
                Value::Reference(0)
            );
        }
        assert!(!e
            .java_instances
            .values
            .values()
            .any(|v| v.class == "java/util/LinkedList$Node"));
        assert!(invoke(&mut e, &target(LIST), id).is_err());
    }

    #[test]
    fn source_super_chain_sets_only_actual_constructor_fields() {
        let mut engine = Engine::new().unwrap();
        let object = array_list(&mut engine);
        assign(
            &mut engine,
            object,
            "java/util/AbstractList",
            "modCount",
            "I",
            Value::Int(9),
        )
        .unwrap();
        assign(
            &mut engine,
            object,
            "java/util/ArrayList",
            "size",
            "I",
            Value::Int(7),
        )
        .unwrap();
        assert!(invoke(&mut engine, &target("java/util/ArrayList"), object).unwrap());
        let instance = &engine.java_instances.values[&object];
        assert_eq!(instance.construction, Construction::Complete);
        assert_eq!(instance.constructed_owners.len(), 4);
        for name in [
            "java/lang/Object",
            "java/util/AbstractCollection",
            "java/util/AbstractList",
            "java/util/ArrayList",
        ] {
            assert!(instance.constructed_owners.contains(name));
        }
        assert_eq!(
            instance.fields[&(
                "java/util/AbstractList".into(),
                "modCount".into(),
                "I".into()
            )],
            Value::Int(0)
        );
        // size has no explicit initializer or default-constructor assignment.
        assert_eq!(
            instance.fields[&("java/util/ArrayList".into(), "size".into(), "I".into())],
            Value::Int(7)
        );
        let data = &instance.fields[&(
            "java/util/ArrayList".into(),
            "elementData".into(),
            "[Ljava/lang/Object;".into(),
        )];
        let class = &engine.java_methods.classes["java/util/ArrayList"];
        assert_eq!(
            data,
            &class.fields[&(
                "DEFAULTCAPACITY_EMPTY_ELEMENTDATA".into(),
                "[Ljava/lang/Object;".into()
            )]
        );
        assert_ne!(
            data,
            &class.fields[&("EMPTY_ELEMENTDATA".into(), "[Ljava/lang/Object;".into())]
        );
        assert!(engine.java_methods.ids.is_empty());
        // The constructor copies the field; it does not add a null/length check.
        engine
            .java_methods
            .classes
            .get_mut("java/util/ArrayList")
            .unwrap()
            .fields
            .insert(
                (
                    "DEFAULTCAPACITY_EMPTY_ELEMENTDATA".into(),
                    "[Ljava/lang/Object;".into(),
                ),
                Value::Reference(0),
            );
        let second = array_list(&mut engine);
        invoke(&mut engine, &target("java/util/ArrayList"), second).unwrap();
        assert_eq!(
            engine.java_instances.values[&second].fields[&(
                "java/util/ArrayList".into(),
                "elementData".into(),
                "[Ljava/lang/Object;".into()
            )],
            Value::Reference(0)
        );
    }
    #[test]
    fn receiver_state_identity_null_and_direct_protected_entry_are_checked() {
        let mut engine = Engine::new().unwrap();
        let object = array_list(&mut engine);
        assert!(invoke(&mut engine, &target("java/lang/Object"), object).is_err());
        assert!(invoke(&mut engine, &target("java/util/AbstractList"), object).is_err());
        assert!(invoke(&mut engine, &target("java/util/ArrayList"), 0).is_err());
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = Construction::Running(2);
        assert!(invoke(&mut engine, &target("java/util/ArrayList"), object).is_err());
        assert_eq!(
            engine.java_instances.values[&object].construction,
            Construction::Running(2)
        );
        engine
            .java_instances
            .values
            .get_mut(&object)
            .unwrap()
            .construction = Construction::Allocated;
        invoke(&mut engine, &target("java/util/ArrayList"), object).unwrap();
        assert!(invoke(&mut engine, &target("java/util/ArrayList"), object).is_err());
        assert_eq!(
            engine.java_instances.values[&object].construction,
            Construction::Complete
        );
    }
    #[test]
    fn unknown_constructor_forms_have_no_effect_and_missing_fields_do_not_complete() {
        let mut engine = Engine::new().unwrap();
        let object = array_list(&mut engine);
        let mut unsupported = target("java/util/ArrayList");
        // The Collection overload exists but cannot be called without its argument.
        unsupported.descriptor = "(Ljava/util/Collection;)V".into();
        assert!(matches!(
            invoke(&mut engine, &unsupported, object),
            Err(Error::InvalidJavaObject(_))
        ));
        assert_eq!(
            engine.java_instances.values[&object].construction,
            Construction::Allocated
        );
        // No ArrayList constructor takes a String.
        unsupported.descriptor = "(Ljava/lang/String;)V".into();
        assert!(!invoke(&mut engine, &unsupported, object).unwrap());
        assert_eq!(
            engine.java_instances.values[&object].construction,
            Construction::Allocated
        );
        let key = (
            "DEFAULTCAPACITY_EMPTY_ELEMENTDATA".into(),
            "[Ljava/lang/Object;".into(),
        );
        let saved = engine
            .java_methods
            .classes
            .get_mut("java/util/ArrayList")
            .unwrap()
            .fields
            .remove(&key)
            .unwrap();
        assert!(invoke(&mut engine, &target("java/util/ArrayList"), object).is_err());
        let instance = &engine.java_instances.values[&object];
        assert_eq!(instance.construction, Construction::Allocated);
        assert!(!instance.constructed_owners.contains("java/util/ArrayList"));
        assert!(instance.constructed_owners.contains("java/lang/Object"));
        engine
            .java_methods
            .classes
            .get_mut("java/util/ArrayList")
            .unwrap()
            .fields
            .insert(key, saved);
        assert!(invoke(&mut engine, &target("java/util/ArrayList"), object).unwrap());
    }
    #[test]
    fn pinned_hierarchy_and_class_initialization_are_preconditions() {
        let mut engine = Engine::new().unwrap();
        let object = array_list(&mut engine);
        engine
            .java_methods
            .classes
            .get_mut("java/util/ArrayList")
            .unwrap()
            .state = super::super::classes::State::Uninitialized;
        assert!(invoke(&mut engine, &target("java/util/ArrayList"), object).is_err());
        engine
            .java_methods
            .classes
            .get_mut("java/util/ArrayList")
            .unwrap()
            .state = super::super::classes::State::Initialized;
        let parent = engine
            .java_methods
            .classes
            .get_mut("java/util/AbstractList")
            .unwrap();
        std::sync::Arc::get_mut(&mut parent.definition)
            .unwrap()
            .parent = Some("Ljava/lang/Object;".into());
        assert!(invoke(&mut engine, &target("java/util/ArrayList"), object).is_err());
        assert_eq!(
            engine.java_instances.values[&object].construction,
            Construction::Allocated
        );
    }
}
