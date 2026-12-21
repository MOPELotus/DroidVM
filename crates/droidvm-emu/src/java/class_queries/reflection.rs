//! Android 16 Class.getConstructor0 and ART mirror/executable.cc:25–38.
//! Unique declarations from the single DEX loader and pinned bootstrap methods.
mod policy;
use super::{descriptor, invalid, Engine, Error};
use crate::java::{
    arrays, classes,
    constructors::{assign, class_value::construct, throwable},
    types,
    values::Value,
    Key,
};
use droidvm_apk::dex::MemberReference;

const OBJECT: &str = "java/lang/Object";
const EXEC: &str = "java/lang/reflect/Executable";
const CTOR: &str = "java/lang/reflect/Constructor";
const CLASS: &str = "Ljava/lang/Class;";

fn missing(e: &mut Engine, message: &str) -> Result<u64, Error> {
    Err(Error::UncaughtJavaException {
        object: throwable::missing_constructor(e, message)?,
    })
}

fn signature(e: &mut Engine, params: u64) -> Result<(String, String), Error> {
    let mut desc = String::from("(");
    let mut names = Vec::new();
    if params != 0 {
        if arrays::descriptor(e, params) != Some("[Ljava/lang/Class;") {
            return Err(invalid("expected Class[]"));
        }
        for i in 0..arrays::length(e, params)? {
            let item = arrays::get_reference(e, params, i as i32)?;
            if item == 0 {
                return Err(Error::UncaughtJavaException {
                    object: throwable::missing_constructor(e, "parameter type is null")?,
                });
            }
            let ty = descriptor(e, item)?;
            let name =
                types::mirror_name(e, item).ok_or_else(|| invalid("unknown parameter mirror"))?;
            let prefix = if ty.len() == 1 {
                ""
            } else if ty.starts_with('L')
                && e.java_methods.classes[name].definition.access_flags & 0x200 != 0
            {
                "interface "
            } else {
                "class "
            };
            names.push(format!("{prefix}{}", name.replace('/', ".")));
            desc.push_str(&ty);
        }
    }
    desc.push(')');
    Ok((desc, names.join(", ")))
}

pub(in crate::java) fn declared_constructor(
    e: &mut Engine,
    mirror: u64,
    params: u64,
) -> Result<u64, Error> {
    lookup(e, mirror, params, None, false)
}

pub(in crate::java) fn public_constructor(
    e: &mut Engine,
    mirror: u64,
    params: u64,
) -> Result<u64, Error> {
    lookup(e, mirror, params, None, true)
}

pub(in crate::java) fn declared_method(
    e: &mut Engine,
    mirror: u64,
    name: u64,
    params: u64,
) -> Result<u64, Error> {
    method(e, mirror, name, params, false)
}
pub(in crate::java) fn public_method(
    e: &mut Engine,
    mirror: u64,
    name: u64,
    params: u64,
) -> Result<u64, Error> {
    method(e, mirror, name, params, true)
}
fn method(e: &mut Engine, mirror: u64, name: u64, params: u64, public: bool) -> Result<u64, Error> {
    if name == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let name = String::from_utf16(&crate::strings::contents(e, name)?)
        .map_err(|_| invalid("unpaired method name surrogate"))?;
    lookup(e, mirror, params, Some(&name), public)
}

fn object_member(name: &str, params: &str, public: bool) -> Option<droidvm_apk::dex::Method> {
    crate::java::method_ids::OBJECT_EXECUTABLES
        .iter()
        .find_map(|&(n, descriptor, access_flags)| {
            (name == n && descriptor.starts_with(params) && (!public || access_flags & 1 != 0))
                .then(|| droidvm_apk::dex::Method {
                    name: n.into(),
                    descriptor: descriptor.into(),
                    access_flags,
                    code: None,
                })
        })
}

