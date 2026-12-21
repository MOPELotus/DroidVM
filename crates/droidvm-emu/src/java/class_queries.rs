//! Android 16 ART `runtime/jni/jni_internal.cc`, lines 354–371, 673–686 and 734–765.
//! Declaration queries leave classes uninitialized. Class.forName can request initialization.
pub(super) mod annotations;
pub(super) mod reflection;
use super::{archive, assignability, classes, Descriptor, Type};
use crate::{Engine, Error};
pub(super) use reflection::declared_constructor;

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaObject(reason.into())
}

// Keep primitive mirrors separate from mirrors for classes named I, Z, etc.
// The intern table identifies the mirror. Never decode arbitrary guest data.
pub(super) fn descriptor(e: &mut Engine, id: u64) -> Result<String, Error> {
    if let Some((&kind, _)) = e
        .java_methods
        .primitive_classes
        .iter()
        .find(|(_, value)| **value == id)
    {
        return Ok(char::from(kind).to_string());
    }
    let name = e
        .classes
        .iter()
        .find_map(|(name, &value)| (id == value).then_some(name))
        .ok_or_else(|| invalid("JNI class query requires a class mirror"))?;
    let ty = reference_type(name);
    if let Some(owner) = reference_leaf(&ty)? {
        archive::ensure_loaded(e, &owner)?;
    }
    Ok(ty)
}

// Android 16 Class.java:997–1059. Class.name is lazily cached on the
// mirror. Arrays keep their descriptors with dotted reference components.
pub(super) fn binary_name(e: &mut Engine, mirror: u64) -> Result<u64, Error> {
    if let Some(&id) = e.java_methods.class_names.get(&mirror) {
        return Ok(id);
    }
    descriptor(e, mirror)?;
    let name = super::types::mirror_name(e, mirror)
        .ok_or_else(|| invalid("Class.getName requires a class mirror"))?
        .replace('/', ".");
    let id = e.new_string(&name)?;
    e.java_methods.class_names.insert(mirror, id);
    Ok(id)
}

// Arrays are classes even when the leaf component is an interface.
fn interface_type(e: &Engine, ty: &str) -> Result<bool, Error> {
    if !ty.starts_with('L') {
        return Ok(false);
    }
    let name = classes::name(ty)?;
    Ok(e.java_methods.classes[&name].definition.access_flags & 0x200 != 0)
}

pub(super) fn is_interface(e: &mut Engine, mirror: u64) -> Result<bool, Error> {
    let ty = descriptor(e, mirror)?;
    interface_type(e, &ty)
}

pub(super) fn mirror_text(e: &mut Engine, mirror: u64) -> Result<u64, Error> {
    let ty = descriptor(e, mirror)?;
    let prefix = if ty.len() == 1 {
        ""
    } else if interface_type(e, &ty)? {
        "interface "
    } else {
        "class "
    };
    let name = binary_name(e, mirror)?;
    let units = crate::strings::contents(e, name)?;
    let text = prefix
        .encode_utf16()
        .chain(units.iter().copied())
        .collect::<Vec<_>>();
    e.new_utf16_string(&text)
}

pub(super) fn is_primitive(e: &mut Engine, id: u64) -> Result<bool, Error> {
    // Only primitive mirrors (including void) have a single-byte descriptor.
    Ok(descriptor(e, id)?.len() == 1)
}

// Android 16 Class.java returns a Java BootClassLoader for boot references,
// including primitive arrays. Primitive class mirrors themselves return null.
pub(super) fn class_loader(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let ty = descriptor(e, id)?;
    if ty.len() == 1 {
        return Ok(0);
    }
    if let Some(owner) = reference_leaf(&ty)? {
        let source = e.java_methods.classes[&owner].source.as_ref();
        if let Some(source) = source {
            if let Some(loader) = super::dex_file::defining_loader(e, source)? {
                return Ok(loader);
            }
        }
        if !super::bootstrap::owns(&owner) || source.is_some() {
            return Err(Error::JavaLinkingUnavailable(format!(
                "defining class loader unavailable for {owner}"
            )));
        }
    }
    e.boot_class_loader()
}

