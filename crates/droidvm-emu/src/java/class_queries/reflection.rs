//! Android 16 Class.getConstructor0 and ART mirror/executable.cc:25–38.
//! Only unique declared executables in the VM's single DEX loader are modeled.
use super::{descriptor, invalid, Engine, Error};
use crate::java::{
    arrays, classes,
    constructors::{assign, class_value::construct, throwable},
    types,
    values::Value,
    Key,
};
use droidvm_apk::dex::MemberReference;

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

// Search the class chain before walking the transitive interfaces.
fn public_owner(
    e: &mut Engine,
    start: String,
    name: &str,
    params: &str,
) -> Result<Option<String>, Error> {
    let mut seen = std::collections::HashSet::new();
    let mut pending = vec![start];
    while let Some(owner) = pending.pop() {
        if !seen.insert(owner.clone()) {
            continue;
        }
        crate::java::archive::ensure_loaded(e, &owner)?;
        let class = &e.java_methods.classes[&owner];
        let d = &class.definition;
        if class.source.is_some()
            && d.methods.iter().any(|m| {
                m.access_flags & 1 != 0 && m.name == name && m.descriptor.starts_with(params)
            })
        {
            return Ok(Some(owner));
        }
        for interface in d.interfaces.iter().rev() {
            pending.push(classes::name(interface)?);
        }
        if d.access_flags & 0x200 == 0 {
            if let Some(parent) = &d.parent {
                pending.push(classes::name(parent)?);
            }
        }
    }
    Ok(None)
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
    let (owner, mirror, ty) = if public {
        let Some(owner) = public_owner(e, owner, requested, &parameters)? else {
            return missing(e, &message);
        };
        let mirror = e.intern_class(&owner)?;
        let ty = format!("L{owner};");
        (owner, mirror, ty)
    } else {
        (owner, mirror, ty)
    };
    let class = &e.java_methods.classes[&owner];
    let Some(source) = class.source.as_ref() else {
        let kind = if method_name.is_some() {
            "method"
        } else {
            "constructor"
        };
        return Err(Error::JavaLinkingUnavailable(format!(
            "bootstrap {kind} reflection for {owner}"
        )));
    };
    let mut found = class.definition.methods.iter().filter(|m| {
        (!public || m.access_flags & 1 != 0)
            && m.name == requested
            && m.descriptor.starts_with(&parameters)
    });
    let Some(method) = found.next() else {
        return missing(e, &message);
    };
    if found.next().is_some() {
        return Err(Error::JavaLinkingUnavailable(
            "ambiguous reflected DEX signature".into(),
        ));
    }
    let flags = method.access_flags;
    let reflected = if method_name.is_some() {
        if flags & 0x10000 != 0 {
            return Err(invalid("unexpected constructor flag"));
        }
        "java/lang/reflect/Method"
    } else {
        if flags & 0x10008 != 0x10000 || !method.descriptor.ends_with(")V") {
            return Err(invalid("invalid DEX constructor declaration"));
        }
        CTOR
    };
    let target = MemberReference {
        owner: ty,
        name: requested.into(),
        descriptor: method.descriptor.clone(),
    };
    let index = source
        .dex()?
        .method_index(&target)
        .map_err(|err| Error::InvalidJavaMethod(err.to_string()))?
        .ok_or_else(|| invalid("missing executable method index"))?;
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
            assign(e, id, c, "dexMethodIndex", "I", Value::Int(index as i32))?;
            assign(e, id, c, "accessFlags", "I", Value::Int(flags as i32))?;
        }
        Ok(())
    })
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
                && e.java_methods
                    .classes
                    .get(&key.class)
                    .is_some_and(|c| c.source.is_some())
        })
        .ok_or_else(|| invalid("unknown reflected DEX executable"))?;
    Ok((key, access))
}

// AccessibleObject.java:128–163. This path only admits APK declarations,
// which excludes all reserved framework constructor owners.
pub(in crate::java) fn set_access(e: &mut Engine, id: u64, flag: bool) -> Result<(), Error> {
    target(e, id)?;
    assign(e, id, ACCESS, "override", "Z", Value::Boolean(flag))
}
pub(in crate::java) fn access(e: &Engine, id: u64) -> Result<bool, Error> {
    target(e, id).map(|(_, v)| v)
}

