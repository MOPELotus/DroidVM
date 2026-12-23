//! Android ARM64 JNI static invocations with direct, `va_list` or `jvalue` arguments.
//! Dispatch to verified SDK bodies or to declared static DEX methods.
use super::{execute_static, Returned};
use crate::{
    java::{bootstrap::settings, classes, Descriptor, Type},
    Engine, Error, RegisterARM64,
};
use std::sync::Arc;

fn invalid(message: &str) -> Error {
    Error::InvalidJavaMethod(message.into())
}

pub(super) fn family(result: Option<&Type>) -> Result<u32, Error> {
    Ok(match result {
        Some(Type::Object(_) | Type::Array(..)) => 114,
        Some(Type::Primitive(b'Z')) => 117,
        Some(Type::Primitive(b'B')) => 120,
        Some(Type::Primitive(b'C')) => 123,
        Some(Type::Primitive(b'S')) => 126,
        Some(Type::Primitive(b'I')) => 129,
        Some(Type::Primitive(b'J')) => 132,
        Some(Type::Primitive(b'F')) => 135,
        Some(Type::Primitive(b'D')) => 138,
        None => 141,
        _ => return Err(invalid("invalid static JNI return type")),
    })
}

pub(super) fn callback_result(
    engine: &mut Engine,
    result: Option<&Type>,
    answer: &crate::java::HostCallbackResult,
) -> Result<Returned, Error> {
    use crate::java::HostCallbackResult;
    Ok(match *answer {
        HostCallbackResult::Void => Returned::Void,
        HostCallbackResult::Boolean(v) => Returned::Word(u32::from(v)),
        HostCallbackResult::Int(v) => Returned::Word(v as u32),
        HostCallbackResult::Long(v) => Returned::Wide(v as u64),
        HostCallbackResult::Reference(id) => {
            let Some(ty @ (Type::Object(_) | Type::Array(..))) = result else {
                return Err(invalid("expected reference callback descriptor"));
            };
            super::returns::check_reference(Some(engine), id, &super::type_descriptor(ty))?;
            Returned::Reference(id)
        }
    })
}

// Only uncaught guest exceptions become pending at a JNI call boundary.
// Interpreter and argument errors still propagate to the host.
pub(super) fn publish_managed(
    e: &mut Engine,
    base: u32,
    result: Result<Returned, Error>,
) -> Result<(), Error> {
    let value = match result {
        Err(Error::UncaughtJavaException { object }) => {
            crate::jni::raise(e, object)?;
            match base {
                114 => Returned::Reference(0),
                132 | 138 => Returned::Wide(0),
                141 => Returned::Void,
                _ => Returned::Word(0),
            }
        }
        result => result?,
    };
    publish(e, base, value)
}

pub(super) fn publish(engine: &mut Engine, base: u32, result: Returned) -> Result<(), Error> {
    match (base, result) {
        (114, Returned::Reference(r)) | (132, Returned::Wide(r)) => engine.set_ret(r),
        (117, Returned::Word(w)) => engine.set_ret(u64::from(w as u8)),
        (120, Returned::Word(w)) => engine.set_ret(u64::from(i32::from(w as i8) as u32)),
        (123, Returned::Word(w)) => engine.set_ret(u64::from(w as u16)),
        (126, Returned::Word(w)) => engine.set_ret(u64::from(i32::from(w as i16) as u32)),
        (129, Returned::Word(w)) => engine.set_ret(u64::from(w)),
        (135, Returned::Word(w)) => {
            engine.uc.reg_write(RegisterARM64::S0, u64::from(w))?;
            Ok(())
        }
        (138, Returned::Wide(bits)) => {
            engine.uc.reg_write(RegisterARM64::D0, bits)?;
            Ok(())
        }
        (141, Returned::Void) => Ok(()),
        _ => Err(invalid("static JNI result does not match entry point")),
    }
}

fn system(
    e: &mut Engine,
    method: &droidvm_apk::dex::Method,
    arguments: &[super::Register],
) -> Result<Returned, Error> {
    let reference = |arg: &super::Register| match arg {
        super::Register::Reference(id) => Ok(*id),
        super::Register::Word(0) => Ok(0),
        _ => Err(invalid("expected System reference")),
    };
    if method.name == "arraycopy" {
        use super::Register::Word;
        let [src, Word(from), dst, Word(to), Word(count)] = arguments else {
            return Err(invalid("invalid System.arraycopy arguments"));
        };
        crate::java::arrays::arraycopy::copy(
            e,
            reference(src)?,
            *from as i32,
            reference(dst)?,
            *to as i32,
            *count as i32,
        )?;
        return Ok(Returned::Void);
    }
    let pair = method.descriptor == crate::java::system_methods::WITH_DEFAULT;
    let (name, default) = match arguments {
        [arg] if !pair => (reference(arg)?, 0),
        [arg, fallback] if pair => (reference(arg)?, reference(fallback)?),
        _ => return Err(invalid("wrong System argument count")),
    };
    if method.name == "getProperty" {
        return crate::java::system_methods::get_property(e, name, default)
            .map(Returned::Reference);
    }
    if method.name == "loadLibrary" {
        crate::java::system_methods::load_library(e, name)?;
        return Ok(Returned::Void);
    }
    crate::java::system_methods::map_name(e, name).map(Returned::Reference)
}