/// Android 16 ClassLoader.loadClass checks loaded classes before delegating
/// to the parent. The modeled boot path is partial. Cold APK lookup
/// only covers the bound application package and manifest entry points.
pub(super) fn load_class(e: &mut Engine, loader: u64, name: u64) -> Result<u64, Error> {
    use super::{instances::Construction, values::Value};
    let instance = e
        .java_instances
        .values
        .get(&loader)
        .filter(|v| v.construction == Construction::Complete)
        .ok_or_else(|| invalid("expected a completed class loader"))?;
    let app = match instance.class.as_str() {
        "java/lang/BootClassLoader" => false,
        "dalvik/system/PathClassLoader" => {
            let key = (
                "java/lang/ClassLoader".into(),
                "parent".into(),
                "Ljava/lang/ClassLoader;".into(),
            );
            let Some(&Value::Reference(parent)) = instance.fields.get(&key) else {
                return Err(invalid("missing class loader parent"));
            };
            if parent == 0 || parent != e.boot_class_loader()? {
                return Err(invalid("unsupported class loader parent"));
            }
            true
        }
        _ => return Err(invalid("unsupported class loader")),
    };
    let binary = String::from_utf16(&crate::strings::contents(e, name)?)
        .map_err(|_| invalid("invalid UTF-16 class name"))?;
    if binary.contains('/') || binary.split('.').any(str::is_empty) {
        return Err(invalid("expected binary class name"));
    }
    let internal = binary.replace('.', "/");
    if let Some(owner) = reference_leaf(&reference_type(&internal))? {
        if app && !super::bootstrap::owns(&owner) && !e.java_methods.classes.contains_key(&owner) {
            super::dex_file::check_bound_loader(e, loader)?;
            // Android 16 BaseDexClassLoader.java:232–254 searches the bound DEX elements.
            // A library's package need not match the manifest package.
            if e.java_methods.source_apk.is_some() {
                archive::load_if_present(e, &owner)?;
            }
        }
        let source = e
            .java_methods
            .classes
            .get(&owner)
            .and_then(|c| c.source.as_ref());
        if let Some(source) = source {
            if !app || super::dex_file::defining_loader(e, source)? != Some(loader) {
                return Err(invalid("different defining loader"));
            }
        } else if !super::bootstrap::owns(&owner) || !e.java_methods.classes.contains_key(&owner) {
            return Err(Error::JavaLinkingUnavailable(format!(
                "unknown boot declaration {owner}"
            )));
        }
        if let Some(failure) = assignability::resolve_hierarchy(e, &owner)? {
            return Err(Error::JavaLinkingUnavailable(format!(
                "unresolved class hierarchy {owner}: {failure}"
            )));
        }
    }
    e.intern_class(&internal)
}

pub(super) const FOR_NAME: &str = "(Ljava/lang/String;)Ljava/lang/Class;";
pub(super) const EXPLICIT: &str = "(Ljava/lang/String;ZLjava/lang/ClassLoader;)Ljava/lang/Class;";
// Compatibility extension for callers that omit initialize.
pub(super) const WITH_LOADER: &str = "(Ljava/lang/String;Ljava/lang/ClassLoader;)Ljava/lang/Class;";

pub(super) const FOR_NAME_SIGNATURES: [&str; 3] = [FOR_NAME, EXPLICIT, WITH_LOADER];

pub(super) fn explicit_for_name(
    e: &mut Engine,
    desc: &str,
    args: &[super::bytecode::Register],
) -> Result<u64, Error> {
    use super::bytecode::Register::{Reference, Word};
    let reference = |arg| match arg {
        Reference(id) => Ok(id),
        Word(0) => Ok(0),
        _ => Err(invalid("Class.forName expects references")),
    };
    let (name, initialize, loader) = match (desc, args) {
        (EXPLICIT, [n, Word(flag @ 0..=1), l]) => (*n, *flag != 0, *l),
        (WITH_LOADER, [n, l]) => (*n, true, *l),
        _ => return Err(invalid("invalid Class.forName arguments")),
    };
    let loader = reference(loader)?;
    let loader = if loader == 0 {
        e.boot_class_loader()?
    } else {
        loader
    };
    for_loader(e, reference(name)?, initialize, loader)
}

