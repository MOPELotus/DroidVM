//! JNI virtual dispatch to bootstrap handlers and managed DEX methods.
use super::{
    jni_static,
    native_virtual::{MAP, SEQUENCE},
    Register, Returned,
};
use crate::java::{
    assignability, bootstrap::binder, boxed, linking::Dispatch, native_methods, Descriptor,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::MemberReference;
use Register::{Reference, Word};

fn invalid(msg: &str) -> Error {
    Error::InvalidJavaMethod(msg.into())
}

fn managed_declaration(e: &Engine, key: &crate::java::Key) -> bool {
    e.java_methods.classes.get(&key.class).is_some_and(|class| {
        class.source.is_some()
            && !crate::java::bootstrap::owns(&key.class)
            && class
                .definition
                .methods
                .iter()
                .any(|m| m.name == key.name && m.descriptor == key.descriptor)
    })
}

// Both JNI lookup and invocation must admit the same declared overloads.
// HashSet constructors use the constructor registry; Set interface calls
// are handled separately by the DEX interpreter.
pub(in crate::java) fn profile_method(e: &Engine, key: &crate::java::Key) -> Result<bool, Error> {
    let (owner, name, desc) = (
        key.class.as_str(),
        key.name.as_str(),
        key.descriptor.as_str(),
    );
    match owner {
        MAP | SEQUENCE if !key.is_static => {
            super::native_virtual::interface_declared(e, owner, name, desc)
        }
        binder::OWNER | binder::INTERFACE if !key.is_static => {
            binder::declared(e, owner, name, desc)
        }
        "java/util/ArrayList" | "java/util/List" if !key.is_static => {
            super::synchronized_list::declared(e, owner, name, desc)
        }
        super::network_interface::CLASS => {
            if !super::network_interface::definitions(owner).any(|m| {
                m.name == name && m.descriptor == desc && (m.access_flags & 8 != 0) == key.is_static
            }) {
                return Ok(false);
            }
            super::network_interface::declared(e, owner, name, desc)
        }
        super::hash_set::SET if !key.is_static && name != "<init>" => {
            super::hash_set::declared(e, owner, name, desc)
        }
        crate::java::bootstrap::time_unit::UNIT if !key.is_static => {
            crate::java::bootstrap::time_unit::declared(e, owner, name, desc)
        }
        _ => Ok(false),
    }
}

fn pinned_method(e: &Engine, key: &crate::java::Key, mirror: Option<u64>) -> Result<bool, Error> {
    if super::cow::jni_declared(e, key)? {
        if mirror.is_some()
            && matches!(
                key.class.as_str(),
                super::cow::ITER | super::cow::LIST_ITER | super::cow::ENUM
            )
        {
            return Err(invalid("nonvirtual abstract iterator method"));
        }
        return Ok(mirror.is_none() || mirror == e.classes.get(&key.class).copied());
    }
    let (class, name, descriptor) = (&key.class, &key.name, &key.descriptor);
    if crate::java::bootstrap::uri::accessors::declared(e, class, name, descriptor, false)? {
        if mirror.is_some() {
            return Err(invalid("nonvirtual abstract Uri accessor"));
        }
        return Ok(true);
    }
    let pinned = crate::java::bootstrap::providers::resolve(e, class, name, descriptor, false)?
        .is_some()
        || (class == "java/lang/Object"
            && crate::java::object_equals::declared(e, class, name, descriptor)?)
        || crate::java::bootstrap::class_query_declared(e, class, name, descriptor)?
        || crate::java::bootstrap::reference::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::enum_access::declared(e, class, name, descriptor)?
        || crate::java::constructors::throwable::cause::declared(e, class, name, descriptor)?
        || crate::java::constructors::throwable::declares_string_method(
            e, class, name, descriptor,
        )?
        || crate::java::file_descriptor::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::looper::thread_declared(e, class, name, descriptor)?
        || crate::java::bootstrap::choreographer::callback::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::paint::instance::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::read_write_lock::declared(e, class, name, descriptor)?
        || profile_method(e, key)?
        || crate::java::bootstrap::reentrant_lock::declared(e, class, name, descriptor, false)?
        || crate::java::bootstrap::uuid::declared(e, class, name, descriptor, false)?
        || crate::java::atomic::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::intent_filter::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::activity_manager::processes::declared(
            e, class, name, descriptor,
        )?
        || crate::java::bootstrap::launcher_callbacks::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::uri_matcher::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::uri::builder::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::random::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::message::recycle_declared(e, class, name, descriptor)?
        || crate::java::bootstrap::hash_map::declared(e, class, name, descriptor)?
        || crate::java::map_lookup::declared(e, class, name, descriptor)?
        || crate::java::dex_file::declared(e, class, name, descriptor)?
        || crate::java::dex_path::lookup::declared(e, class, name, descriptor)?
        || crate::java::file::declared(e, class, name, descriptor)?
        || crate::java::builder::declared(e, class, name, descriptor)?
        || crate::java::bootstrap::date_format::declared(e, class, name, descriptor)?
        || native_methods::check_context_declaration(e, class, name, descriptor)?;
    if pinned && mirror.is_some() && e.classes.get(&key.class).copied() != mirror {
        return Err(invalid("bootstrap nonvirtual class mismatch"));
    }
    Ok(pinned)
}

fn check_callback_receiver(
    e: &mut Engine,
    key: &crate::java::Key,
    receiver: u64,
    mirror: Option<u64>,
) -> Result<(), Error> {
    use crate::java::{class_queries, instances::Construction, method_ids};
    let object = e
        .java_instances
        .values
        .get(&receiver)
        .ok_or_else(|| invalid("null or unknown callback receiver"))?;
    match object.construction {
        Construction::Allocated | Construction::Complete => {}
        Construction::Running(tid) if tid == e.current_tid => {}
        _ => return Err(invalid("invalid callback receiver construction state")),
    }
    let descriptor = if let Some(class) = mirror {
        if !method_ids::owner_matches(e, class, key) {
            return Err(invalid("nonvirtual callback mirror and method ID disagree"));
        }
        class_queries::descriptor(e, class)?
    } else {
        format!("L{};", key.class)
    };
    if !assignability::reference(e, receiver, &descriptor)? {
        return Err(invalid("callback receiver outside referenced hierarchy"));
    }
    Ok(())
}

pub(crate) fn call(e: &mut Engine, slot: u32) -> Result<(), Error> {
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext(
            "JNI virtual call with pending exception".into(),
        ));
    }
    let receiver = e.arg(0)?;
    let mirror = if slot >= 64 { Some(e.arg(1)?) } else { None };
    let extra = u32::from(mirror.is_some());
    let key = super::method_at(e, 1 + extra)?;
    if let (91..=93, Some(class), "<init>") = (slot, mirror, key.name.as_str()) {
        return super::jni_new::initialize_allocated(e, slot, receiver, class, key);
    }
    let monitor = crate::java::monitor::object::declared(e, &key)?;
    let thread =
        crate::java::thread_current::declared(e, &key.class, &key.name, &key.descriptor, false)?;
    let managed = managed_declaration(e, &key);
    let pinned = (thread && key.name == "run") || pinned_method(e, &key, mirror)?;
    if (mirror.is_some() && !managed && !pinned)
        || key.is_static
        || key.name.starts_with('<')
        || (!managed
            && !pinned
            && !monitor
            && !thread
            && !matches!(
                key.class.as_str(),
                "java/lang/String" | boxed::INTEGER | boxed::LONG | boxed::BOOLEAN
            ))
    {
        return Err(invalid("unsupported virtual method owner or method kind"));
    }
    let signature = Descriptor::parse(&key.descriptor)?;
    // Virtual, nonvirtual and static return families start at 34, 64 and 114.
    // Nonvirtual calls insert a jclass between the receiver and method ID.
    let base = jni_static::family(signature.result.as_ref())?;
    let variant = (slot + 80 - 30 * extra)
        .checked_sub(base)
        .filter(|v| *v < 3)
        .ok_or_else(|| invalid("virtual JNI slot differs from declared result"))?;
    let args = super::arguments_at(e, variant, &signature.parameters, 3 + extra)?;
    // An explicitly registered host answer replaces the DEX body. This is how
    // an allocated-but-unconstructed callback receiver is answered without
    // entering code that would read uninitialized fields. The registration is
    // explicit. Otherwise resolve a concrete body or report the missing callback.
    if let Some(answer) = e
        .instance_callback(&key.class, &key.name, &key.descriptor)
        .cloned()
    {
        check_callback_receiver(e, &key, receiver, mirror)?;
        let value = jni_static::callback_result(e, signature.result.as_ref(), &answer)?;
        return jni_static::publish(e, base, value);
    }
    if monitor || key.name == "join" && thread {
        use crate::java::monitor::{join, object};
        if matches!(key.name.as_str(), "notify" | "notifyAll") {
            return object::notify(e, receiver, key.name == "notifyAll");
        }
        let (ms, ns) = match args.as_slice() {
            [] => (0, None),
            [Word(lo), Word(hi), rest @ ..] => {
                let ms = (u64::from(*lo) | (u64::from(*hi) << 32)) as i64;
                let ns = match rest {
                    [] => None,
                    [Word(value)] => Some(*value as i32),
                    _ => return Err(invalid("invalid wait arguments")),
                };
                (ms, ns)
            }
            _ => return Err(invalid("invalid wait arguments")),
        };
        return if thread {
            join::start(e, receiver, ms, ns)
        } else {
            object::wait(e, receiver, ms, ns.unwrap_or(0))
        };
    }
    if thread {
        use crate::java::thread_current;
        let result = match key.name.as_str() {
            "run" => super::thread_run::jni_invoke(e, receiver, mirror)?,
            "interrupt" => {
                thread_current::status(e, receiver, true)?;
                Returned::Void
            }
            "isInterrupted" => {
                Returned::Word(u32::from(thread_current::status(e, receiver, false)?))
            }
            "getStackTrace" => Returned::Reference(thread_current::stack_trace(e, receiver)?),
            "isAlive" => Returned::Word(u32::from(thread_current::native_peer(e, receiver)? != 0)),
            _ => return Err(invalid("invalid Thread method")),
        };
        return jni_static::publish(e, base, result);
    }
    dispatch_virtual(e, key, receiver, mirror, base, args, managed)
}