fn base64_call(
    e: &mut Engine,
    class: &str,
    method: &droidvm_apk::dex::Method,
    arguments: &[super::Register],
) -> Result<Option<Returned>, Error> {
    if !crate::java::bootstrap::base64::declared(e, class, &method.name, &method.descriptor)? {
        return Ok(None);
    }
    crate::java::bootstrap::base64::invoke(e, &method.name, &method.descriptor, arguments)
        .map(|id| Some(Returned::Reference(id)))
}

fn process_or_binder(
    e: &mut Engine,
    class: &str,
    method: &droidvm_apk::dex::Method,
    arguments: &[super::Register],
) -> Result<Option<Returned>, Error> {
    if class == crate::java::bootstrap::binder::OWNER {
        return crate::java::bootstrap::binder::identity::invoke(e, method, arguments);
    }
    if crate::java::bootstrap::process::declared(e, class, &method.name, &method.descriptor)? {
        return crate::java::bootstrap::process::invoke(e, &method.name, arguments).map(Some);
    }
    Ok(None)
}

// Shared by verified DEX invoke-static and JNI CallStatic*Method callers.
// They have already linked and initialized the exact owner.
pub(super) fn bootstrap(
    e: &mut Engine,
    class: &str,
    method: &droidvm_apk::dex::Method,
    arguments: &[super::Register],
) -> Result<Option<Returned>, Error> {
    if let Some(call) = crate::java::bootstrap::providers::resolve(
        e,
        class,
        &method.name,
        &method.descriptor,
        true,
    )? {
        return call(e, None, &method.name, &method.descriptor, arguments).map(Some);
    }
    if class == "java/lang/Class"
        && method.name == "forName"
        && matches!(
            method.descriptor.as_str(),
            super::super::class_queries::EXPLICIT | super::super::class_queries::WITH_LOADER
        )
    {
        return super::super::class_queries::explicit_for_name(e, &method.descriptor, arguments)
            .map(|id| Some(Returned::Reference(id)));
    }
    if let Some(result) = base64_call(e, class, method, arguments)? {
        return Ok(Some(result));
    }
    if string_value::declared(e, class, &method.name, &method.descriptor)? {
        return string_value::invoke(e, &method.descriptor, arguments)
            .map(|id| Some(Returned::Reference(id)));
    }
    if super::string_format::declared(e, class, &method.name, &method.descriptor)? {
        return super::string_format::invoke(e, arguments).map(|id| Some(Returned::Reference(id)));
    }
    if class == "java/lang/String"
        && method.name == "format"
        && method.descriptor
            == "(Ljava/util/Locale;Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;"
        && crate::java::native_methods::string_flags(&method.name, &method.descriptor) == Some(0x89)
    {
        return Err(Error::JavaLinkingUnavailable(
            "String.format(Locale, String, Object[]) unavailable".into(),
        ));
    }
    if crate::java::thread_current::declared(e, class, &method.name, &method.descriptor, true)? {
        return thread_method(e, &method.name, arguments).map(Some);
    }
    if crate::java::access_controller::declared(e, class, &method.name, &method.descriptor)? {
        if !arguments.is_empty() {
            return Err(invalid("AccessController.getContext takes no arguments"));
        }
        return Ok(Some(Returned::Reference(
            crate::java::access_controller::get_context(e)?,
        )));
    }
    if crate::java::bootstrap::charset::declared(e, class, &method.name, &method.descriptor)? {
        return charset_call(e, &method.name, arguments).map(Some);
    }
    if crate::java::bootstrap::message::declared(e, class, &method.name, &method.descriptor)? {
        return crate::java::bootstrap::message::invoke_obtain(e, &method.descriptor, arguments)
            .map(|id| Some(Returned::Reference(id)));
    }
    if crate::java::bootstrap::process_name::declared(e, class, &method.name, &method.descriptor)? {
        if !arguments.is_empty() {
            return Err(invalid("process name lookup takes no arguments"));
        }
        return crate::java::bootstrap::process_name::current(e)
            .map(|id| Some(Returned::Reference(id)));
    }
    if crate::java::bootstrap::looper::declared(e, class, &method.name, &method.descriptor)? {
        return looper_lookup(e, &method.name, arguments).map(Some);
    }
    if crate::java::bootstrap::environment::declared(e, class, &method.name, &method.descriptor)? {
        if !arguments.is_empty() {
            return Err(invalid("Environment directory getter takes no arguments"));
        }
        return Ok(Some(Returned::Reference(environment_directory(
            e,
            &method.name,
        )?)));
    }
    if crate::java::bootstrap::text_utils::declared(e, class, &method.name, &method.descriptor)? {
        return is_empty(e, arguments).map(Some);
    }
    if crate::java::bootstrap::uuid::declared(e, class, &method.name, &method.descriptor, true)? {
        return crate::java::bootstrap::uuid::invoke(e, &method.name, arguments).map(Some);
    }
    if let Some(result) = process_or_binder(e, class, method, arguments)? {
        return Ok(Some(result));
    }
    if settings::declared(e, class, &method.name, &method.descriptor)? {
        return setting_value(e, arguments).map(Some);
    }
    log_or_system(e, class, method, arguments)
}