// Android 16 Class.getPublicMethodRecursive searches classes first, then
// findInterfaceMethod scans the interface table in reverse. Build the table
// in superclass-first, superinterface-before-subinterface order.
fn public_owner(
    e: &mut Engine,
    start: String,
    name: &str,
    params: &str,
) -> Result<Option<String>, Error> {
    let declares = |owner: &str, e: &Engine| {
        if owner == OBJECT {
            return object_member(name, params, true).is_some();
        }
        e.java_methods.classes[owner]
            .definition
            .methods
            .iter()
            .any(|m| m.access_flags & 1 != 0 && m.name == name && m.descriptor.starts_with(params))
    };
    let mut seen = std::collections::HashSet::new();
    let mut pending = Vec::new();
    let mut current = Some(start);
    while let Some(owner) = current {
        if !seen.insert(owner.clone()) {
            return Err(invalid("cyclic class hierarchy in getMethod"));
        }
        crate::java::archive::ensure_loaded(e, &owner)?;
        if declares(&owner, e) {
            return Ok(Some(owner));
        }
        let d = &e.java_methods.classes[&owner].definition;
        for interface in d.interfaces.iter().rev() {
            pending.push((classes::name(interface)?, false));
        }
        current = if d.access_flags & 0x200 == 0 {
            d.parent.as_deref().map(classes::name).transpose()?
        } else {
            None
        };
    }
    let mut interfaces = Vec::new();
    while let Some((owner, expanded)) = pending.pop() {
        if expanded {
            interfaces.push(owner);
        } else if seen.insert(owner.clone()) {
            crate::java::archive::ensure_loaded(e, &owner)?;
            let d = &e.java_methods.classes[&owner].definition;
            if d.access_flags & 0x200 == 0 {
                return Err(invalid("non-interface in getMethod hierarchy"));
            }
            pending.push((owner, true));
            for parent in d.interfaces.iter().rev() {
                pending.push((classes::name(parent)?, false));
            }
        }
    }
    Ok(interfaces
        .into_iter()
        .rev()
        .find(|owner| declares(owner, e)))
}

fn lookup(
    e: &mut Engine,
    mirror: u64,
    params: u64,
    method_name: Option<&str>,
    public: bool,
) -> Result<u64, Error> {
    let ty = descriptor(e, mirror)?;
    let (parameters, params) = signature(e, params)?;
    let name = types::mirror_name(e, mirror).ok_or_else(|| invalid("unknown declaring class"))?;
    let requested = method_name.unwrap_or("<init>");
    let message = format!("{}.{requested} [{params}]", name.replace('/', "."));
    if !ty.starts_with('L') || matches!(method_name, Some("<init>" | "<clinit>")) {
        return missing(e, &message);
    }
    let owner = classes::name(&ty)?;
    // Only methods participate in inherited lookup. Constructors belong to one class.
    let (owner, mirror, ty) = if public && method_name.is_some() {
        let Some(owner) = public_owner(e, owner, requested, &parameters)? else {
            return missing(e, &message);
        };
        let mirror = e.intern_class(&owner)?;
        let ty = format!("L{owner};");
        (owner, mirror, ty)
    } else {
        (owner, mirror, ty)
    };
    if owner == OBJECT {
        crate::java::bootstrap::validate_object(e)?;
        let Some(method) = object_member(requested, &parameters, public) else {
            return missing(e, &message);
        };
        return executable(e, mirror, owner, ty, &method);
    }
    let class = &e.java_methods.classes[&owner];
    if class.source.is_none() && (method_name.is_none() || class.bootstrap_shape.is_none()) {
        return Err(Error::JavaLinkingUnavailable(format!(
            "bootstrap executable metadata for {owner}"
        )));
    }
    let definition = class.definition.clone();
    let mut found = definition.methods.iter().filter(|m| {
        (!public || m.access_flags & 1 != 0)
            && m.name == requested
            && m.descriptor.starts_with(&parameters)
    });
    let Some(method) = found.next() else {
        return missing(e, &message);
    };
    if found.next().is_some() {
        return Err(Error::JavaLinkingUnavailable(
            "ambiguous reflected signature".into(),
        ));
    }
    executable(e, mirror, owner, ty, method)
}