fn dispatch_uri_accessor(
    e: &mut Engine,
    class: &str,
    target: &MemberReference,
    receiver: u64,
    base: u32,
) -> Result<(), Error> {
    let (owner, index) =
        crate::java::linking::virtual_method(e, class, target, receiver, Dispatch::Virtual)?;
    let result = crate::java::bootstrap::uri::accessors::read(e, receiver, &owner, index)
        .map(Returned::Reference);
    jni_static::publish_managed(e, base, result)
}

fn dispatch_resolved(
    e: &mut Engine,
    class: &str,
    target: &MemberReference,
    receiver: u64,
    mirror: Option<u64>,
    args: Vec<Register>,
) -> Result<Returned, Error> {
    if matches!(class, MAP | SEQUENCE) {
        if mirror.is_some() {
            return Err(invalid("nonvirtual abstract interface method"));
        }
        let mut arguments = vec![Reference(receiver)];
        arguments.extend(args);
        let mut pending = None;
        return match super::native_virtual::invoke_known_interface(
            e,
            class,
            class,
            target,
            receiver,
            &arguments,
            &mut pending,
        )? {
            Some(frame) => super::execute_entry(frame, Some(e)),
            None => pending.ok_or_else(|| invalid("missing interface method result")),
        };
    }
    let dispatch = match mirror {
        Some(class) => Dispatch::Nonvirtual(class),
        None if e.java_methods.classes[class].definition.access_flags & 0x200 != 0 => {
            Dispatch::JniInterface
        }
        None => Dispatch::JniVirtual,
    };
    let (owner, index) =
        crate::java::linking::virtual_method(e, class, target, receiver, dispatch)?;
    if owner == binder::OWNER {
        return binder::resolved(e, target, index, receiver, &args);
    }
    // An application implementation or override must execute its own DEX.
    let mut arguments = Vec::with_capacity(args.len() + 1);
    arguments.push(Reference(receiver));
    arguments.extend(args);
    let frame = super::native_virtual::resolved_frame(e, owner, index, &arguments)?;
    super::execute_entry(frame, Some(e))
}

fn dispatch_virtual(
    e: &mut Engine,
    key: crate::java::Key,
    receiver: u64,
    mirror: Option<u64>,
    base: u32,
    args: Vec<Register>,
    managed: bool,
) -> Result<(), Error> {
    let target = MemberReference {
        owner: format!("L{};", key.class),
        name: key.name,
        descriptor: key.descriptor,
    };
    if let Some(class) = mirror {
        use crate::java::constructors::throwable::cause;
        if cause::declared(e, &key.class, &target.name, &target.descriptor)? {
            let result = cause::invoke(e, &target, receiver, Dispatch::Nonvirtual(class))
                .map(Returned::Reference);
            return jni_static::publish_managed(e, base, result);
        }
    }
    if crate::java::bootstrap::uri::accessors::matches(&target) {
        return dispatch_uri_accessor(e, &key.class, &target, receiver, base);
    }
    if mirror.is_some() && key.class == "java/lang/Object" && target.name == "toString" {
        return Err(invalid("unsupported nonvirtual Object.toString"));
    }
    if key.class == "java/lang/Object" && target.name == "equals" {
        let [Reference(other)] = args.as_slice() else {
            return Err(invalid("invalid Object.equals arguments"));
        };
        let mut pending = None;
        let dispatch = mirror.map_or(Dispatch::Virtual, Dispatch::Nonvirtual);
        let result = super::native_virtual::equals(
            e,
            &key.class,
            &target,
            receiver,
            *other,
            dispatch,
            &mut pending,
        )
        .and_then(|frame| match frame {
            Some(frame) => super::execute_entry(frame, Some(e)),
            None => pending.ok_or_else(|| invalid("missing Object.equals result")),
        });
        return jni_static::publish_managed(e, base, result);
    }
    if managed
        || matches!(
            key.class.as_str(),
            binder::OWNER | binder::INTERFACE | MAP | SEQUENCE
        )
    {
        let result = dispatch_resolved(e, &key.class, &target, receiver, mirror, args);
        return jni_static::publish_managed(e, base, result);
    }
    if matches!(key.class.as_str(), "java/util/ArrayList" | "java/util/List") {
        let interface = key.class == "java/util/List";
        if mirror.is_some()
            && (interface
                || e.java_instances
                    .values
                    .get(&receiver)
                    .is_none_or(|o| o.class != key.class))
        {
            return Err(invalid("unsupported nonvirtual list receiver"));
        }
        let mut arguments = Vec::with_capacity(args.len() + 1);
        arguments.push(Reference(receiver));
        arguments.extend(args);
        let result = super::native_virtual::modeled_collection_call(
            e, &key.class, &target, receiver, &arguments, interface,
        )
        .and_then(|v| v.ok_or_else(|| invalid("unsupported list receiver")));
        return jni_static::publish_managed(e, base, result);
    }
    if key.class == super::network_interface::CLASS {
        let result = super::network_interface::invoke(e, &target, receiver, &args)
            .and_then(|v| v.ok_or_else(|| invalid("NetworkInterface method not implemented")));
        return jni_static::publish_managed(e, base, result);
    }
    if key.class == super::hash_set::SET
        && super::hash_set::declared(e, &key.class, &target.name, &target.descriptor)?
    {
        let result = super::hash_set::invoke(e, &target, receiver, &args)
            .and_then(|r| r.ok_or_else(|| invalid("unsupported set receiver")));
        return jni_static::publish_managed(e, base, result);
    }
    if args.is_empty() && super::cow::declared(e, &key.class, &target.name, &target.descriptor)? {
        let interface = matches!(
            key.class.as_str(),
            super::cow::ITER | super::cow::LIST_ITER | super::cow::ENUM
        );
        let result = super::cow::invoke(e, &key.class, &target, receiver, interface)
            .and_then(|r| r.ok_or_else(|| invalid("unsupported iterator receiver")));
        return jni_static::publish_managed(e, base, result);
    }
    let result = invoke(e, &target, receiver, &args)
        .and_then(|v| v.ok_or_else(|| invalid("unknown virtual method")));
    jni_static::publish_managed(e, base, result)
}

