//! Android 16 ART `runtime/jni/jni_internal.cc`, `RegisterNatives` and `UnregisterNatives`.
//! Registration history is append-only. Each declared method separately
//! retains the latest address, including successful prefixes on failure.
use super::{archive, bootstrap, classes, constructors, lookup_text, method_ids, Key};
use crate::{Engine, Error, Native, RegistrationFailure, Registry};
use unicorn_engine::unicorn_const::Prot;

// Host resource ceiling for repeated guest registrations in one VM.
const MAX_RECORDS: usize = 65_536;

fn invalid(reason: &str) -> Error {
    Error::InvalidJavaMethod(reason.into())
}

fn reject(e: &mut Engine, reason: RegistrationFailure, message: &str) -> Result<(), Error> {
    let error = constructors::throwable::no_such_method(e, message)?;
    crate::jni::raise_with_origin(e, error, Some(reason))?;
    e.set_ret(u64::from(u32::MAX))
}

enum Resolution {
    Native(Key),
    NonNative,
    Absent,
}

fn resolve(e: &mut Engine, requested: &str, name: &str, sig: &str) -> Result<Resolution, Error> {
    let mut owner = requested.to_owned();
    let unresolved = || {
        Error::JavaLinkingUnavailable(
            "RegisterNatives needs a complete declaring class hierarchy".into(),
        )
    };
    // ART searches each class before its superclass, without active use.
    for _ in 0..128 {
        archive::ensure_loaded(e, &owner)?;
        let class = &e.java_methods.classes[&owner];
        let def = &class.definition;
        if def.name != format!("L{owner};") {
            return Err(invalid("RegisterNatives class descriptor mismatch"));
        }
        if owner == "java/lang/Object" && !method_ids::object_declares(name, sig) {
            return Ok(Resolution::Absent);
        }
        if bootstrap::owns(&owner) {
            // Pinned SDK shapes intentionally omit methods. Don't treat a
            // partial table as proof of absence or replace built-in bodies.
            return Err(unresolved());
        }
        let mut found = def
            .methods
            .iter()
            .filter(|m| m.name == name && m.descriptor == sig);
        if let Some(method) = found.clone().find(|m| m.access_flags & 0x100 != 0) {
            if method.code.is_some() || method.access_flags & 0x400 != 0 {
                return Err(invalid("native method has code or is abstract"));
            }
            let is_static = method.access_flags & 8 != 0;
            super::validate_lookup(name, sig, is_static)?;
            return Ok(Resolution::Native(Key {
                class: owner,
                name: name.into(),
                descriptor: sig.into(),
                is_static,
            }));
        }
        if found.next().is_some() {
            return Ok(Resolution::NonNative);
        }
        owner = classes::name(def.parent.as_deref().ok_or_else(unresolved)?)?;
    }
    Err(unresolved())
}

fn record(e: &Engine, key: &Key, address: u64) -> Native {
    Native {
        class: key.class.replace('/', "."),
        method: format!("{}{}", key.name, key.descriptor),
        site: e.locate(address),
    }
}

pub(crate) fn register(e: &mut Engine) -> Result<(), Error> {
    let class = e.arg(0)?;
    let table = e.arg(1)?;
    let count = e.arg(2)? as i32;
    if count < 0 || class == 0 || (count != 0 && table == 0) {
        return Err(Error::GuestAbort(
            "invalid RegisterNatives count, class or table".into(),
        ));
    }
    let requested = e
        .classes
        .iter()
        .find_map(|(name, &id)| (id == class).then(|| name.clone()))
        .ok_or_else(|| Error::InvalidJavaObject("unrecognized RegisterNatives class".into()))?;
    if count == 0 {
        return e.set_ret(0);
    }
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext(
            "RegisterNatives with pending exception".into(),
        ));
    }
    for i in 0..count {
        if e.registry.0.len() >= MAX_RECORDS {
            return Err(Error::Allocation(
                "JNI registration history limit reached".into(),
            ));
        }
        let entry = table
            .checked_add(i as u64 * 24)
            .filter(|address| address.checked_add(23).is_some())
            .ok_or_else(|| invalid("JNINativeMethod table overflow"))?;
        let name_ptr = e.read_u64(entry)?;
        let sig_ptr = e.read_u64(entry + 8)?;
        let address = e.read_u64(entry + 16)?;
        for (ptr, kind, reason) in [
            (name_ptr, "method name", RegistrationFailure::NullName),
            (
                sig_ptr,
                "method signature",
                RegistrationFailure::NullSignature,
            ),
            (
                address,
                "native function",
                RegistrationFailure::NullFunction,
            ),
        ] {
            if ptr == 0 {
                return reject(e, reason, &format!("{kind} is null at index {i}"));
            }
        }
        let name = lookup_text::read(e, name_ptr, invalid)?;
        let descriptor = lookup_text::read(e, sig_ptr, invalid)?;
        let sig = descriptor.strip_prefix('!').unwrap_or(&descriptor);
        let key = match resolve(e, &requested, &name, sig)? {
            Resolution::Native(key) => key,
            resolution => {
                let (kind, reason) = if matches!(resolution, Resolution::NonNative) {
                    ("native", RegistrationFailure::NotNative)
                } else {
                    (
                        "static or non-static",
                        RegistrationFailure::MissingDeclaration,
                    )
                };
                return reject(
                    e,
                    reason,
                    &format!("no {kind} method \"L{requested};.{name}{sig}\""),
                );
            }
        };
        let event = record(e, &key, address);
        e.registry
            .0
            .try_reserve(1)
            .map_err(|_| Error::Allocation("native registration history exhausted".into()))?;
        e.java_methods
            .bindings
            .try_reserve(1)
            .map_err(|_| Error::Allocation("native method binding table exhausted".into()))?;
        e.java_methods.bindings.insert(key, address);
        e.registry.0.push(event);
    }
    e.set_ret(0)
}