// Method.java:invoke. The handle resolves to a declared method of an
// APK class; reference arguments pass through unchanged and a primitive
// parameter requires the matching wrapper. A thrown target exception is
// wrapped in InvocationTargetException, never leaked to the caller's handlers.
pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    receiver: u64,
    args: u64,
) -> Result<u64, Error> {
    let (key, _) = target(e, id)?;
    let is_static = key.is_static;
    let owner = key.class.clone();
    let class = &e.java_methods.classes[&owner];
    let source = class
        .source
        .clone()
        .ok_or_else(|| invalid("reflected method lacks DEX source"))?;
    let index = class
        .definition
        .methods
        .iter()
        .position(|m| m.name == key.name && m.descriptor == key.descriptor)
        .ok_or_else(|| invalid("reflected method declaration disappeared"))?;
    let descriptor = crate::java::Descriptor::parse(&key.descriptor)?;
    let passed = unbox(e, args, &descriptor.parameters)?;
    let mut registers = Vec::with_capacity(passed.len() + 1);
    if !is_static {
        registers.push(crate::java::bytecode::Register::Reference(receiver));
    }
    registers.extend(passed);
    classes::initialize_engine(e, &owner, e.current_tid)?;
    match crate::java::bytecode::reflected_invoke(e, owner, index, source, &registers) {
        Ok(returned) => box_result(e, returned),
        // The reflected body threw: wrap it so the caller's catch handlers see
        // InvocationTargetException instead of the target's own type.
        Err(Error::UncaughtJavaException { object }) => {
            let wrapper = throwable::invocation_target(e, object)?;
            Err(Error::UncaughtJavaException { object: wrapper })
        }
        Err(error) => Err(error),
    }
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
                let wrapper = crate::java::boxed::unbox_primitive(e, item, *kind)?;
                Register::Word(wrapper)
            }
        });
    }
    Ok(out)
}

fn box_result(e: &mut Engine, returned: crate::java::bytecode::Returned) -> Result<u64, Error> {
    use crate::java::bytecode::Returned;
    Ok(match returned {
        Returned::Void => 0,
        Returned::Reference(id) => id,
        Returned::Word(value) => crate::java::boxed::box_word(e, value)?,
        Returned::Wide(value) => crate::java::boxed::box_wide(e, value)?,
    })
}

// Constructor.java:338–355. Initial scope is ordinary public no-arg DEX
// constructors. Reject unmodeled access and wrapping instead of leaking
// an unwrapped exception into the caller's catch handlers.
pub(in crate::java) fn instantiate(e: &mut Engine, id: u64, args: u64) -> Result<u64, Error> {
    let (key, _) = target(e, id)?;
    let owner = key.class.clone();
    let class = &e.java_methods.classes[&owner].definition;
    if class.access_flags & 0x601 != 1
        || !class.methods.iter().any(|m| {
            m.name == "<init>" && m.descriptor == "()V" && m.access_flags & 0x1050f == 0x10001
        })
    {
        return Err(Error::JavaLinkingUnavailable(
            "only public DEX constructor invocation supported".into(),
        ));
    }
    if key.descriptor != "()V"
        || (args != 0
            && (!crate::java::assignability::reference(e, args, "[Ljava/lang/Object;")?
                || arrays::length(e, args)? != 0))
    {
        return Err(Error::JavaLinkingUnavailable(
            "reflective constructor arguments".into(),
        ));
    }
    classes::initialize_engine(e, &owner, e.current_tid)?;
    match crate::java::bytecode::new_public_instance(e, &owner) {
        Err(Error::UncaughtJavaException { .. }) => Err(Error::JavaLinkingUnavailable(
            "constructor requires InvocationTargetException".into(),
        )),
        result => result,
    }
}
// ART: current public fields, direct interfaces in declaration order, superclass.
// Partial bootstrap profiles cannot prove absence or hidden-API policy.
fn field_search(
    e: &mut Engine,
    owner: &str,
    name: &str,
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
    if class.source.is_none() && owner != "java/lang/Object" {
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
        .filter(|f| f.name == name && f.access_flags & 1 != 0);
    if let Some(f) = fields.next() {
        if fields.next().is_some()
            || f.is_static != (f.access_flags & 8 != 0)
            || f.descriptor == "V"
        {
            return Err(invalid("ambiguous or invalid reflected field"));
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
    for interface in &d.interfaces {
        let interface = classes::name(interface)?;
        crate::java::archive::ensure_loaded(e, &interface)?;
        if e.java_methods.classes[&interface].definition.access_flags & 0x200 == 0 {
            return Err(invalid("non-interface in reflected field hierarchy"));
        }
        if let Some(found) = field_search(e, &interface, name, active, visited)? {
            return Ok(Some(found));
        }
    }
    if d.access_flags & 0x200 == 0 {
        if let Some(parent) = &d.parent {
            if let Some(found) = field_search(e, &classes::name(parent)?, name, active, visited)? {
                return Ok(Some(found));
            }
        }
    }
    active.remove(owner);
    visited.insert(owner.into());
    Ok(None)
}

pub(in crate::java) fn public_field(e: &mut Engine, mirror: u64, name: u64) -> Result<u64, Error> {
    if name == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let name = String::from_utf16(&crate::strings::contents(e, name)?)
        .map_err(|_| invalid("unpaired field name surrogate"))?;
    let ty = descriptor(e, mirror)?;
    let found = if ty.starts_with('L') {
        field_search(
            e,
            &classes::name(&ty)?,
            &name,
            &mut std::collections::HashSet::new(),
            &mut std::collections::HashSet::new(),
        )?
    } else if ty.starts_with('[') {
        field_search(
            e,
            "java/lang/Object",
            &name,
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
#[cfg(test)]
#[path = "field_tests.rs"]
mod field_tests;