fn log_or_system(
    e: &mut Engine,
    class: &str,
    method: &droidvm_apk::dex::Method,
    arguments: &[super::Register],
) -> Result<Option<Returned>, Error> {
    if crate::java::bootstrap::log::declared(e, class, &method.name, &method.descriptor)? {
        let reference = |r: &super::Register| match r {
            super::Register::Reference(id) => Ok(*id),
            super::Register::Word(0) => Ok(0),
            _ => Err(invalid("expected log string reference")),
        };
        if method.name == "getStackTraceString" {
            let [ex] = arguments else {
                return Err(invalid("expected one throwable"));
            };
            return crate::java::bootstrap::log::trace_string(e, reference(ex)?)
                .map(|id| Some(Returned::Reference(id)));
        }
        let traced = method.descriptor == crate::java::bootstrap::log::WITH_TRACE;
        let (tag, msg, exception) = match arguments {
            [tag, msg] if !traced => (tag, msg, None),
            [tag, msg, ex] if traced => (tag, msg, Some(reference(ex)?)),
            _ => return Err(invalid("unexpected Log arguments")),
        };
        return crate::java::bootstrap::log::invoke(
            e,
            &method.name,
            reference(tag)?,
            reference(msg)?,
            exception,
        )
        .map(|v| Some(Returned::Word(v)));
    }
    if crate::java::system_methods::declared(e, class, &method.name, &method.descriptor)? {
        return system(e, method, arguments).map(Some);
    }
    if matches!(
        class,
        crate::java::system_clock::OWNER | crate::java::system_clock::SYSTEM
    ) {
        if !arguments.is_empty() {
            return Err(invalid("SystemClock method takes no arguments"));
        }
        let time = crate::java::system_clock::invoke(e, class, method)?;
        return Ok(Some(Returned::Wide(time)));
    }
    collection_or_path(e, class, method, arguments)
}

fn collection_or_path(
    e: &mut Engine,
    class: &str,
    method: &droidvm_apk::dex::Method,
    arguments: &[super::Register],
) -> Result<Option<Returned>, Error> {
    if let Some(result) = super::cow::as_list::invoke(e, class, method, arguments)? {
        return Ok(Some(result));
    }
    if crate::java::bootstrap::executors::declared(e, class, &method.name, &method.descriptor)? {
        return crate::java::bootstrap::executors::invoke(e, &method.name, arguments)
            .map(|id| Some(Returned::Reference(id)));
    }
    if class == crate::java::bootstrap::choreographer::OWNER {
        return crate::java::bootstrap::choreographer::invoke(e, method, arguments).map(Some);
    }
    if class == crate::java::bootstrap::trace::OWNER {
        return crate::java::bootstrap::trace::invoke(e, method, arguments).map(Some);
    }
    if class == crate::java::bootstrap::work_source::OWNER {
        return crate::java::bootstrap::work_source::invoke(e, method, arguments).map(Some);
    }
    if let Some(id) = crate::java::bootstrap::uri::invoke(e, class, method, arguments)? {
        return Ok(Some(Returned::Reference(id)));
    }
    if let Some(result) = preference_manager::invoke(e, class, method, arguments)? {
        return Ok(Some(result));
    }
    if let Some(id) = crate::java::arrays::copy_of::invoke(e, class, method, arguments)? {
        return Ok(Some(Returned::Reference(id)));
    }
    if crate::java::bootstrap::date_format::declared(e, class, &method.name, &method.descriptor)? {
        return crate::java::bootstrap::date_format::static_call(e, class, &method.name, arguments)
            .map(Some);
    }
    if class == super::network_interface::CLASS
        && super::network_interface::declared(e, class, &method.name, &method.descriptor)?
    {
        return super::network_interface::enumerate(e).map(Some);
    }
    if crate::java::bootstrap::unmodifiable_map::declared(
        e,
        class,
        &method.name,
        &method.descriptor,
    )? {
        return crate::java::bootstrap::unmodifiable_map::invoke(e, arguments).map(Some);
    }
    if super::synchronized_list::declared_static(e, class, &method.name, &method.descriptor)? {
        return super::synchronized_list::factory(e, arguments).map(Some);
    }
    if class == super::cow::COLLECTIONS
        && super::cow::declared(e, class, &method.name, &method.descriptor)?
    {
        if method.name == "emptyList" {
            return super::cow::singleton::empty_list(e, arguments).map(Some);
        }
        if method.name == "singletonList" {
            return super::cow::singleton::factory(e, arguments).map(Some);
        }
        return super::cow::enumeration(e, arguments).map(Some);
    }
    if crate::java::dex_path::declared(e, class, &method.name, &method.descriptor)? {
        return path_method(e, &method.name, arguments).map(Some);
    }
    primitive_method(e, class, method, arguments)
}