// Android 16 String.regionMatches(int, String, int, int). The bounds
// checks widen before subtraction and can short-circuit before dereferencing
// the second string. Nonpositive counts perform no charAt calls.
fn region_matches(
    e: &Engine,
    value: &[u16],
    start: i32,
    other: u64,
    offset: i32,
    count: i32,
    ignore_case: bool,
) -> Result<bool, Error> {
    if offset < 0 || start < 0 || i64::from(start) + i64::from(count) > value.len() as i64 {
        return Ok(false);
    }
    let second = strings::contents(e, other)?;
    if i64::from(offset) + i64::from(count) > second.len() as i64 {
        return Ok(false);
    }
    if count <= 0 {
        return Ok(true);
    }
    let (i, j, n) = (start as usize, offset as usize, count as usize);
    Ok((0..n).all(|k| {
        let (left, right) = (value[i + k], second[j + k]);
        if ignore_case {
            string_ops::fold(left) == string_ops::fold(right)
        } else {
            left == right
        }
    }))
}

fn string_get_chars(
    e: &mut Engine,
    text: &[u16],
    args: &[Register],
) -> Result<Returned, Error> {
    let [Word(begin), Word(end), destination, Word(destination_begin)] = args else {
        return Err(invalid("String.getChars expects four arguments"));
    };
    let destination = match destination {
        Reference(0) | Word(0) => {
            return Err(Error::UncaughtJavaException {
                object: crate::java::constructors::throwable::throw_null(e)?,
            });
        }
        Reference(id) => *id,
        _ => return Err(invalid("String.getChars expects a char array")),
    };
    let (begin, end, destination_begin) = (*begin as i32, *end as i32, *destination_begin as i32);
    if begin < 0 || begin > end || end as usize > text.len() {
        let message = format!("begin {begin}, end {end}, length {}", text.len());
        return Err(Error::UncaughtJavaException {
            object: crate::java::constructors::throwable::construct(
                e,
                "java/lang/StringIndexOutOfBoundsException",
                crate::java::constructors::throwable::Message::Text(&message),
            )?,
        });
    }
    let amount = end - begin;
    let destination_length = i32::try_from(crate::java::arrays::length(e, destination)?)
        .map_err(|_| Error::InvalidJavaArray("oversized char array".into()))?;
    if crate::java::arrays::descriptor(e, destination) != Some("[C") {
        return Err(invalid("String.getChars destination is not char[]"));
    }
    if destination_begin < 0
        || destination_begin
            .checked_add(amount)
            .is_none_or(|end| end > destination_length)
    {
        let message = format!("length={destination_length}; index={destination_begin}; copied={amount}");
        return Err(Error::UncaughtJavaException {
            object: crate::java::constructors::throwable::construct(
                e,
                "java/lang/ArrayIndexOutOfBoundsException",
                crate::java::constructors::throwable::Message::Text(&message),
            )?,
        });
    }
    for offset in 0..amount {
        crate::java::arrays::set_char(
            e,
            destination,
            destination_begin + offset,
            text[(begin + offset) as usize],
        )?;
    }
    Ok(Returned::Void)
}

fn descriptor_method(
    e: &mut Engine,
    id: u64,
    name: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use crate::java::file_descriptor as fd;
    match (name, args) {
        ("valid", []) => Ok(Returned::Word(u32::from(fd::number(e, id)? != u32::MAX))),
        ("getInt$", []) => Ok(Returned::Word(fd::number(e, id)?)),
        ("getOwnerId$", []) => Ok(Returned::Wide(fd::owner(e, id)?)),
        ("release$", []) => Ok(Returned::Reference(fd::release(e, id)?)),
        ("setInt$", [Word(value)]) => {
            fd::set_number(e, id, *value)?;
            Ok(Returned::Void)
        }
        ("setOwnerId$", [Word(lo), Word(hi)]) => {
            fd::set_owner(e, id, u64::from(*lo) | (u64::from(*hi) << 32))?;
            Ok(Returned::Void)
        }
        _ => Err(invalid("invalid FileDescriptor arguments")),
    }
}

fn file_method(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if !args.is_empty() {
        return Err(invalid("unexpected File method arguments"));
    }
    let value = match target.name.as_str() {
        "getTotalSpace" => {
            return Ok(Some(Returned::Wide(crate::java::file::total_space(
                e, receiver,
            )?)))
        }
        "getPath" => crate::java::file::path(e, receiver)?,
        // A path with no parent separator returns null, which the caller
        // must distinguish from an empty string.
        "getParent" => {
            let parent = crate::java::file::parent(e, receiver)?;
            return Ok(Some(Returned::Reference(parent)));
        }
        "getAbsolutePath" => crate::java::file::absolute(e, receiver)?,
        "getCanonicalPath" => crate::java::file::canonical::path(e, receiver)?,
        "getCanonicalFile" => crate::java::file::canonical::file(e, receiver)?,
        method => {
            let result = crate::java::file::access::check(e, receiver, method)?;
            return Ok(Some(Returned::Word(u32::from(result))));
        }
    };
    Ok(Some(Returned::Reference(value)))
}

fn atomic_method(
    e: &mut Engine,
    owner: &str,
    name: &str,
    receiver: u64,
    args: &[Register],
) -> Result<Returned, Error> {
    use crate::java::atomic;
    if owner == atomic::REFERENCE {
        return match (name, args) {
            ("get", []) => atomic::reference_get(e, receiver).map(Returned::Reference),
            ("compareAndSet", [expected, new]) => {
                let value = |arg: &Register| match arg {
                    Reference(id) => Ok(*id),
                    Word(0) => Ok(0),
                    _ => Err(invalid("expected AtomicReference argument")),
                };
                atomic::reference_compare_and_set(e, receiver, value(expected)?, value(new)?)
                    .map(|b| Returned::Word(u32::from(b)))
            }
            _ => Err(invalid("invalid AtomicReference arguments")),
        };
    }
    let input = match (name, args) {
        ("get", []) => None,
        ("set", [Word(value)]) => Some(*value),
        ("getAndSet", [Word(value)]) => {
            return atomic::get_and_set_boolean(e, receiver, *value).map(Returned::Word)
        }
        _ => return Err(invalid("invalid atomic method arguments")),
    };
    Ok(atomic::access(e, owner, receiver, input)?.map_or(Returned::Void, Returned::Word))
}