// ART visits the methods declared by this class, including static and
// instance overloads. Inherited registrations belong to the superclass.
// This VM models explicit bindings separately from registration events.
pub(crate) fn unregister(e: &mut Engine) -> Result<(), Error> {
    let mirror = e.arg(0)?;
    if mirror == 0 {
        return Err(Error::GuestAbort("null UnregisterNatives class".into()));
    }
    if crate::jni::pending(e).is_some() {
        return Err(Error::JniContext(
            "UnregisterNatives with pending exception".into(),
        ));
    }
    let owner = e
        .classes
        .iter()
        .find_map(|(name, &id)| (id == mirror).then(|| name.clone()))
        .ok_or_else(|| Error::InvalidJavaObject("unrecognized UnregisterNatives class".into()))?;
    archive::ensure_loaded(e, &owner)?;
    let definition = &e.java_methods.classes[&owner].definition;
    if definition.name != format!("L{owner};") {
        return Err(invalid("UnregisterNatives class descriptor mismatch"));
    }
    if bootstrap::owns(&owner) {
        return Err(Error::JavaLinkingUnavailable(
            "cannot unregister built-in SDK methods".into(),
        ));
    }
    e.set_ret(0)?;
    e.java_methods.bindings.retain(|key, _| key.class != owner);
    Ok(())
}

// Every currently published binding, as (class, name, descriptor, is_static).
// The registration history stays append-only; this is the live binding table.
pub(crate) fn binding_keys(e: &Engine) -> Vec<(String, String, String, bool)> {
    let mut keys: Vec<_> = e
        .java_methods
        .bindings
        .keys()
        .map(|key| {
            (
                key.class.clone(),
                key.name.clone(),
                key.descriptor.clone(),
                key.is_static,
            )
        })
        .collect();
    keys.sort();
    keys
}

// A binding is only callable while it still names four bytes of verified
// file-backed instructions in a currently executable module page.
pub(super) fn bound_address(e: &Engine, key: &Key) -> Result<u64, Error> {
    let Some(&address) = e.java_methods.bindings.get(key) else {
        return Err(Error::NativeBindingUnavailable {
            class: key.class.clone(),
            method: key.name.clone(),
            descriptor: key.descriptor.clone(),
            is_static: key.is_static,
        });
    };
    let end = address
        .checked_add(3)
        .ok_or_else(|| invalid("native entry address overflow"))?;
    let regions = e.uc.mem_regions()?;
    let file_code = e.modules.iter().any(|module| {
        address >= module.base
            && end - module.base < module.size
            && e.startup
                .get(&module.base)
                .is_some_and(|image| image.file_code.instruction(address - module.base))
    });
    if !file_code
        || !regions.iter().any(|r| {
            address >= r.begin
                && end <= r.end
                && r.perms & crate::libc_memory::protection_bits(Prot::EXEC) != 0
        })
    {
        return Err(invalid("native entry outside executable module code"));
    }
    Ok(address)
}

pub(crate) fn verified_bindings(e: &Engine) -> Result<Registry, Error> {
    let mut result = Registry::default();
    let regions = e.uc.mem_regions()?;
    for (key, &address) in &e.java_methods.bindings {
        let end = address
            .checked_add(3)
            .ok_or_else(|| invalid("native entry address overflow"))?;
        let file_code = e.modules.iter().any(|module| {
            address >= module.base
                && end - module.base < module.size
                && e.startup
                    .get(&module.base)
                    .is_some_and(|image| image.file_code.instruction(address - module.base))
        });
        if !file_code
            || !regions.iter().any(|r| {
                address >= r.begin
                    && end <= r.end
                    && r.perms & crate::libc_memory::protection_bits(Prot::EXEC) != 0
            })
        {
            return Err(invalid("native entry outside executable module code"));
        }
        result.0.push(record(e, key, address));
    }
    result.0.sort();
    Ok(result)
}

#[cfg(test)]
pub(crate) fn install_test_class(e: &mut Engine) {
    use droidvm_apk::dex::{Class, Method};
    let definition = Class {
        name: "Ltest/Native;".into(),
        parent: Some("Ljava/lang/Object;".into()),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![Method {
            name: "test".into(),
            descriptor: "()V".into(),
            access_flags: 0x101,
            code: None,
        }],
    };
    e.java_methods.classes.insert(
        "test/Native".into(),
        classes::RuntimeClass::new(definition).unwrap(),
    );
}

#[cfg(test)]
mod argument_tests;
#[cfg(test)]
mod binding_tests;
#[cfg(test)]
mod unregister_tests;