fn setting_value(e: &mut Engine, arguments: &[super::Register]) -> Result<Returned, Error> {
    use super::Register::{Reference, Word};
    let [Reference(resolver), name] = arguments else {
        return Err(invalid("expected ContentResolver and setting name"));
    };
    let name = match name {
        Reference(id) => *id,
        Word(0) => 0,
        _ => return Err(invalid("expected setting name reference")),
    };
    settings::get_string(e, *resolver, name).map(Returned::Reference)
}
fn looper_lookup(e: &mut Engine, name: &str, args: &[super::Register]) -> Result<Returned, Error> {
    if !args.is_empty() {
        return Err(invalid("Looper lookup takes no arguments"));
    }
    let id = match name {
        "getMainLooper" => e.main_looper()?,
        "myLooper" => e.my_looper()?,
        _ => return Err(invalid("unknown Looper lookup")),
    };
    Ok(Returned::Reference(id))
}

fn path_method(e: &mut Engine, name: &str, args: &[super::Register]) -> Result<Returned, Error> {
    use super::Register::{Reference, Word};
    use crate::java::dex_path;
    let reference = |arg: &super::Register| match arg {
        Reference(id) => Ok(*id),
        Word(0) => Ok(0),
        _ => Err(invalid("expected path reference")),
    };
    let result = match (name, args) {
        ("splitPaths", [arg, Word(flag @ 0..=1)]) => {
            dex_path::split(e, reference(arg)?, *flag != 0)?
        }
        ("makePathElements", [arg]) => dex_path::elements(e, reference(arg)?)?,
        _ => return Err(invalid("unexpected DexPathList arguments")),
    };
    Ok(Returned::Reference(result))
}

fn primitive_method(
    e: &mut Engine,
    class: &str,
    method: &droidvm_apk::dex::Method,
    arguments: &[super::Register],
) -> Result<Option<Returned>, Error> {
    if crate::java::bootstrap::color::declared(e, class, &method.name, &method.descriptor)? {
        let [super::Register::Word(color)] = arguments else {
            return Err(invalid("Color.pack expects one int"));
        };
        return crate::java::bootstrap::color::pack(e, *color).map(|v| Some(Returned::Wide(v)));
    }
    if crate::java::bootstrap::math_random::declared(e, class, &method.name, &method.descriptor)? {
        if !arguments.is_empty() {
            return Err(invalid("Math.random takes no arguments"));
        }
        return crate::java::bootstrap::math_random::next(e)
            .map(|v| Some(Returned::Wide(v.to_bits())));
    }
    if crate::java::bootstrap::character::declared(e, class, &method.name, &method.descriptor)? {
        return crate::java::bootstrap::character::invoke(&method.name, arguments).map(Some);
    }
    if !crate::java::boxed::declared(e, class, &method.name, &method.descriptor, true)? {
        return Ok(None);
    }
    if method.name == "parseInt" {
        return integer_parse::invoke(e, &method.descriptor, arguments)
            .map(|v| Some(Returned::Word(v as u32)));
    }
    if matches!(class, crate::java::boxed::LONG | crate::java::boxed::DOUBLE) {
        let [super::Register::Word(lo), super::Register::Word(hi)] = arguments else {
            return Err(invalid("expected a wide primitive for valueOf"));
        };
        let value = u64::from(*lo) | (u64::from(*hi) << 32);
        let id = if class == crate::java::boxed::DOUBLE {
            crate::java::boxed::double_value_of(e, value)?
        } else {
            crate::java::boxed::long_value_of(e, value as i64)?
        };
        return Ok(Some(Returned::Reference(id)));
    }
    let [super::Register::Word(word)] = arguments else {
        return Err(invalid("expected one primitive argument for valueOf"));
    };
    let handle = match class {
        crate::java::boxed::INTEGER => crate::java::bootstrap::value_of(e, *word as i32)?,
        crate::java::boxed::BOOLEAN if *word <= 1 => {
            crate::java::bootstrap::boolean::value_of(e, *word != 0)?
        }
        _ => return Err(invalid("invalid primitive valueOf argument")),
    };
    Ok(Some(Returned::Reference(handle)))
}