fn platform_method(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    use crate::java::atomic;
    if let Some(owner) = target
        .owner
        .strip_prefix('L')
        .and_then(|s| s.strip_suffix(';'))
    {
        let (name, desc) = (&target.name, &target.descriptor);
        if let Some(call) = crate::java::bootstrap::providers::resolve(e, owner, name, desc, false)?
        {
            return call(e, Some(receiver), name, desc, args).map(Some);
        }
        if crate::java::bootstrap::date_format::declared(
            e,
            owner,
            &target.name,
            &target.descriptor,
        )? && target.name != "<init>"
        {
            return crate::java::bootstrap::date_format::invoke(e, receiver, &target.name, args)
                .map(Some);
        }
        if crate::java::bootstrap::random::declared(e, owner, &target.name, &target.descriptor)?
            && target.name != "<init>"
        {
            return crate::java::bootstrap::random::invoke(e, receiver, &target.descriptor, args)
                .map(Some);
        }
        if crate::java::bootstrap::message::recycle_declared(
            e,
            owner,
            &target.name,
            &target.descriptor,
        )? {
            if !args.is_empty() {
                return Err(invalid("Message.recycle takes no arguments"));
            }
            crate::java::bootstrap::message::recycle(e, receiver)?;
            return Ok(Some(Returned::Void));
        }
        if crate::java::file_descriptor::declared(e, owner, &target.name, &target.descriptor)? {
            return descriptor_method(e, receiver, &target.name, args).map(Some);
        }
        if crate::java::dex_file::declared(e, owner, &target.name, &target.descriptor)? {
            use crate::java::dex_file;
            if !args.is_empty() {
                return Err(invalid("DexFile query takes no arguments"));
            }
            let result = match target.name.as_str() {
                "getName" | "toString" => Returned::Reference(dex_file::file_name(e, receiver)?),
                "isBackedByOatFile" => {
                    Returned::Word(u32::from(dex_file::backed_by_oat(e, receiver)?))
                }
                "close" => {
                    e.close_apk_dex(receiver)?;
                    Returned::Void
                }
                _ => return Err(invalid("unknown DexFile method")),
            };
            return Ok(Some(result));
        }
        if crate::java::dex_path::lookup::declared(e, owner, &target.name, &target.descriptor)? {
            let name = match args {
                [Reference(id)] => *id,
                [Word(0)] => 0,
                _ => return Err(invalid("expected a native file name")),
            };
            let lookup = if owner == crate::java::dex_path::OWNER {
                crate::java::dex_path::lookup::find_library
            } else {
                crate::java::dex_path::lookup::find
            };
            return lookup(e, receiver, name).map(|v| Some(Returned::Reference(v)));
        }
        if crate::java::bootstrap::reentrant_lock::declared(
            e,
            owner,
            &target.name,
            &target.descriptor,
            false,
        )? {
            return crate::java::bootstrap::reentrant_lock::invoke(e, receiver, &target.name, args)
                .map(Some);
        }
        if crate::java::bootstrap::uuid::declared(
            e,
            owner,
            &target.name,
            &target.descriptor,
            false,
        )? {
            return crate::java::bootstrap::uuid::instance(e, receiver, &target.name).map(Some);
        }
        if atomic::declared(e, owner, &target.name, &target.descriptor)? {
            return atomic_method(e, owner, &target.name, receiver, args).map(Some);
        }
    }
    Ok(None)
}

fn map_method(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    use crate::java::map_lookup;
    // Android 16 LinkedHashMap.java:326–381,410–444. Ordinary put
    // inherits HashMap.java:616–619, including the insertion hooks.
    let inherited = target.owner == "Ljava/util/LinkedHashMap;"
        && matches!(target.name.as_str(), "put" | "containsKey" | "remove")
        && e.java_instances
            .values
            .get(&receiver)
            .is_some_and(|obj| obj.class == "java/util/LinkedHashMap");
    if (target.owner == "Ljava/util/HashMap;" || inherited)
        && crate::java::bootstrap::hash_map::declared(
            e,
            "java/util/HashMap",
            &target.name,
            &target.descriptor,
        )?
    {
        let reference = |r: &Register| match r {
            Reference(id) => Ok(*id),
            Word(0) => Ok(0),
            _ => Err(invalid("expected HashMap reference")),
        };
        let (key, put) = match (target.name.as_str(), args) {
            ("put", [k, v]) => (reference(k)?, Some(reference(v)?)),
            ("get", [k]) => (reference(k)?, None),
            ("remove", [k]) => {
                return crate::java::bootstrap::hash_map::remove(e, receiver, reference(k)?)
                    .map(|id| Some(Returned::Reference(id)));
            }
            ("containsKey", [k]) => {
                let found =
                    crate::java::bootstrap::hash_map::contains_key(e, receiver, reference(k)?)?;
                return Ok(Some(Returned::Word(u32::from(found))));
            }
            _ => return Err(invalid("invalid HashMap arguments")),
        };
        return crate::java::bootstrap::hash_map::access(e, receiver, key, put)
            .map(|id| Some(Returned::Reference(id)));
    }
    let owner = match target.owner.as_str() {
        "Ljava/util/Properties;" => Some(crate::java::bootstrap::properties::OWNER),
        "Ljava/util/concurrent/ConcurrentHashMap;" => Some(map_lookup::MAP),
        _ => None,
    };
    if let Some(owner) = owner {
        if !map_lookup::declared(e, owner, &target.name, &target.descriptor)? {
            return Ok(None);
        }
        let reference = |r: &Register| match r {
            Reference(id) => Ok(*id),
            Word(0) => Ok(0),
            _ => Err(invalid("expected map reference")),
        };
        if target.name == "put" {
            let [key, value] = args else {
                return Err(invalid("expected two map references"));
            };
            return Ok(Some(Returned::Reference(map_lookup::put(
                e,
                receiver,
                reference(key)?,
                reference(value)?,
            )?)));
        }
        let [key] = args else {
            return Err(invalid("expected map key reference"));
        };
        let key = reference(key)?;
        if owner == crate::java::bootstrap::properties::OWNER {
            let found = crate::java::bootstrap::properties::contains_key(e, receiver, key)?;
            return Ok(Some(Returned::Word(u32::from(found))));
        }
        return Ok(Some(Returned::Reference(map_lookup::get(
            e, receiver, key,
        )?)));
    }
    Ok(None)
}

/// The `StringBuilder` methods that answer a word rather than a reference.
fn builder_word(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    use crate::java::builder;
    if target.name == "lastIndexOf" {
        let string = match args {
            [Reference(id)] => *id,
            [Word(0)] => 0,
            _ => return Err(invalid("lastIndexOf expects a String")),
        };
        return builder::last_index_of(e, receiver, string)
            .map(|index| Some(Returned::Word(index as u32)));
    }
    if target.name != "length" || target.descriptor != builder::LENGTH {
        return Ok(None);
    }
    if !args.is_empty() {
        return Err(invalid("length takes no arguments"));
    }
    Ok(Some(Returned::Word(builder::length(e, receiver)? as u32)))
}
fn throwable_string(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    use crate::java::constructors::throwable;
    if matches!(
        target.name.as_str(),
        "getMessage" | "getLocalizedMessage" | "toString"
    ) && throwable::lookup_owner(
        e,
        &crate::java::classes::name(&target.owner)?,
        &target.name,
        &target.descriptor,
    )?
    .is_some()
    {
        if !assignability::reference(e, receiver, &target.owner)? {
            return Err(invalid("wrong Throwable receiver"));
        }
        if !args.is_empty() {
            return Err(invalid("unexpected Throwable string method argument"));
        }
        let result = if target.name == "toString" {
            throwable::to_string(e, receiver)?
        } else {
            throwable::message(e, receiver)?
        };
        return Ok(Some(Returned::Reference(result)));
    }
    Ok(None)
}