fn executable(
    e: &mut Engine,
    mirror: u64,
    owner: String,
    ty: String,
    method: &droidvm_apk::dex::Method,
) -> Result<u64, Error> {
    let class = &e.java_methods.classes[&owner];
    let flags = method.access_flags;
    let reflected = if method.name == "<init>" {
        if flags & 0x10008 != 0x10000 || !method.descriptor.ends_with(")V") {
            return Err(invalid("invalid DEX constructor declaration"));
        }
        CTOR
    } else {
        if flags & 0x10000 != 0 {
            return Err(invalid("unexpected constructor flag"));
        }
        METHOD
    };
    let target = MemberReference {
        owner: ty,
        name: method.name.clone(),
        descriptor: method.descriptor.clone(),
    };
    let index = if let Some(source) = &class.source {
        Some(
            source
                .dex()?
                .method_index(&target)
                .map_err(|err| Error::InvalidJavaMethod(err.to_string()))?
                .ok_or_else(|| invalid("missing executable method index"))?,
        )
    } else {
        None
    };
    let handle = e.java_methods.method_identity(Key {
        class: owner,
        name: target.name,
        descriptor: target.descriptor,
        is_static: flags & 8 != 0,
    });
    construct(e, &[ACCESS, EXEC, reflected], |e, id, c| {
        if c == EXEC {
            for key in ["declaringClass", "declaringClassOfOverriddenMethod"] {
                assign(e, id, c, key, CLASS, Value::Reference(mirror))?;
            }
            assign(e, id, c, "artMethod", "J", Value::Long(handle as i64))?;
            if let Some(index) = index {
                assign(e, id, c, "dexMethodIndex", "I", Value::Int(index as i32))?;
            } else {
                // Rust-backed methods have no DEX slot. Do not expose a fabricated index 0.
                e.java_instances
                    .values
                    .get_mut(&id)
                    .unwrap()
                    .fields
                    .remove(&(EXEC.into(), "dexMethodIndex".into(), "I".into()));
            }
            assign(e, id, c, "accessFlags", "I", Value::Int(flags as i32))?;
        }
        Ok(())
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::java) enum Members {
    Fields,
    Constructors,
    PublicConstructors,
}

// Android Class returns a fresh typed array and fresh access overrides on each
// call. Never expose the partial fields or constructors of a bootstrap shape.
pub(in crate::java) fn declared_members(
    e: &mut Engine,
    mirror: u64,
    kind: Members,
) -> Result<u64, Error> {
    let ty = descriptor(e, mirror)?;
    let constructors = kind != Members::Fields;
    let component = if constructors {
        "[Ljava/lang/reflect/Constructor;"
    } else {
        "[Ljava/lang/reflect/Field;"
    };
    if !ty.starts_with('L') {
        return arrays::allocate(e, "java/lang/Class", component, 0);
    }
    let owner = classes::name(&ty)?;
    if constructors && owner == OBJECT {
        let ctor = declared_constructor(e, mirror, 0)?;
        let array = arrays::allocate(e, "java/lang/Class", component, 1)?;
        arrays::put_reference(e, array, 0, ctor)?;
        return Ok(array);
    }
    let class = &e.java_methods.classes[&owner];
    if class.source.is_none() {
        return Err(Error::JavaLinkingUnavailable(format!(
            "incomplete bootstrap member metadata/policy for {owner}"
        )));
    }
    let definition = class.definition.clone();
    let mut members = Vec::new();
    if constructors {
        for method in definition.methods.iter().filter(|m| {
            m.name == "<init>" && (kind != Members::PublicConstructors || m.access_flags & 1 != 0)
        }) {
            members.push(executable(e, mirror, owner.clone(), ty.clone(), method)?);
        }
    } else {
        // ART resolves all declared field types before returning the array.
        for field in &definition.fields {
            types::resolve(e, &owner, &field.descriptor)?;
        }
        for field in &definition.fields {
            let key = crate::java::field_ids::Key {
                owner: owner.clone(),
                name: field.name.clone(),
                descriptor: field.descriptor.clone(),
                is_static: field.is_static,
            };
            members.push(reflect_field(e, key, field.access_flags)?);
        }
    }
    let array = arrays::allocate(e, "java/lang/Class", component, members.len() as i32)?;
    for (index, member) in members.into_iter().enumerate() {
        arrays::put_reference(e, array, index as i32, member)?;
    }
    Ok(array)
}

const ACCESS: &str = "java/lang/reflect/AccessibleObject";

const METHOD: &str = "java/lang/reflect/Method";

// Both reflected executables share the Executable/AccessibleObject field
// layout. The class decides whether the resolved member must be a constructor
// or an ordinary method, so a Method handle can never reach a constructor and
// the reverse.
fn target(e: &Engine, id: u64) -> Result<(&Key, bool), Error> {
    let object = e
        .java_instances
        .values
        .get(&id)
        .filter(|o| {
            matches!(o.class.as_str(), CTOR | METHOD)
                && o.construction == crate::java::instances::Construction::Complete
        })
        .ok_or_else(|| invalid("expected a reflected executable"))?;
    let constructor = object.class == CTOR;
    let field = |owner: &str, name: &str, ty: &str| {
        object.fields.get(&(owner.into(), name.into(), ty.into()))
    };
    let (
        Some(&Value::Long(handle)),
        Some(&Value::Reference(mirror)),
        Some(&Value::Boolean(access)),
    ) = (
        field(EXEC, "artMethod", "J"),
        field(EXEC, "declaringClass", CLASS),
        field(ACCESS, "override", "Z"),
    )
    else {
        return Err(invalid("incomplete reflected executable"));
    };
    let key = e
        .java_methods
        .trace_ids
        .iter()
        .find_map(|(key, &token)| (token == handle as u64).then_some(key))
        .filter(|key| {
            (key.name == "<init>") == constructor
                && (!constructor || !key.is_static)
                && e.classes.get(&key.class) == Some(&mirror)
                && if key.class == OBJECT {
                    crate::java::method_ids::OBJECT_EXECUTABLES.iter().any(
                        |&(name, desc, flags)| {
                            name == key.name
                                && desc == key.descriptor
                                && (flags & 8 != 0) == key.is_static
                        },
                    )
                } else {
                    e.java_methods.classes.get(&key.class).is_some_and(|c| {
                        c.source.is_some() || (!constructor && c.bootstrap_shape.is_some())
                    })
                }
        })
        .ok_or_else(|| invalid("unknown reflected executable"))?;
    if key.class == OBJECT {
        crate::java::bootstrap::validate_object(e)?;
    }
    Ok((key, access))
}

// AccessibleObject.java:128–163. Access overrides belong to each handle.
pub(in crate::java) fn set_access(e: &mut Engine, id: u64, flag: bool) -> Result<(), Error> {
    access(e, id)?;
    assign(e, id, ACCESS, "override", "Z", Value::Boolean(flag))
}
pub(in crate::java) fn access(e: &Engine, id: u64) -> Result<bool, Error> {
    if e.java_methods.reflected_fields.contains_key(&id) {
        let object = e
            .java_instances
            .values
            .get(&id)
            .filter(|o| {
                o.class == "java/lang/reflect/Field"
                    && o.construction == crate::java::instances::Construction::Complete
            })
            .ok_or_else(|| invalid("expected a reflected field"))?;
        return match object
            .fields
            .get(&(ACCESS.into(), "override".into(), "Z".into()))
        {
            Some(Value::Boolean(flag)) => Ok(*flag),
            _ => Err(invalid("incomplete reflected field")),
        };
    }
    target(e, id).map(|(_, v)| v)
}

// Android 16 ART runtime/reflection.cc:698–777. Initialize on invocation,
// ignore static receivers and wrap exceptions thrown by the body only.
pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    receiver: u64,
    args: u64,
) -> Result<u64, Error> {
    let (key, accessible) = target(e, id)?;
    if key.name == "<init>" {
        return Err(invalid("expected a reflected method"));
    }
    let is_static = key.is_static;
    let owner = key.class.clone();
    let class = &e.java_methods.classes[&owner];
    let index = class
        .definition
        .methods
        .iter()
        .position(|m| {
            m.name == key.name
                && m.descriptor == key.descriptor
                && (m.access_flags & 8 != 0) == is_static
        })
        .ok_or_else(|| invalid("reflected method declaration disappeared"))?;
    let method = &class.definition.methods[index];
    let flags = method.access_flags;
    let attach = class.source.is_none()
        && class.bootstrap_shape.is_some()
        && owner == "android/app/Application"
        && key.name == "attach"
        && key.descriptor == crate::java::native_methods::APPLICATION_ATTACH
        && flags == 0x10
        && method.code.is_none();
    let descriptor = crate::java::Descriptor::parse(&key.descriptor)?;
    if attach {
        check_attach_access(e, receiver, accessible)?;
    } else if class.source.is_none()
        && (!is_static
            || (!accessible && (flags & 1 == 0 || class.definition.access_flags & 1 == 0)))
    {
        return Err(Error::JavaLinkingUnavailable(format!(
            "unsupported bootstrap method dispatch or access for {owner}.{}",
            key.name
        )));
    }
    classes::initialize_engine(e, &owner, e.current_tid)?;
    let passed = unbox(e, args, &descriptor.parameters)?;
    let mut registers = Vec::with_capacity(passed.len() + 1);
    if !is_static {
        registers.push(crate::java::bytecode::Register::Reference(receiver));
    }
    registers.extend(passed);
    let result = if attach {
        use crate::java::bytecode::{Register, Returned};
        let [_, Register::Reference(context)] = registers.as_slice() else {
            return Err(invalid("expected Application.attach(Context)"));
        };
        e.attach_guest_application(receiver, *context)
            .map(|()| Returned::Void)
    } else {
        crate::java::bytecode::reflected_invoke(e, owner, index, &registers)
    };
    match result {
        Ok(returned) => box_result(e, returned, descriptor.result.as_ref()),
        // The reflected body threw: wrap it so the caller's catch handlers see
        // InvocationTargetException instead of the target's own type.
        Err(Error::UncaughtJavaException { object }) => {
            let wrapper = throwable::invocation_target(e, object)?;
            Err(Error::UncaughtJavaException { object: wrapper })
        }
        Err(error) => Err(error),
    }
}

// Reflection performs receiver and access checks outside InvocationTargetException.
fn check_attach_access(e: &mut Engine, receiver: u64, accessible: bool) -> Result<(), Error> {
    let object = if receiver == 0 {
        throwable::throw_null(e)?
    } else if !crate::java::assignability::reference(e, receiver, "Landroid/app/Application;")? {
        throwable::argument_with_message(e, "expected Application receiver")?
    } else if !accessible
        && e.java_methods.frames.last().is_none_or(|(caller, _)| {
            !classes::same_package(&caller.class, "android/app/Application")
        })
    {
        throwable::construct_native(
            e,
            throwable::ILLEGAL_ACCESS,
            throwable::Message::Text("Application.attach is package-private"),
        )?
    } else {
        return Ok(());
    };
    Err(Error::UncaughtJavaException { object })
}

// A primitive parameter needs the matching wrapper; a reference parameter is
// passed as the array element itself. An unmodeled pairing is an error, never
// a silently coerced value.
fn unbox(
    e: &mut Engine,
    args: u64,
    parameters: &[crate::java::Type],
) -> Result<Vec<crate::java::bytecode::Register>, Error> {
    use crate::java::bytecode::Register;
    if parameters.is_empty() {
        if args != 0
            && (!crate::java::assignability::reference(e, args, "[Ljava/lang/Object;")?
                || arrays::length(e, args)? != 0)
        {
            return Err(Error::JavaLinkingUnavailable(
                "reflective method argument count".into(),
            ));
        }
        return Ok(Vec::new());
    }
    if args == 0 || !crate::java::assignability::reference(e, args, "[Ljava/lang/Object;")? {
        return Err(Error::JavaLinkingUnavailable(
            "reflective method argument array".into(),
        ));
    }
    if arrays::length(e, args)? != parameters.len() {
        return Err(Error::JavaLinkingUnavailable(
            "reflective method argument count".into(),
        ));
    }
    let mut out = Vec::with_capacity(parameters.len());
    for (index, parameter) in parameters.iter().enumerate() {
        let item = arrays::get_reference(e, args, index as i32)?;
        out.push(match parameter {
            crate::java::Type::Object(_) | crate::java::Type::Array(..) => {
                if item != 0 {
                    let wanted = crate::java::bytecode::type_descriptor(parameter);
                    if !crate::java::assignability::reference(e, item, &wanted)? {
                        return Err(Error::JavaLinkingUnavailable(
                            "reflective argument type".into(),
                        ));
                    }
                }
                Register::Reference(item)
            }
            crate::java::Type::Primitive(kind) => {
                if *kind == b'J' {
                    let bits = crate::java::boxed::unbox_long(e, item)?;
                    out.extend([
                        Register::Word(bits as u32),
                        Register::Word((bits >> 32) as u32),
                    ]);
                    continue;
                }
                let wrapper = crate::java::boxed::unbox_primitive(e, item, *kind)?;
                Register::Word(wrapper)
            }
        });
    }
    Ok(out)
}

fn box_result(
    e: &mut Engine,
    returned: crate::java::bytecode::Returned,
    result: Option<&crate::java::Type>,
) -> Result<u64, Error> {
    use crate::java::{boxed, bytecode::Returned, Type};
    match (returned, result) {
        (Returned::Void, None) => Ok(0),
        (Returned::Reference(id), Some(Type::Object(_) | Type::Array(..))) => Ok(id),
        (Returned::Word(value), Some(Type::Primitive(b'Z'))) => {
            classes::initialize_engine(e, boxed::BOOLEAN, e.current_tid)?;
            crate::java::bootstrap::boolean::value_of(e, value != 0)
        }
        (Returned::Word(value), Some(Type::Primitive(b'I'))) => boxed::box_word(e, value),
        (Returned::Wide(value), Some(Type::Primitive(b'D'))) => {
            classes::initialize_engine(e, boxed::DOUBLE, e.current_tid)?;
            boxed::double_value_of(e, value)
        }
        (Returned::Wide(value), Some(Type::Primitive(b'J'))) => {
            classes::initialize_engine(e, boxed::LONG, e.current_tid)?;
            boxed::box_wide(e, value)
        }
        _ => Err(Error::JavaLinkingUnavailable(
            "reflective return type".into(),
        )),
    }
}

// Constructor.java:338–355. Only exceptions thrown by the constructor body are wrapped.
pub(in crate::java) fn instantiate(e: &mut Engine, id: u64, args: u64) -> Result<u64, Error> {
    let (key, accessible) = target(e, id)?;
    if key.name != "<init>" {
        return Err(invalid("expected a reflected constructor"));
    }
    let owner = key.class.clone();
    let desc = key.descriptor.clone();
    if owner == OBJECT {
        unbox(e, args, &[])?;
        return crate::java::bootstrap::new_default(e, OBJECT, "Ljava/lang/Object;");
    }
    let target = checked_constructor(e, &owner, &desc, accessible)?;
    let signature = crate::java::Descriptor::parse(&target.descriptor)?;
    let passed = unbox(e, args, &signature.parameters)?;
    classes::initialize_engine(e, &owner, e.current_tid)?;
    match crate::java::bytecode::jni_new::new_managed_instance(e, &owner, &target, passed) {
        Err(Error::UncaughtJavaException { object }) => Err(Error::UncaughtJavaException {
            object: throwable::invocation_target(e, object)?,
        }),
        result => result,
    }
}

// Class.newInstance propagates the constructor's own exception directly.
pub(in crate::java) fn class_instance(e: &mut Engine, mirror: u64) -> Result<u64, Error> {
    let ty = descriptor(e, mirror)?;
    let failure = |e: &mut Engine| -> Result<u64, Error> {
        let message = format!("Cannot instantiate {ty} with a no-argument constructor");
        Err(Error::UncaughtJavaException {
            object: throwable::construct_native(
                e,
                throwable::INSTANTIATION,
                throwable::Message::Text(&message),
            )?,
        })
    };
    if !ty.starts_with('L') {
        return failure(e);
    }
    let owner = classes::name(&ty)?;
    if owner == OBJECT {
        crate::java::bootstrap::validate_object(e)?;
        return crate::java::bootstrap::new_default(e, OBJECT, "Ljava/lang/Object;");
    }
    let class = &e.java_methods.classes[&owner];
    if class.definition.access_flags & 0x600 != 0 {
        return failure(e);
    }
    if class.source.is_none() {
        return Err(Error::JavaLinkingUnavailable(format!(
            "bootstrap Class.newInstance for {owner}"
        )));
    }
    if !class
        .definition
        .methods
        .iter()
        .any(|m| m.name == "<init>" && m.descriptor == "()V")
    {
        return failure(e);
    }
    let target = checked_constructor(e, &owner, "()V", false)?;
    classes::initialize_engine(e, &owner, e.current_tid)?;
    crate::java::bytecode::jni_new::new_managed_instance(e, &owner, &target, Vec::new())
}

fn checked_constructor(
    e: &mut Engine,
    owner: &str,
    desc: &str,
    accessible: bool,
) -> Result<MemberReference, Error> {
    let class = &e.java_methods.classes[owner].definition;
    let flags = class.access_flags;
    let rejected = |reason: &str| {
        format!(
            "constructor invocation rejected: {owner} flags={flags:#06x} <init>{desc} accessible={accessible} ({reason})"
        )
    };
    // Android 16 ART Constructor_newInstance0 checks abstractness before
    // access and initialization. A direct JNI call may have no Java caller.
    let caller = e.java_methods.frames.last().map(|(k, _)| k.class.as_str());
    let denial = if flags & 0x600 != 0 {
        Some((
            throwable::INSTANTIATION,
            rejected("abstract class or interface"),
        ))
    } else {
        caller
            .filter(|c| !accessible && flags & 1 == 0 && !classes::same_package(c, owner))
            .map(|caller| {
                (
                    throwable::ILLEGAL_ACCESS,
                    rejected(&format!("class inaccessible to {caller}")),
                )
            })
    };
    if let Some((kind, message)) = denial {
        return Err(Error::UncaughtJavaException {
            object: throwable::construct_native(e, kind, throwable::Message::Text(&message))?,
        });
    }
    let method = class
        .methods
        .iter()
        .find(|m| {
            m.name == "<init>"
                && m.descriptor == desc
                && m.access_flags & 0x10508 == 0x10000
                && matches!(m.access_flags & 7, 0 | 1 | 2 | 4)
                && m.code.is_some()
        })
        .ok_or_else(|| {
            Error::JavaLinkingUnavailable(rejected("expected a matching DEX constructor with code"))
        })?;
    if let Some(caller) = caller.filter(|_| !accessible) {
        let visible = match method.access_flags & 7 {
            1 => true,
            2 => caller == owner,
            _ => classes::same_package(caller, owner),
        };
        if !visible {
            let message = rejected(&format!("constructor inaccessible to {caller}"));
            return Err(Error::UncaughtJavaException {
                object: throwable::construct_native(
                    e,
                    throwable::ILLEGAL_ACCESS,
                    throwable::Message::Text(&message),
                )?,
            });
        }
    }
    Ok(MemberReference {
        owner: format!("L{owner};"),
        name: "<init>".into(),
        descriptor: desc.into(),
    })
}

// ART: current public fields, direct interfaces in declaration order, superclass.
// Partial bootstrap profiles cannot prove absence or hidden-API policy.
fn field_search(
    e: &mut Engine,
    owner: &str,
    name: &str,
    declared: bool,
    active: &mut std::collections::HashSet<String>,
    visited: &mut std::collections::HashSet<String>,
) -> Result<Option<(crate::java::field_ids::Key, u32)>, Error> {
    if visited.contains(owner) {
        return Ok(None);
    }
    if active.len() >= 256 || visited.len() >= 65536 || !active.insert(owner.into()) {
        return Err(invalid("cyclic or excessive reflected field hierarchy"));
    }
    crate::java::archive::ensure_loaded(e, owner)?;
    let class = &e.java_methods.classes[owner];
    if class.source.is_none()
        && class.bootstrap_shape.is_none()
        && (declared || owner != "java/lang/Object")
    {
        return Err(Error::JavaLinkingUnavailable(format!(
            "incomplete bootstrap field metadata/policy for {owner}"
        )));
    }
    let d = class.definition.clone();
    if d.name != format!("L{owner};") || (d.parent.is_none() != (owner == "java/lang/Object")) {
        return Err(invalid("incomplete reflected field hierarchy"));
    }
    let mut fields = d
        .fields
        .iter()
        .filter(|f| f.name == name && (declared || f.access_flags & 1 != 0));
    if let Some(f) = fields.next() {
        if fields.next().is_some()
            || f.is_static != (f.access_flags & 8 != 0)
            || f.descriptor == "V"
        {
            return Err(invalid("ambiguous or invalid reflected field"));
        }
        if class.source.is_none() && !policy::visible(e, owner, name, &f.descriptor)? {
            return Err(Error::UncaughtJavaException {
                object: throwable::missing_field(e, name)?,
            });
        }
        return Ok(Some((
            crate::java::field_ids::Key {
                owner: owner.into(),
                name: name.into(),
                descriptor: f.descriptor.clone(),
                is_static: f.is_static,
            },
            f.access_flags,
        )));
    }
    if class.source.is_none() && (declared || owner != "java/lang/Object") {
        return Err(Error::JavaLinkingUnavailable(format!(
            "incomplete bootstrap field metadata for {owner}.{name}"
        )));
    }
    if declared {
        return Ok(None);
    }
    for interface in &d.interfaces {
        let interface = classes::name(interface)?;
        crate::java::archive::ensure_loaded(e, &interface)?;
        if e.java_methods.classes[&interface].definition.access_flags & 0x200 == 0 {
            return Err(invalid("non-interface in reflected field hierarchy"));
        }
        if let Some(found) = field_search(e, &interface, name, false, active, visited)? {
            return Ok(Some(found));
        }
    }
    if d.access_flags & 0x200 == 0 {
        if let Some(parent) = &d.parent {
            if let Some(found) =
                field_search(e, &classes::name(parent)?, name, false, active, visited)?
            {
                return Ok(Some(found));
            }
        }
    }
    active.remove(owner);
    visited.insert(owner.into());
    Ok(None)
}

pub(in crate::java) fn public_field(e: &mut Engine, mirror: u64, name: u64) -> Result<u64, Error> {
    lookup_field(e, mirror, name, false)
}

pub(in crate::java) fn declared_field(
    e: &mut Engine,
    mirror: u64,
    name: u64,
) -> Result<u64, Error> {
    lookup_field(e, mirror, name, true)
}

fn lookup_field(e: &mut Engine, mirror: u64, name: u64, declared: bool) -> Result<u64, Error> {
    if name == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let name = String::from_utf16(&crate::strings::contents(e, name)?)
        .map_err(|_| invalid("unpaired field name surrogate"))?;
    let ty = descriptor(e, mirror)?;
    let found = if ty.starts_with('L') || (!declared && ty.starts_with('[')) {
        let owner = if ty.starts_with('[') {
            "java/lang/Object".into()
        } else {
            classes::name(&ty)?
        };
        field_search(
            e,
            &owner,
            &name,
            declared,
            &mut std::collections::HashSet::new(),
            &mut std::collections::HashSet::new(),
        )?
    } else {
        None
    };
    let Some((key, flags)) = found else {
        return Err(Error::UncaughtJavaException {
            object: throwable::missing_field(e, &name)?,
        });
    };
    reflect_field(e, key, flags)
}

fn reflect_field(
    e: &mut Engine,
    key: crate::java::field_ids::Key,
    flags: u32,
) -> Result<u64, Error> {
    let declaring = e.intern_class(&key.owner)?;
    let id = construct(e, &[ACCESS, "java/lang/reflect/Field"], |e, id, c| {
        if c == "java/lang/reflect/Field" {
            assign(
                e,
                id,
                c,
                "declaringClass",
                CLASS,
                Value::Reference(declaring),
            )?;
            assign(e, id, c, "accessFlags", "I", Value::Int(flags as i32))?;
        }
        Ok(())
    })?;
    // VM-private identity; no guest field or write API publishes it.
    e.java_methods.reflected_fields.insert(id, key);
    Ok(id)
}
fn field_operand(
    e: &mut Engine,
    descriptor: &str,
    value: u64,
) -> Result<crate::java::fields::Operand, Error> {
    use crate::java::{
        assignability, boxed,
        fields::{self, Operand},
    };
    if descriptor.starts_with(['L', '[']) && assignability::reference(e, value, descriptor)? {
        return Ok(Operand::Reference(value));
    }
    let wrapper = e
        .java_instances
        .values
        .get(&value)
        .map(|o| o.class.as_str());
    match (descriptor, wrapper) {
        ("I", Some(boxed::INTEGER)) | ("Z", Some(boxed::BOOLEAN)) => Ok(Operand::Word(
            boxed::unbox_primitive(e, value, descriptor.as_bytes()[0])?,
        )),
        ("J", Some(boxed::INTEGER | boxed::LONG)) => {
            Ok(Operand::Wide(boxed::unbox_long(e, value)?))
        }
        ("D", Some(boxed::DOUBLE)) => fields::read_instance(
            e,
            boxed::DOUBLE,
            &MemberReference {
                owner: "Ljava/lang/Double;".into(),
                name: "value".into(),
                descriptor: "D".into(),
            },
            1,
            value,
        ),
        ("D", Some(boxed::INTEGER)) => Ok(Operand::Wide(
            f64::from(boxed::int_value(e, value)?).to_bits(),
        )),
        ("D", Some(boxed::LONG)) => {
            // Java widening from long to double can round.
            #[allow(clippy::cast_precision_loss)]
            let number = boxed::long_value(e, value)? as i64 as f64;
            Ok(Operand::Wide(number.to_bits()))
        }
        _ => Err(Error::UncaughtJavaException {
            object: throwable::argument_without_message(e)?,
        }),
    }
}

// Field.get/set share DEX storage, class initialization and volatile fences.
// For non-public access without an override we lack the caller's access context.
pub(in crate::java) fn instance_field(
    e: &mut Engine,
    field: u64,
    receiver: u64,
    write: Option<u64>,
) -> Result<crate::java::bytecode::Returned, Error> {
    use crate::java::{
        assignability,
        bytecode::Returned,
        fields::{self, Operand},
    };
    let accessible = access(e, field)?;
    let key = e
        .java_methods
        .reflected_fields
        .get(&field)
        .ok_or_else(|| invalid("unknown reflected field"))?;
    let class = &e.java_methods.classes[&key.owner];
    let declaration = class
        .definition
        .fields
        .iter()
        .find(|f| {
            f.name == key.name && f.descriptor == key.descriptor && f.is_static == key.is_static
        })
        .ok_or_else(|| invalid("reflected field declaration disappeared"))?;
    if (class.source.is_none()
        && (class.bootstrap_shape.is_none()
            || !policy::visible(e, &key.owner, &key.name, &key.descriptor)?))
        || (write.is_some() && declaration.access_flags & 16 != 0)
        || (!accessible
            && (declaration.access_flags & 1 == 0 || class.definition.access_flags & 1 == 0))
    {
        return Err(Error::JavaLinkingUnavailable(format!(
            "unsupported reflected field access: {}.{}",
            key.owner, key.name
        )));
    }
    let is_static = key.is_static;
    let owner = key.owner.clone();
    let target = MemberReference {
        owner: format!("L{owner};"),
        name: key.name.clone(),
        descriptor: key.descriptor.clone(),
    };
    if !is_static && receiver == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    if !is_static && !assignability::reference(e, receiver, &target.owner)? {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_without_message(e)?,
        });
    }
    let descriptor = target.descriptor.as_str();
    let kind = match descriptor {
        "I" => 0,
        "J" | "D" => 1,
        "Z" => 3,
        ty if ty.starts_with(['L', '[']) => 2,
        _ => {
            return Err(Error::JavaLinkingUnavailable(format!(
                "reflective field boxing for {descriptor}"
            )))
        }
    };
    if let Some(value) = write {
        let operand = field_operand(e, descriptor, value)?;
        if is_static {
            fields::write(e, &owner, "<reflection>", &target, kind, operand)?;
        } else {
            fields::write_instance(e, &owner, "<reflection>", &target, kind, receiver, operand)?;
        }
        return Ok(Returned::Void);
    }
    let slot = if is_static {
        fields::read(e, &owner, &target, kind)?
    } else {
        fields::read_instance(e, &owner, &target, kind, receiver)?
    };
    let raw = match slot {
        Operand::Reference(id) => return Ok(Returned::Reference(id)),
        Operand::Word(bits) => Returned::Word(bits),
        Operand::Wide(bits) => Returned::Wide(bits),
    };
    let ty = crate::java::Type::Primitive(descriptor.as_bytes()[0]);
    Ok(Returned::Reference(box_result(e, raw, Some(&ty))?))
}

#[cfg(test)]
#[path = "field_tests.rs"]
mod field_tests;
#[cfg(test)]
#[path = "method_tests.rs"]
mod method_tests;