// Class.java:499–502,592–605 and ART java_lang_Class.cc Class_classForName.
pub(super) fn for_name(e: &mut Engine, caller: &str, name: u64) -> Result<u64, Error> {
    let mirror = e.intern_class(caller)?;
    let loader = class_loader(e, mirror)?;
    for_loader(e, name, true, loader)
}

fn for_loader(e: &mut Engine, name: u64, initialize: bool, loader: u64) -> Result<u64, Error> {
    use super::constructors::throwable;
    if name == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let binary = String::from_utf16(&crate::strings::contents(e, name)?)
        .map_err(|_| invalid("invalid UTF-16 class name"))?;
    let internal = binary.replace('.', "/");
    let leaf = reference_leaf(&reference_type(&internal));
    if binary.contains('/') || binary.split('.').any(str::is_empty) || leaf.is_err() {
        return Err(Error::UncaughtJavaException {
            object: throwable::class_not_found(e, &format!("Invalid name: {binary}"))?,
        });
    }
    let boot = loader == e.boot_class_loader()?;
    if !boot {
        super::dex_file::check_bound_loader(e, loader)?;
    }
    if let Some(owner) = leaf? {
        if !super::bootstrap::owns(&owner) && (boot || !archive::load_if_present(e, &owner)?) {
            let cause = throwable::class_not_found(e, &binary)?;
            return Err(Error::UncaughtJavaException {
                object: throwable::lookup_failure(e, name, cause)?,
            });
        }
    }
    let target = load_class(e, loader, name)?;
    if initialize && !internal.starts_with('[') {
        classes::initialize_engine(e, &internal, e.current_tid)?;
    }
    Ok(target)
}

fn reference_type(name: &str) -> String {
    if name.starts_with('[') {
        name.to_owned()
    } else {
        format!("L{name};")
    }
}

fn reference_leaf(ty: &str) -> Result<Option<String>, Error> {
    let parsed = Descriptor::parse(&format!("(){ty}"))?;
    let mut leaf = parsed
        .result
        .as_ref()
        .ok_or_else(|| invalid("invalid reference class"))?;
    while let Type::Array(_, inner) = leaf {
        leaf = inner;
    }
    if let Type::Object(owner) = leaf {
        return Ok(Some(owner.clone()));
    }
    Ok(None)
}

// ART class_linker.cc:3387-3396. Only the known non-debuggable app
// loader can establish absence, and only after a complete APK search.
fn missing_class(e: &mut Engine, owner: &str) -> Result<u64, Error> {
    if e.java_methods.source_apk.is_none()
        || !e
            .java_methods
            .app_prefix
            .as_deref()
            .is_some_and(|prefix| owner.starts_with(prefix))
    {
        return Err(Error::JavaClassInitializationUnavailable(owner.into()));
    }
    super::constructors::throwable::class_not_found(e, &owner.replace('/', "."))
}

// FindClass uses the VM's single bootstrap/APK class path. ART normalizes
// dots in both binary names and array component names, without a DEX
// caller-package check. Never publish a mirror for a missing declaration.
pub(crate) fn find(e: &mut Engine) -> Result<(), Error> {
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext("FindClass with pending exception".into()));
    }
    let pointer = e.arg(0)?;
    if pointer == 0 {
        return Err(Error::GuestAbort("null FindClass name".into()));
    }
    let name = super::lookup_text::read(e, pointer, invalid)?.replace('.', "/");
    if let Some(owner) = reference_leaf(&reference_type(&name))? {
        if !archive::load_if_present(e, &owner)? {
            // CreateArrayClass preserves the absent component's exception.
            let exception = missing_class(e, &owner)?;
            crate::jni::raise(e, exception)?;
            return e.set_ret(0);
        }
        if let Some(failure) = assignability::resolve_hierarchy(e, &owner)? {
            use super::{assignability::LinkFailure, constructors::throwable};
            let exception = match failure {
                LinkFailure::Incompatible(message) => {
                    throwable::incompatible_class_change(e, &message)?
                }
                LinkFailure::Missing { name: parent, .. } => {
                    // ResolveType (ART class_linker.cc:10216-10223) wraps
                    // the original lookup exception, preserving its identity.
                    let cause = missing_class(e, &parent)?;
                    let message = format!("Failed resolution of: L{parent};");
                    throwable::no_class_def_found(e, &message, cause)?
                }
            };
            crate::jni::raise(e, exception)?;
            return e.set_ret(0);
        }
    }
    let mirror = e.intern_class(&name)?;
    e.set_ret(mirror)
}