fn non_string(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    use crate::java::{bootstrap::time_unit, builder};
    if super::native_virtual::context::is_query(target)
        && native_methods::check_context_declaration(
            e,
            &crate::java::classes::name(&target.owner)?,
            &target.name,
            &target.descriptor,
        )?
    {
        return super::native_virtual::context::jni_query(e, target, receiver, args).map(Some);
    }
    if target.owner == "Landroid/content/IntentFilter;"
        && crate::java::bootstrap::intent_filter::declared(
            e,
            "android/content/IntentFilter",
            &target.name,
            &target.descriptor,
        )?
    {
        return crate::java::bootstrap::intent_filter::invoke(e, receiver, &target.name, args)
            .map(Some);
    }
    if let Some(result) =
        crate::java::bootstrap::choreographer::callback::invoke(e, target, receiver, args)?
    {
        return Ok(Some(result));
    }
    if let Some(result) =
        crate::java::bootstrap::paint::instance::invoke(e, target, receiver, args)?
    {
        return Ok(Some(result));
    }
    if let Some(result) =
        crate::java::bootstrap::read_write_lock::invoke(e, target, receiver, args)?
    {
        return Ok(Some(result));
    }
    if target.owner == "Ljava/util/concurrent/TimeUnit;"
        && time_unit::declared(e, time_unit::UNIT, &target.name, &target.descriptor)?
    {
        return time_unit::invoke(e, receiver, &target.name, args).map(Some);
    }
    if target.owner == "Landroid/os/Looper;"
        && crate::java::bootstrap::looper::thread_declared(
            e,
            "android/os/Looper",
            &target.name,
            &target.descriptor,
        )?
    {
        if !args.is_empty() {
            return Err(invalid("Looper.getThread takes no arguments"));
        }
        return crate::java::bootstrap::looper::thread(e, receiver)
            .map(|id| Some(Returned::Reference(id)));
    }
    if let Some(result) = platform_method(e, target, receiver, args)? {
        return Ok(Some(result));
    }
    if target.owner == "Ljava/lang/Object;"
        && target.name == "hashCode"
        && target.descriptor == "()I"
        && args.is_empty()
    {
        // The symbolic owner can be Object even though the receiver lives
        // in the VM string table and overrides hashCode by UTF-16 contents.
        if strings::is_string(e, receiver) {
            crate::java::bootstrap::validate_object(e)?;
            return string_call(e, target, receiver, args);
        }
        return super::object_methods::hash_code(e, receiver).map(|hash| hash.map(Returned::Word));
    }
    if target.owner == "Ljava/lang/Object;"
        && target.name == "toString"
        && target.descriptor == "()Ljava/lang/String;"
        && args.is_empty()
    {
        return builder::object_string(e, receiver)
            .map(Returned::Reference)
            .map(Some);
    }
    if let Some(result) = throwable_string(e, target, receiver, args)? {
        return Ok(Some(result));
    }
    if let Some(result) = map_method(e, target, receiver, args)? {
        return Ok(Some(result));
    }
    if let Some(result) = builder_method(e, target, receiver, args)? {
        return Ok(Some(result));
    }
    if target.owner == "Ljava/io/File;"
        && crate::java::file::declared(e, "java/io/File", &target.name, &target.descriptor)?
    {
        return file_method(e, target, receiver, args);
    }
    boxed_method(e, target, receiver, args)
}

fn builder_method(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    use crate::java::builder;
    if target.owner == "Ljava/lang/StringBuffer;"
        && builder::declared(e, builder::BUFFER, &target.name, &target.descriptor)?
    {
        let value = match (target.name.as_str(), args) {
            ("length", []) => Returned::Word(builder::buffer_length(e, receiver)? as u32),
            ("toString", []) => Returned::Reference(builder::buffer_text(e, receiver)?),
            ("append", [Reference(id)]) => {
                Returned::Reference(builder::append_to(e, receiver, builder::BUFFER, *id)?)
            }
            ("append", [Word(0)]) => {
                Returned::Reference(builder::append_to(e, receiver, builder::BUFFER, 0)?)
            }
            _ => return Err(invalid("unexpected StringBuffer arguments")),
        };
        return Ok(Some(value));
    }
    if target.owner == "Ljava/lang/StringBuilder;"
        && builder::declared(e, builder::OWNER, &target.name, &target.descriptor)?
    {
        if let Some(word) = builder_word(e, target, receiver, args)? {
            return Ok(Some(word));
        }
        let result = match (target.name.as_str(), args) {
            ("append", [Word(value)]) if target.descriptor == builder::CHAR_APPEND => {
                builder::append_char(
                    e,
                    receiver,
                    u16::try_from(*value).map_err(|_| invalid("jchar out of range"))?,
                )?
            }
            ("append", _) if target.descriptor == builder::CHAR_APPEND => {
                return Err(invalid("expected jchar for append"))
            }
            ("append", [Word(value @ 0..=1)]) if target.descriptor == builder::BOOL_APPEND => {
                builder::append_boolean(e, receiver, *value != 0)?
            }
            ("append", _) if target.descriptor == builder::BOOL_APPEND => {
                return Err(invalid("expected jboolean for append"))
            }
            ("append", [Word(lo), Word(hi)]) if target.descriptor == builder::LONG_APPEND => {
                builder::append_long(
                    e,
                    receiver,
                    (u64::from(*lo) | (u64::from(*hi) << 32)) as i64,
                )?
            }
            ("append", _) if target.descriptor == builder::LONG_APPEND => {
                return Err(invalid("expected jlong for append"))
            }
            ("append", [Word(value)]) if target.descriptor == builder::INT_APPEND => {
                builder::append_int(e, receiver, *value as i32)?
            }
            ("append", _) if target.descriptor == builder::INT_APPEND => {
                return Err(invalid("expected jint for append"))
            }
            ("append", [Reference(id)]) if target.descriptor == builder::OBJECT_APPEND => {
                builder::append_object(e, receiver, *id)?
            }
            ("append", [Reference(id)]) => builder::append(e, receiver, *id)?,
            ("append", [Word(0)]) => builder::append(e, receiver, 0)?,
            ("deleteCharAt", [Word(index)]) => builder::delete_char_at(e, receiver, *index as i32)?,
            ("insert", [Word(offset), Reference(id)]) => {
                builder::insert(e, receiver, *offset as i32, *id)?
            }
            ("insert", [Word(offset), Word(0)]) => builder::insert(e, receiver, *offset as i32, 0)?,
            ("reverse", []) if target.descriptor == builder::REVERSE => {
                builder::reverse(e, receiver)?
            }
            ("toString", []) => builder::to_string(e, receiver)?,
            _ => return Err(invalid("unexpected StringBuilder arguments")),
        };
        return Ok(Some(Returned::Reference(result)));
    }
    Ok(None)
}