pub(crate) fn call(engine: &mut Engine, slot: u32) -> Result<(), Error> {
    if crate::jni::pending(engine).is_some() {
        return Err(Error::JniContext(
            "JNI static call with pending exception".into(),
        ));
    }
    let class = engine.arg(0)?;
    let key = super::jni_method(engine)?;
    if !key.is_static
        || !crate::java::method_ids::owner_matches(engine, class, &key)
        || key.name.starts_with('<')
    {
        return Err(invalid("static JNI class or method ID mismatch"));
    }
    let signature = Descriptor::parse(&key.descriptor)?;
    let base = family(signature.result.as_ref())?;
    if !(base..base + 3).contains(&slot) {
        return Err(invalid("static JNI slot differs from declared result"));
    }
    let owner = engine
        .java_methods
        .classes
        .get(&key.class)
        .ok_or_else(|| invalid("static JNI owner is not loaded"))?;
    let source = owner.source.clone();
    let definition = Arc::clone(&owner.definition);
    let method = definition
        .methods
        .iter()
        .find(|m| m.name == key.name && m.descriptor == key.descriptor)
        .ok_or_else(|| invalid("static JNI method declaration missing"))?;
    if method.access_flags & 8 == 0 {
        return Err(invalid("JNI method is not static"));
    }
    let arguments = super::jni_arguments(engine, slot - base, &signature.parameters)?;
    let result = (|| {
        // An explicitly registered host answer replaces the DEX body. The
        // class is still initialized first, so its declared state is unchanged.
        classes::initialize_engine(engine, &key.class, engine.current_tid)?;
        if let Some(answer) = engine
            .static_callback(&key.class, &key.name, &key.descriptor)
            .cloned()
        {
            return callback_result(engine, signature.result.as_ref(), &answer);
        }
        if let Some(result) = bootstrap(engine, &key.class, method, &arguments)? {
            return Ok(result);
        }
        execute_static(
            &key.class,
            method,
            source.as_deref(),
            &arguments,
            Some(engine),
        )
    })();
    publish_managed(engine, base, result)
}

// TextUtils.java:595–597 short-circuits null, then invokes length() once.
fn is_empty(e: &mut Engine, args: &[super::Register]) -> Result<Returned, Error> {
    use super::Register::{Reference, Word};
    let id = match args {
        [Reference(0) | Word(0)] => return Ok(Returned::Word(1)),
        [Reference(id)] => *id,
        _ => return Err(invalid("TextUtils.isEmpty expects a CharSequence")),
    };
    if e.java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == crate::java::builder::OWNER)
    {
        return Ok(Returned::Word(u32::from(
            crate::java::builder::length(e, id)? == 0,
        )));
    }
    if crate::strings::is_string(e, id) {
        return Ok(Returned::Word(u32::from(
            crate::strings::contents(e, id)?.is_empty(),
        )));
    }
    let target = droidvm_apk::dex::MemberReference {
        owner: "Ljava/lang/CharSequence;".into(),
        name: "length".into(),
        descriptor: "()I".into(),
    };
    let frame = super::native_virtual::managed(
        e,
        "android/text/TextUtils",
        &target,
        args,
        crate::java::linking::Dispatch::Interface,
    )?;
    let Returned::Word(length) = super::execute_entry(frame, Some(e))? else {
        return Err(invalid("invalid CharSequence.length return type"));
    };
    Ok(Returned::Word(u32::from(length == 0)))
}

#[cfg(test)]
mod binder_tests;
mod integer_parse;
#[cfg(test)]
mod integer_tests;
pub(in crate::java) mod preference_manager;
#[cfg(test)]
mod process_tests;
#[cfg(test)]
mod settings_tests;
#[cfg(test)]
mod string_tests;
pub(in crate::java) mod string_value;
#[cfg(test)]
mod text_tests;
#[cfg(test)]
mod trace_tests;
#[cfg(test)]
mod uri_tests;
#[cfg(test)]
mod work_source_tests;