pub(super) fn superclass(e: &mut Engine, mirror: u64) -> Result<u64, Error> {
    let ty = descriptor(e, mirror)?;
    if ty.len() == 1 || ty == "Ljava/lang/Object;" {
        return Ok(0);
    }
    let parent = if ty.starts_with('[') {
        "java/lang/Object".to_owned()
    } else {
        let name = classes::name(&ty)?;
        let class = &e.java_methods.classes[&name].definition;
        if class.access_flags & 0x200 != 0 {
            return Ok(0);
        }
        let parent = classes::name(
            class
                .parent
                .as_deref()
                .ok_or_else(|| invalid("missing superclass declaration"))?,
        )?;
        if parent == name {
            return Err(invalid("class is its own superclass"));
        }
        parent
    };
    archive::ensure_loaded(e, &parent)?;
    e.intern_class(&parent)
}

// Class.java:861–888 and JNI IsAssignableFrom use opposite argument orders.
fn can_assign(e: &mut Engine, source: u64, target: u64) -> Result<bool, Error> {
    let source = descriptor(e, source)?;
    let target = descriptor(e, target)?;
    if source.len() == 1 || target.len() == 1 {
        return Ok(source == target);
    }
    assignability::assignable(e, &source, &target)
}

pub(super) fn is_assignable_from(e: &mut Engine, target: u64, source: u64) -> Result<bool, Error> {
    if source != 0 {
        return can_assign(e, source, target);
    }
    // Preserve the Android null dereference at the first class-specific test.
    let ty = descriptor(e, target)?;
    let method = if ty == "Ljava/lang/Object;" {
        "isPrimitive"
    } else if ty.starts_with('[') {
        "isArray"
    } else if ty.len() > 1
        && e.java_methods.classes[&classes::name(&ty)?]
            .definition
            .access_flags
            & 0x200
            != 0
    {
        return Err(Error::UncaughtJavaException{
            object: super::constructors::throwable::null_with_message(e,
                "Attempt to read from field 'java.lang.Object[] java.lang.Class.ifTable' on a null object reference")?,
        });
    } else {
        "isInterface"
    };
    let message=format!("Attempt to invoke virtual method 'boolean java.lang.Class.{method}()' on a null object reference");
    Err(Error::UncaughtJavaException {
        object: super::constructors::throwable::null_with_message(e, &message)?,
    })
}

pub(crate) fn call(e: &mut Engine, slot: u32) -> Result<(), Error> {
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext(
            "JNI class query with pending exception".into(),
        ));
    }
    let first = e.arg(0)?;
    let result = match slot {
        10 => superclass(e, first)?,
        11 => u64::from(can_assign(e, first, e.arg(1)?)?),
        32 => {
            let target = descriptor(e, e.arg(1)?)?;
            if !super::is_reference_or_null(e, first) {
                return Err(invalid("IsInstanceOf requires an object reference"));
            }
            // JNI defines null as an instance of any class.
            u64::from(
                first == 0 || (target.len() > 1 && assignability::reference(e, first, &target)?),
            )
        }
        _ => return Err(Error::UnsupportedJni(slot)),
    };
    e.set_ret(result)
}

#[cfg(test)]
mod array_tests;
#[cfg(test)]
mod find_tests;
#[cfg(test)]
mod tests;