fn boxed_method(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if let Some(value) = boxed::invoke_virtual(e, target, receiver, args)? {
        return Ok(Some(value));
    }
    let receiver_class = e
        .java_instances
        .values
        .get(&receiver)
        .map(|instance| instance.class.as_str());
    if matches!(receiver_class, Some(boxed::INTEGER | boxed::LONG | boxed::DOUBLE))
        && (target.owner == "Ljava/lang/Number;"
            || matches!(
                (target.owner.as_str(), receiver_class),
                ("Ljava/lang/Integer;", Some(boxed::INTEGER))
                    | ("Ljava/lang/Long;", Some(boxed::LONG))
                    | ("Ljava/lang/Double;", Some(boxed::DOUBLE))
            ))
    {
        if !args.is_empty() {
            return Err(invalid("unexpected Number method arguments"));
        }
        return boxed::number_method(e, receiver, &target.name, &target.descriptor);
    }
    if target.owner == "Ljava/lang/Long;"
        && boxed::declared(e, boxed::LONG, &target.name, &target.descriptor, false)?
    {
        if !args.is_empty() {
            return Err(invalid("unexpected Long method arguments"));
        }
        return boxed::long_value(e, receiver).map(|value| Some(Returned::Wide(value)));
    }
    if target.owner == "Ljava/lang/Boolean;"
        && boxed::declared(e, boxed::BOOLEAN, &target.name, &target.descriptor, false)?
    {
        if !args.is_empty() {
            return Err(invalid("unexpected Boolean method arguments"));
        }
        return crate::java::bootstrap::boolean::unbox(e, receiver)
            .map(|word| Some(Returned::Word(word)));
    }
    if target.owner == "Ljava/lang/Integer;"
        && boxed::declared(e, boxed::INTEGER, &target.name, &target.descriptor, false)?
    {
        if !args.is_empty() {
            return Err(invalid("unexpected Integer method arguments"));
        }
        let value = boxed::int_value(e, receiver)?;
        let result = match target.name.as_str() {
            "byteValue" => Returned::Word(i32::from(value as i8) as u32),
            "shortValue" => Returned::Word(i32::from(value as i16) as u32),
            "intValue" | "hashCode" => Returned::Word(value as u32),
            "longValue" => Returned::Wide(i64::from(value) as u64),
            // Java Integer.floatValue rounds to binary32, including lossy cases.
            #[allow(clippy::cast_precision_loss)]
            "floatValue" => Returned::Word((value as f32).to_bits()),
            "doubleValue" => Returned::Wide(f64::from(value).to_bits()),
            _ => return Err(invalid("unknown Integer body")),
        };
        return Ok(Some(result));
    }
    Ok(None)
}

// DEX const/4 vA, #0 can supply null for either Method.invoke parameter.
fn reflection_reference(value: &Register) -> Result<u64, Error> {
    match value {
        Reference(id) => Ok(*id),
        Word(0) => Ok(0),
        _ => Err(invalid("expected reflection reference")),
    }
}

fn is_class_query(target: &MemberReference) -> bool {
    (target.owner == "Ljava/lang/Class;"
        && matches!(
            target.name.as_str(),
            "newInstance" | "toString" | "isInterface" | "isAnnotationPresent" | "getAnnotation"
        ))
        || matches!(
            target.name.as_str(),
            "getClass"
                | "getName"
                | "getClassLoader"
                | "getSuperclass"
                | "loadClass"
                | "getConstructor"
                | "getConstructors"
                | "getDeclaredConstructor"
                | "getDeclaredConstructors"
                | "getDeclaredFields"
                | "getDeclaredMethod"
                | "getMethod"
                | "getField"
                | "getDeclaredField"
                | "isPrimitive"
                | "isAssignableFrom"
        )
}

fn reflection_call(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if is_class_query(target) {
        let owner = crate::java::classes::name(&target.owner)?;
        if crate::java::bootstrap::class_query_declared(
            e,
            &owner,
            &target.name,
            &target.descriptor,
        )? {
            let id = match (target.name.as_str(), args) {
                ("isAnnotationPresent" | "getAnnotation", [ty]) => {
                    use crate::java::class_queries::annotations;
                    let found = annotations::find(e, receiver, reflection_reference(ty)?)?;
                    if target.name == "isAnnotationPresent" {
                        return Ok(Some(Returned::Word(u32::from(found.is_some()))));
                    }
                    match found {
                        Some((owner, annotation)) => annotations::proxy(e, owner, annotation)?,
                        None => 0,
                    }
                }
                ("isAssignableFrom", [other]) => {
                    let result = crate::java::class_queries::is_assignable_from(
                        e,
                        receiver,
                        reflection_reference(other)?,
                    )?;
                    return Ok(Some(Returned::Word(u32::from(result))));
                }
                ("toString", []) => crate::java::class_queries::mirror_text(e, receiver)?,
                ("isInterface", []) => {
                    let result = crate::java::class_queries::is_interface(e, receiver)?;
                    return Ok(Some(Returned::Word(u32::from(result))));
                }
                ("isPrimitive", []) => {
                    let result = crate::java::class_queries::is_primitive(e, receiver)?;
                    return Ok(Some(Returned::Word(u32::from(result))));
                }
                ("getClass", []) => crate::java::object_class(e, receiver)?,
                ("getName", []) => crate::java::class_queries::binary_name(e, receiver)?,
                ("newInstance", []) => {
                    crate::java::class_queries::reflection::class_instance(e, receiver)?
                }
                ("getSuperclass", []) => crate::java::class_queries::superclass(e, receiver)?,
                ("getClassLoader", []) => crate::java::class_queries::class_loader(e, receiver)?,
                ("getDeclaredConstructors" | "getConstructors" | "getDeclaredFields", []) => {
                    use crate::java::class_queries::reflection::{declared_members, Members};
                    let kind = match target.name.as_str() {
                        "getConstructors" => Members::PublicConstructors,
                        "getDeclaredConstructors" => Members::Constructors,
                        _ => Members::Fields,
                    };
                    declared_members(e, receiver, kind)?
                }
                ("getField" | "getDeclaredField", [name]) => {
                    let lookup = if target.name == "getField" {
                        crate::java::class_queries::reflection::public_field
                    } else {
                        crate::java::class_queries::reflection::declared_field
                    };
                    lookup(e, receiver, reflection_reference(name)?)?
                }
                ("getDeclaredMethod" | "getMethod", [name, params]) => {
                    let lookup = if target.name == "getMethod" {
                        crate::java::class_queries::reflection::public_method
                    } else {
                        crate::java::class_queries::reflection::declared_method
                    };
                    lookup(
                        e,
                        receiver,
                        reflection_reference(name)?,
                        reflection_reference(params)?,
                    )?
                }
                ("getConstructor" | "getDeclaredConstructor", [parameters]) => {
                    let lookup = if target.name == "getConstructor" {
                        crate::java::class_queries::reflection::public_constructor
                    } else {
                        crate::java::class_queries::declared_constructor
                    };
                    lookup(e, receiver, reflection_reference(parameters)?)?
                }
                ("loadClass", [Reference(name)]) => {
                    crate::java::class_queries::load_class(e, receiver, *name)?
                }
                _ => return Err(invalid("invalid class query arguments")),
            };
            return Ok(Some(Returned::Reference(id)));
        }
    }
    reflected_call(e, target, receiver, args)
}

fn reflected_call(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    // Access overrides belong to each individual reflected member.
    for owner in [
        "java/lang/reflect/Constructor",
        "java/lang/reflect/Method",
        "java/lang/reflect/Field",
    ] {
        if target.owner != format!("L{owner};")
            || !crate::java::bootstrap::class_query_declared(
                e,
                owner,
                &target.name,
                &target.descriptor,
            )?
        {
            continue;
        }
        return Ok(Some(reflected_member(
            e,
            owner,
            &target.name,
            receiver,
            args,
        )?));
    }
    Ok(None)
}

fn reflected_member(
    e: &mut Engine,
    owner: &str,
    name: &str,
    receiver: u64,
    args: &[Register],
) -> Result<Returned, Error> {
    use crate::java::class_queries::reflection;
    Ok(match (name, args) {
        ("setAccessible", [Word(v @ 0..=1)]) => {
            reflection::set_access(e, receiver, *v != 0)?;
            Returned::Void
        }
        ("isAccessible", []) => Returned::Word(u32::from(reflection::access(e, receiver)?)),
        ("get", [target]) if owner == "java/lang/reflect/Field" => {
            reflection::instance_field(e, receiver, reflection_reference(target)?, None)?
        }
        ("set", [target, value]) if owner == "java/lang/reflect/Field" => {
            reflection::instance_field(
                e,
                receiver,
                reflection_reference(target)?,
                Some(reflection_reference(value)?),
            )?
        }
        ("newInstance", [Reference(a)]) if owner.ends_with("Constructor") => {
            Returned::Reference(reflection::instantiate(e, receiver, *a)?)
        }
        ("newInstance", [Word(0)]) if owner.ends_with("Constructor") => {
            Returned::Reference(reflection::instantiate(e, receiver, 0)?)
        }
        ("invoke", [target, arguments]) if owner.ends_with("Method") => {
            Returned::Reference(reflection::invoke(
                e,
                receiver,
                reflection_reference(target)?,
                reflection_reference(arguments)?,
            )?)
        }
        _ => return Err(invalid("invalid reflected member arguments")),
    })
}