#[cfg(test)]
#[test]
fn pack_srgb_preserves_argb_bits_across_jni_entry_forms() {
    use super::file_jni_tests::{argument, call};
    let mut e = Engine::new().unwrap();
    crate::jni::install_jvm(&mut e).unwrap();
    let class = e.intern_class("android/graphics/Color").unwrap();
    let [name, signature] = ["pack", "(I)J"].map(|s| {
        let addr = e.alloc_data(s.len() as u64 + 1, 8).unwrap();
        e.write(addr, format!("{s}\0").as_bytes()).unwrap();
        addr
    });
    let method = call(&mut e, 113, &[class, name, signature]);
    assert_ne!(method, 0);
    for (variant, color) in [(0, 0x00ab_cdef), (1, 0xffff_ffff), (2, 0x8000_0012)] {
        let arg = argument(&mut e, variant, color);
        assert_eq!(
            call(&mut e, 132 + variant, &[class, method, arg]),
            color << 32
        );
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        java::{
            classes::{RuntimeClass, State},
            Key,
        },
        jni,
    };
    use droidvm_apk::dex::{Class, Code, Method};
    const OWNER: &str = "test/Statics";
    fn fixture(desc: &str, units: &[u16]) -> Engine {
        let mut e = Engine::new().unwrap();
        let parameters = Descriptor::parse(desc).unwrap().parameter_units as u16;
        let method = Method {
            name: "test".into(),
            descriptor: desc.into(),
            access_flags: 9,
            code: Some(Code {
                registers: parameters,
                incoming: parameters,
                outgoing: 0,
                tries: 0,
                exceptions: None,
                units: units.to_vec(),
            }),
        };
        let class = RuntimeClass::new(Class {
            name: format!("L{OWNER};"),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![method],
        })
        .unwrap();
        e.java_methods.classes.insert(OWNER.into(), class);
        let id = 0x1000_0000;
        e.java_methods.ids.insert(
            Key {
                class: OWNER.into(),
                name: "test".into(),
                descriptor: desc.into(),
                is_static: true,
            },
            id,
        );
        let class = e.intern_class(OWNER).unwrap();
        e.uc.reg_write(RegisterARM64::X1, class).unwrap();
        e.uc.reg_write(RegisterARM64::X2, id).unwrap();
        e
    }

    #[test]
    fn pending_exception_blocks_static_calls_before_argument_reads_and_initialization() {
        let mut e = fixture("(I)I", &[0x000f]);
        let original =
            crate::java::constructors::throwable::no_such_method(&mut e, "missing").unwrap();
        jni::raise(&mut e, original).unwrap();
        let next = e.objects.next;
        // Direct calls receive an int, while V and A calls receive unreadable pointers.
        for (slot, argument) in [(129, 42), (130, 0), (131, 0)] {
            e.uc.reg_write(RegisterARM64::X3, argument).unwrap();
            e.set_ret(17).unwrap();
            assert!(matches!(jni::call(&mut e, slot), Err(Error::JniContext(_))));
            assert_eq!(e.reg(0).unwrap(), 17);
            assert_eq!(jni::pending(&e), Some(original));
            assert_eq!(e.objects.next, next);
            assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
        }
        jni::call(&mut e, 17).unwrap();
        e.uc.reg_write(RegisterARM64::X3, 42).unwrap();
        jni::call(&mut e, 129).unwrap();
        assert_eq!(e.reg(0).unwrap(), 42);
        assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
    }

    #[test]
    fn thrown_guest_objects_reach_jni_without_leaking_stale_return_registers() {
        for (result, slot) in [
            ("Ljava/lang/Object;", 114),
            ("I", 129),
            ("J", 132),
            ("F", 135),
            ("D", 138),
            ("V", 141),
        ] {
            let mut e = fixture(&format!("(Ljava/lang/Throwable;){result}"), &[0x0027]);
            let thrown =
                crate::java::constructors::throwable::no_such_method(&mut e, "throw").unwrap();
            e.uc.reg_write(RegisterARM64::X3, thrown).unwrap();
            e.uc.reg_write(RegisterARM64::D0, u64::MAX).unwrap();
            e.set_ret(u64::MAX).unwrap();
            jni::call(&mut e, slot).unwrap();
            assert_eq!(jni::pending(&e), Some(thrown));
            match slot {
                135 => assert_eq!(e.uc.reg_read(RegisterARM64::S0).unwrap(), 0),
                138 => assert_eq!(e.uc.reg_read(RegisterARM64::D0).unwrap(), 0),
                141 => assert_eq!(e.reg(0).unwrap(), u64::MAX),
                _ => assert_eq!(e.reg(0).unwrap(), 0),
            }
            assert_eq!(e.java_methods.execution_depth, 0);
            assert_eq!(e.java_methods.frames, Vec::new());
        }
    }

    #[test]
    fn failed_initialization_does_not_enter_a_static_jni_body() {
        let mut e = fixture("(I)I", &[0x000f]);
        let cause =
            crate::java::constructors::throwable::no_such_method(&mut e, "missing").unwrap();
        e.java_methods.classes.get_mut(OWNER).unwrap().state = State::Erroneous(cause);
        e.uc.reg_write(RegisterARM64::X3, 123).unwrap();
        e.set_ret(9).unwrap();
        jni::call(&mut e, 129).unwrap();
        assert_eq!(e.reg(0).unwrap(), 0);
        let error = jni::pending(&e).unwrap();
        assert_eq!(
            e.java_instances.values[&error].class,
            "java/lang/NoClassDefFoundError"
        );
        assert_eq!(e.java_methods.execution_steps, 0);
        assert_eq!(e.java_methods.classes[OWNER].state, State::Erroneous(cause));
    }

    #[test]
    fn static_reference_methods_execute_on_all_three_abi_paths() {
        let mut e = fixture("(I[B)[B", &[0x0111]);
        let array = crate::java::arrays::allocate(&mut e, OWNER, "[B", 5).unwrap();
        let args = e.alloc_data(16, 8).unwrap();
        e.write_u64(args, 17).unwrap();
        e.write_u64(args + 8, array).unwrap();
        let list = e.alloc_data(32, 16).unwrap();
        e.write(list, &[0; 32]).unwrap();
        e.write_u64(list, args).unwrap();
        e.uc.reg_write(RegisterARM64::X4, array).unwrap();
        for (slot, argument) in [(114, 17), (115, list), (116, args)] {
            e.uc.reg_write(RegisterARM64::X3, argument).unwrap();
            e.set_ret(0).unwrap();
            jni::call(&mut e, slot).unwrap();
            assert_eq!(e.reg(0).unwrap(), array);
            assert_eq!(e.java_methods.classes[OWNER].state, State::Initialized);
            assert_eq!(e.java_methods.execution_depth, 0);
        }
        assert_eq!(e.read_u64(list).unwrap(), args);
        let wrong = e.new_string("wrong").unwrap();
        e.write_u64(args + 8, wrong).unwrap();
        assert!(jni::call(&mut e, 116).is_err());
        assert_eq!(e.unknown_slots, Vec::<u32>::new());
    }

    #[test]
    fn static_result_family_uses_the_declared_register_and_width() {
        let value = 0x7ff8_dead_9876_fedc;
        for (kind, base, expected) in [
            ("Z", 117, 0xdc),
            ("B", 120, 0xffff_ffdc),
            ("C", 123, 0xfedc),
            ("S", 126, 0xffff_fedc),
            ("I", 129, 0x9876_fedc),
            ("J", 132, value),
            ("F", 135, 0x9876_fedc),
            ("D", 138, value),
        ] {
            let opcode = if matches!(kind, "D" | "J") {
                0x0010
            } else {
                0x000f
            };
            let mut e = fixture(&format!("({kind}){kind}"), &[opcode]);
            let arg = e.alloc_data(8, 8).unwrap();
            e.write_u64(arg, value).unwrap();
            e.uc.reg_write(RegisterARM64::X3, arg).unwrap();
            jni::call(&mut e, base + 2).unwrap();
            let reg = match kind {
                "F" => RegisterARM64::S0,
                "D" => RegisterARM64::D0,
                _ => RegisterARM64::X0,
            };
            assert_eq!(e.uc.reg_read(reg).unwrap(), expected, "{kind}");
        }
        let mut e = fixture("()V", &[0x000e]);
        e.uc.reg_write(RegisterARM64::X3, 0).unwrap();
        for slot in 141..=143 {
            jni::call(&mut e, slot).unwrap();
        }
    }
    #[test]
    fn wrong_id_owner_and_slot_never_enter_the_static_body() {
        let mut e = fixture("()V", &[0x000e]);
        assert!(jni::call(&mut e, 115).is_err());
        e.uc.reg_write(RegisterARM64::X2, 0).unwrap();
        assert!(jni::call(&mut e, 141).is_err());
        e.uc.reg_write(RegisterARM64::X2, 0x1000_0000).unwrap();
        let other = e.intern_class("java/lang/Object").unwrap();
        e.uc.reg_write(RegisterARM64::X1, other).unwrap();
        assert!(jni::call(&mut e, 143).is_err());
        assert_eq!(e.java_methods.classes[OWNER].state, State::Uninitialized);
    }
}

fn thread_method(e: &mut Engine, name: &str, args: &[super::Register]) -> Result<Returned, Error> {
    use super::Register::{Reference, Word};
    use crate::java::fields::{self, Operand};
    const OWNER: &str = "java/lang/Thread";
    let field = || droidvm_apk::dex::MemberReference {
        owner: "Ljava/lang/Thread;".into(),
        name: "defaultUncaughtExceptionHandler".into(),
        descriptor: "Ljava/lang/Thread$UncaughtExceptionHandler;".into(),
    };
    match (name, args) {
        ("currentThread", []) => Ok(Returned::Reference(crate::java::thread_current::current(
            e,
        )?)),
        ("interrupted", []) => Ok(Returned::Word(u32::from(crate::jni::take_interrupt(e)?))),
        ("getDefaultUncaughtExceptionHandler", []) => {
            let Operand::Reference(id) = fields::read(e, OWNER, &field(), 2)? else {
                return Err(invalid("invalid default handler storage"));
            };
            Ok(Returned::Reference(id))
        }
        ("setDefaultUncaughtExceptionHandler", [arg]) => {
            let id = match arg {
                Reference(id) => *id,
                Word(0) => 0,
                _ => return Err(invalid("expected exception handler reference")),
            };
            fields::write(e, OWNER, name, &field(), 2, Operand::Reference(id))?;
            Ok(Returned::Void)
        }
        _ => Err(invalid("invalid static Thread call")),
    }
}