// Android 16 String.java:861, ART native/java_lang_String.cc:36–39,
// mirror/string-inl.h:45–55 (SHA-256 26842f7f05e19fcbd2e3a2378e26860d38b4d761f56458927eaa373f1ba3b086),
// common_throws.cc:837–840 (SHA-256 cee1737d0583389847f96d879c0c31804262869d375bbb05bfd30cd782643327).
fn string_char_at(e: &mut Engine, units: &[u16], index: i32) -> Result<Returned, Error> {
    use crate::java::constructors::throwable;
    if let Some(&unit) = units.get(index as usize) {
        return Ok(Returned::Word(u32::from(unit)));
    }
    let message = format!("length={}; index={index}", units.len());
    Err(Error::UncaughtJavaException {
        object: throwable::construct(
            e,
            "java/lang/StringIndexOutOfBoundsException",
            throwable::Message::Text(&message),
        )?,
    })
}

// String.java:2535–2549,2586–2588,4517–4522. ART native/java_lang_String.cc:70–81
// allocates a fresh String for every proper slice, including empty slices.
fn substring(
    e: &mut Engine,
    receiver: u64,
    units: &[u16],
    begin: i32,
    end: i32,
) -> Result<Returned, Error> {
    use crate::java::constructors::throwable;
    let length = units.len() as i32;
    if begin < 0 || begin > end || end > length {
        let message = format!("begin {begin}, end {end}, length {length}");
        return Err(Error::UncaughtJavaException {
            object: throwable::construct(
                e,
                "java/lang/StringIndexOutOfBoundsException",
                throwable::Message::Text(&message),
            )?,
        });
    }
    if begin == 0 && end == length {
        return Ok(Returned::Reference(receiver));
    }
    Ok(Returned::Reference(
        e.new_utf16_string(&units[begin as usize..end as usize])?,
    ))
}

pub(super) fn invoke(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if target.name == "<init>" {
        return Err(invalid("virtual call to constructor"));
    }
    if crate::java::bootstrap::reference::matches_get(target) {
        if !args.is_empty() {
            return Err(invalid("Reference.get takes no arguments"));
        }
        return crate::java::bootstrap::reference::get(e, target, receiver)
            .map(|id| Some(Returned::Reference(id)));
    }
    if matches!(target.name.as_str(), "getCause" | "getTargetException")
        && crate::java::constructors::throwable::lookup_owner(
            e,
            &crate::java::classes::name(&target.owner)?,
            &target.name,
            &target.descriptor,
        )?
        .is_some()
    {
        if !args.is_empty() {
            return Err(invalid("unexpected Throwable cause argument"));
        }
        return crate::java::constructors::throwable::cause::invoke(
            e,
            target,
            receiver,
            Dispatch::Virtual,
        )
        .map(Returned::Reference)
        .map(Some);
    }
    if target.owner == "Ljava/lang/Enum;"
        && crate::java::bootstrap::enum_access::declared(
            e,
            "java/lang/Enum",
            &target.name,
            &target.descriptor,
        )?
    {
        return crate::java::bootstrap::enum_access::invoke(e, receiver, &target.name, args)
            .map(Some);
    }
    if target.owner == "Landroid/app/ActivityManager;"
        && crate::java::bootstrap::activity_manager::processes::declared(
            e,
            "android/app/ActivityManager",
            &target.name,
            &target.descriptor,
        )?
    {
        return crate::java::bootstrap::activity_manager::processes::invoke(e, receiver, args)
            .map(Some);
    }
    if target.owner == "Landroid/content/pm/LauncherApps;"
        && crate::java::bootstrap::launcher_callbacks::declared(
            e,
            "android/content/pm/LauncherApps",
            &target.name,
            &target.descriptor,
        )?
    {
        return crate::java::bootstrap::launcher_callbacks::invoke(e, receiver, args).map(Some);
    }
    if target.owner == "Landroid/content/UriMatcher;"
        && crate::java::bootstrap::uri_matcher::declared(
            e,
            "android/content/UriMatcher",
            &target.name,
            &target.descriptor,
        )?
    {
        return crate::java::bootstrap::uri_matcher::invoke(e, receiver, &target.name, args)
            .map(Some);
    }
    if target.owner == "Landroid/net/Uri$Builder;"
        && crate::java::bootstrap::uri::builder::declared(
            e,
            "android/net/Uri$Builder",
            &target.name,
            &target.descriptor,
        )?
    {
        return crate::java::bootstrap::uri::builder::invoke(e, receiver, &target.name, args)
            .map(Some);
    }
    if let Some(result) = reflection_call(e, target, receiver, args)? {
        return Ok(Some(result));
    }
    if target.owner == "Ljava/lang/Comparable;"
        && target.name == "compareTo"
        && target.descriptor == "(Ljava/lang/Object;)I"
        && strings::is_string(e, receiver)
    {
        return string_call(e, target, receiver, args);
    }
    if target.owner != "Ljava/lang/String;" {
        return non_string(e, target, receiver, args);
    }
    string_call(e, target, receiver, args)
}

mod string_ops;

#[allow(clippy::too_many_lines)]
fn string_call(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if !native_methods::check_string_declaration(e, &target.name, &target.descriptor)? {
        return Ok(None);
    }
    if receiver == 0 {
        return Err(Error::InvalidJavaObject(
            "null virtual String receiver".into(),
        ));
    }
    let contents = strings::contents(e, receiver)?;
    let value = match (target.name.as_str(), args) {
        ("length", []) => Returned::Word(contents.len() as u32),
        ("trim", []) => Returned::Reference(strings::trim(e, receiver, &contents)?),
        ("split", _) => Returned::Reference(super::string_split::invoke(
            e,
            receiver,
            &contents,
            &target.descriptor,
            args,
        )?),
        ("isEmpty", []) => Returned::Word(u32::from(contents.is_empty())),
        ("hashCode", []) => Returned::Word(strings::hash_code(e, receiver)?),
        ("toString", []) => Returned::Reference(receiver),
        ("getBytes", []) => {
            let charset = crate::java::bootstrap::charset::default_charset(e)?;
            Returned::Reference(crate::java::string_factories::encode(
                e, charset, &contents,
            )?)
        }
        ("getBytes", [Reference(charset)]) => Returned::Reference(
            crate::java::string_factories::encode(e, *charset, &contents)?,
        ),
        ("getBytes", [Word(0)]) => {
            return Err(Error::UncaughtJavaException {
                object: crate::java::constructors::throwable::throw_null(e)?,
            });
        }
        ("toCharArray", []) => {
            return native_methods::invoke_virtual(e, target, receiver)
                .map(|id| id.map(Returned::Reference))
        }
        ("substring", [Word(begin)]) => {
            substring(e, receiver, &contents, *begin as i32, contents.len() as i32)?
        }
        ("getChars", _) => string_get_chars(e, &contents, args)?,
        ("substring" | "subSequence", [Word(begin), Word(end)]) => {
            substring(e, receiver, &contents, *begin as i32, *end as i32)?
        }
        ("charAt", [Word(index)]) => string_char_at(e, &contents, *index as i32)?,
        ("replace", [Word(old), Word(new)]) => {
            let old = *old as u16;
            let new = *new as u16;
            let replaced: Vec<_> = contents
                .iter()
                .map(|unit| if *unit == old { new } else { *unit })
                .collect();
            if replaced == *contents {
                Returned::Reference(receiver)
            } else {
                Returned::Reference(e.new_utf16_string(&replaced)?)
            }
        }
        ("startsWith", [Reference(other)]) => Returned::Word(u32::from(
            contents.starts_with(&strings::contents(e, *other)?),
        )),
        ("startsWith", [Reference(other), Word(start)]) => {
            let prefix = strings::contents(e, *other)?;
            let matches = contents
                .get(*start as usize..)
                .is_some_and(|rest| rest.starts_with(&prefix));
            Returned::Word(u32::from(matches))
        }
        ("endsWith", [Reference(other)]) => Returned::Word(u32::from(
            contents.ends_with(&strings::contents(e, *other)?),
        )),
        ("regionMatches", [Word(start), other, Word(offset), Word(count)]) => {
            let other = match other {
                Reference(id) => *id,
                Word(0) => 0,
                _ => return Err(invalid("regionMatches requires a String reference")),
            };
            Returned::Word(u32::from(region_matches(
                e,
                &contents,
                *start as i32,
                other,
                *offset as i32,
                *count as i32,
                false,
            )?))
        }
        (
            "regionMatches",
            [Word(ignore_case), Word(start), other, Word(offset), Word(count)],
        ) => {
            let other = match other {
                Reference(id) => *id,
                Word(0) => 0,
                _ => return Err(invalid("regionMatches requires a String reference")),
            };
            Returned::Word(u32::from(region_matches(
                e,
                &contents,
                *start as i32,
                other,
                *offset as i32,
                *count as i32,
                *ignore_case != 0,
            )?))
        }
        ("equals", [Reference(other)]) => {
            // Validate non-string handles before treating them as unequal.
            assignability::reference(e, *other, "Ljava/lang/Object;")?;
            let equal = *other == receiver
                || (strings::is_string(e, *other) && strings::contents(e, *other)? == contents);
            Returned::Word(u32::from(equal))
        }
        ("equals", [Word(0)]) => Returned::Word(0),
        _ => string_ops::invoke(e, target, receiver, &contents, args)?,
    };
    Ok(Some(value))
}