#[test]
fn default_handler_visibility_reset_and_restore() {
    use super::Register::{Reference, Word};
    use crate::java::values::Value;
    let mut e = Engine::new().unwrap();
    let thread = crate::jni::start_main(&mut e).unwrap();
    let group = |name: &str| {
        let Value::Reference(id) = e.java_methods.classes["java/lang/ThreadGroup"].fields
            [&(name.into(), "Ljava/lang/ThreadGroup;".into())]
        else {
            panic!()
        };
        assert_ne!(id, 0);
        id
    };
    let original = group("systemThreadGroup");
    let temporary = group("mainThreadGroup");
    let call = |e: &mut Engine, name: &str, args: &[super::Register]| {
        let owner = "java/lang/Thread";
        let method = crate::java::thread_current::definitions(owner)
            .find(|m| m.name == name)
            .unwrap();
        bootstrap(e, owner, &method, args)
    };
    let get = |e: &mut Engine| {
        call(e, "getDefaultUncaughtExceptionHandler", &[])
            .unwrap()
            .unwrap()
    };
    let set = |e: &mut Engine, arg| call(e, "setDefaultUncaughtExceptionHandler", &[arg]);
    assert_eq!(get(&mut e), Returned::Reference(0));
    set(&mut e, Reference(original)).unwrap();
    set(&mut e, Reference(temporary)).unwrap();
    let tid = e.current_tid;
    e.current_tid = tid + 1;
    assert_eq!(get(&mut e), Returned::Reference(temporary));
    e.current_tid = tid;
    assert!(set(&mut e, Reference(thread)).is_err());
    assert_eq!(get(&mut e), Returned::Reference(temporary));
    set(&mut e, Word(0)).unwrap();
    assert_eq!(get(&mut e), Returned::Reference(0));
    set(&mut e, Reference(original)).unwrap();
    assert_eq!(get(&mut e), Returned::Reference(original));
}

fn charset_call(
    e: &mut Engine,
    name: &str,
    arguments: &[super::Register],
) -> Result<Returned, Error> {
    use super::Register::{Reference, Word};
    use crate::java::bootstrap::charset;
    let value = match (name, arguments) {
        ("defaultCharset", []) => charset::default_charset(e)?,
        ("forName", [Reference(id)]) => charset::for_name(e, *id)?,
        ("forName", [Word(0)]) => charset::for_name(e, 0)?,
        _ => return Err(invalid("invalid Charset static arguments")),
    };
    Ok(Returned::Reference(value))
}

#[cfg(test)]
mod uuid_tests;

#[cfg(test)]
mod directory_tests {
    use super::*;
    #[test]
    fn sdk_directory_dispatch_rejects_arguments_and_preserves_identity() {
        let mut e = Engine::new().unwrap();
        e.configure_java_file_properties("/", None, None, None)
            .unwrap();
        e.configure_application_uid(10000).unwrap();
        for name in [
            "getDataDirectory",
            "getRootDirectory",
            "getDownloadCacheDirectory",
        ] {
            let method = droidvm_apk::dex::Method {
                name: name.into(),
                descriptor: "()Ljava/io/File;".into(),
                access_flags: 9,
                code: None,
            };
            let mut key = crate::java::Key {
                class: "android/os/Environment".into(),
                name: name.into(),
                descriptor: method.descriptor.clone(),
                is_static: true,
            };
            assert!(crate::java::method_ids::discover(&mut e, &key).unwrap());
            let id = crate::java::method_ids::intern(&mut e, &key).unwrap();
            assert_eq!(crate::java::method_ids::intern(&mut e, &key).unwrap(), id);
            key.is_static = false;
            assert!(!crate::java::method_ids::discover(&mut e, &key).unwrap());
            key.is_static = true;
            key.descriptor = "()V".into();
            assert!(!crate::java::method_ids::discover(&mut e, &key).unwrap());
            let first = bootstrap(&mut e, "android/os/Environment", &method, &[]).unwrap();
            let second = bootstrap(&mut e, "android/os/Environment", &method, &[]).unwrap();
            let (Some(Returned::Reference(a)), Some(Returned::Reference(b))) = (first, second)
            else {
                panic!("expected File references");
            };
            assert_eq!(a, b);
            assert!(bootstrap(
                &mut e,
                "android/os/Environment",
                &method,
                &[super::super::Register::Word(1)]
            )
            .is_err());
        }
    }
}

fn environment_directory(e: &mut Engine, name: &str) -> Result<u64, Error> {
    use crate::java::bootstrap::environment;
    match name {
        "getExternalStorageDirectory" => environment::external(e),
        _ => environment::directory(e, name),
    }
}

#[test]
fn explicit_class_lookup_through_jni_defers_then_initializes() {
    use super::file_jni_tests::call;
    use crate::java::{class_queries, classes::State};
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let mirror = e.intern_class("java/lang/Class").unwrap();
    let name = e.new_string("java.util.ArrayList").unwrap();
    let expected = e.intern_class("java/util/ArrayList").unwrap();
    for desc in [class_queries::EXPLICIT, class_queries::WITH_LOADER] {
        let [method, signature] = ["forName", desc].map(|s| {
            let text = format!("{s}\0");
            let ptr = e.alloc_data(text.len() as u64, 8).unwrap();
            e.write(ptr, text.as_bytes()).unwrap();
            ptr
        });
        let id = call(&mut e, 113, &[mirror, method, signature]);
        assert_ne!(id, 0);
        let result = call(&mut e, 114, &[mirror, id, name, 0, 0]);
        assert_eq!(crate::jni::resolve_reference(&e, result).unwrap(), expected);
        let state = if desc == class_queries::EXPLICIT {
            State::Uninitialized
        } else {
            State::Initialized
        };
        assert_eq!(e.java_methods.classes["java/util/ArrayList"].state, state);
    }
}