#[cfg(test)]
mod binder_tests;
#[cfg(test)]
mod integer_tests;
#[cfg(test)]
mod profile_tests;
#[cfg(test)]
mod tests;

#[cfg(test)]
mod map_tests {
    use super::*;
    use crate::java::bytecode::file_jni_tests::{call, method};
    use crate::java::{
        bootstrap::{concurrent_map::tests::fixture, new_default},
        boxed,
    };
    use crate::jni;

    #[test]
    fn map_virtual_dispatch_and_jni_share_references_and_instance_method_ids() {
        let mut e = fixture();
        jni::install_jvm(&mut e).unwrap();
        let map = new_default(
            &mut e,
            crate::java::map_lookup::MAP,
            "Ljava/util/concurrent/ConcurrentHashMap;",
        )
        .unwrap();
        let key = boxed::new_integer(&mut e, 5).unwrap();
        let cached = crate::java::bootstrap::value_of(&mut e, 5).unwrap();
        let first = e.new_string("first").unwrap();
        let second = e.new_string("second").unwrap();
        let mirror = e.intern_class(crate::java::map_lookup::MAP).unwrap();
        let class = call(&mut e, 21, &[mirror]);
        let receiver = call(&mut e, 21, &[map]);
        let key_ref = call(&mut e, 21, &[cached]);
        let second_ref = call(&mut e, 21, &[second]);
        let get_desc = "(Ljava/lang/Object;)Ljava/lang/Object;";
        let put_desc = "(Ljava/lang/Object;Ljava/lang/Object;)Ljava/lang/Object;";
        let get_id = method(&mut e, class, "get", get_desc);
        let put_id = method(&mut e, class, "put", put_desc);
        let target = |name: &str, descriptor: &str| MemberReference {
            owner: "Ljava/util/concurrent/ConcurrentHashMap;".into(),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        assert!(matches!(
            invoke(
                &mut e,
                &target("put", put_desc),
                map,
                &[Reference(key), Reference(first)]
            )
            .unwrap(),
            Some(Returned::Reference(0))
        ));
        let found = call(&mut e, 34, &[receiver, get_id, key_ref]);
        let first_ref = call(&mut e, 21, &[first]);
        assert_eq!(call(&mut e, 24, &[found, first_ref]), 1);
        let old = call(&mut e, 34, &[receiver, put_id, key_ref, second_ref]);
        assert_eq!(call(&mut e, 24, &[old, first_ref]), 1);
        assert!(matches!(invoke(&mut e,&target("get",get_desc),map,
            &[Reference(key)]).unwrap(),Some(Returned::Reference(id)) if id == second));
        for null in [Word(0), Reference(0)] {
            assert!(matches!(
                invoke(
                    &mut e,
                    &target("put", put_desc),
                    map,
                    &[null, Reference(first)]
                ),
                Err(Error::UncaughtJavaException { .. })
            ));
        }
        let name = e.alloc_data(4, 8).unwrap();
        e.write(name, b"put\0").unwrap();
        let desc = e.alloc_data(put_desc.len() as u64 + 1, 8).unwrap();
        e.write(desc, format!("{put_desc}\0").as_bytes()).unwrap();
        let env = jni::install_env(&mut e).unwrap().0;
        e.set_ret(env).unwrap();
        for (i, arg) in [class, name, desc].into_iter().enumerate() {
            e.uc.reg_write(crate::reg_x(i as u32 + 1), arg).unwrap();
        }
        assert!(matches!(
            jni::guest_call(&mut e, 113),
            Err(Error::JavaMethodUnavailable {
                is_static: true,
                ..
            })
        ));
    }
}

#[cfg(test)]
mod capacity_tests {
    use super::*;
    #[test]
    fn total_space_wide_result_flows_into_string_value_of_long() {
        let mut e = Engine::new().unwrap();
        e.configure_java_file_properties("/", None, None, None)
            .unwrap();
        crate::java::classes::initialize_engine(&mut e, "java/io/File", 1).unwrap();
        let id =
            crate::java::instances::allocate(&mut e, "java/io/File", "Ljava/io/File;").unwrap();
        let path = e.new_string("/data").unwrap();
        crate::java::file::initialize(&mut e, id, path).unwrap();
        e.configure_filesystem_statistics(
            "/data",
            crate::FilesystemStatistics {
                magic: 0,
                block_size: 8192,
                fragment_size: 4096,
                blocks: 1_000_000,
                free_blocks: 0,
                available_blocks: 0,
                files: 0,
                free_files: 0,
                name_length: 255,
                flags: 0,
            },
        )
        .unwrap();
        let target = MemberReference {
            owner: "Ljava/io/File;".into(),
            name: "getTotalSpace".into(),
            descriptor: "()J".into(),
        };
        assert!(file_method(&mut e, &target, id, &[Register::Word(1)]).is_err());
        let Some(Returned::Wide(value)) = file_method(&mut e, &target, id, &[]).unwrap() else {
            panic!("expected long");
        };
        assert_eq!(value, 4_096_000_000);
        let method = droidvm_apk::dex::Method {
            name: "valueOf".into(),
            descriptor: "(J)Ljava/lang/String;".into(),
            access_flags: 9,
            code: None,
        };
        let Some(Returned::Reference(text)) = super::super::jni_static::bootstrap(
            &mut e,
            "java/lang/String",
            &method,
            &[
                Register::Word(value as u32),
                Register::Word((value >> 32) as u32),
            ],
        )
        .unwrap() else {
            panic!("expected String");
        };
        assert_eq!(
            crate::strings::contents(&e, text).unwrap().as_ref(),
            "4096000000".encode_utf16().collect::<Vec<_>>()
        );
    }
}
