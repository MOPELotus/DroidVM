//! Android 16 System.java:1763–1780 and native System.c:147–169.
use super::{classes::State, constructors::throwable, system_clock::SYSTEM};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::Method;
const MAP: &str = "(Ljava/lang/String;)Ljava/lang/String;";

pub(super) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    [
        ("mapLibraryName", MAP, 0x109),
        (
            "arraycopy",
            "(Ljava/lang/Object;ILjava/lang/Object;II)V",
            0x109,
        ),
        ("getProperty", MAP, 9),
        ("getProperty", WITH_DEFAULT, 9),
        ("loadLibrary", "(Ljava/lang/String;)V", 9),
    ]
    .into_iter()
    .filter(move |_| owner == SYSTEM)
    .map(|(name, descriptor, access_flags)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags,
        code: None,
    })
}
pub(super) fn declared(e: &Engine, owner: &str, name: &str, desc: &str) -> Result<bool, Error> {
    let Some(expected) = definitions(owner).find(|m| m.name == name && m.descriptor == desc) else {
        return Ok(false);
    };
    let c = &e.java_methods.classes[SYSTEM];
    if c.source.is_some()
        || !matches!(
            c.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(super::bootstrap::shapes::Initializer::System)
        )
        || !c.definition.methods.iter().any(|m| {
            m.name == name
                && m.descriptor == desc
                && m.access_flags == expected.access_flags
                && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "untrusted System declaration".into(),
        ));
    }
    Ok(true)
}

pub(super) const WITH_DEFAULT: &str = "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";

// Android 16 System.java:279,1319–1327,1355–1363,1442–1449.
// Android has no active SecurityManager. Keep Java UTF-16 keys intact.
pub(super) fn get_property(e: &mut Engine, key: u64, default: u64) -> Result<u64, Error> {
    if e.java_methods.classes[SYSTEM].state != State::Initialized {
        return Err(Error::JavaClassInitializationUnavailable(SYSTEM.into()));
    }
    if default != 0 && !strings::is_string(e, default) {
        return Err(Error::InvalidJavaMethod(
            "expected String property default".into(),
        ));
    }
    if key == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::null_with_message(e, "key can't be null")?,
        });
    }
    if strings::contents(e, key)?.is_empty() {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, "key can't be empty")?,
        });
    }
    let Some(&super::values::Value::Reference(props)) = e.java_methods.classes[SYSTEM]
        .fields
        .get(&("props".into(), "Ljava/util/Properties;".into()))
    else {
        return Err(Error::InvalidJavaObject("missing System.props".into()));
    };
    if props == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "uninitialized System.props".into(),
        ));
    }
    let value = super::bootstrap::properties::get_string(e, props, key)?;
    Ok(if value == 0 { default } else { value })
}

pub(super) fn map_name(e: &mut Engine, name: u64) -> Result<u64, Error> {
    if e.java_methods.classes[SYSTEM].state != State::Initialized {
        return Err(Error::JavaClassInitializationUnavailable(SYSTEM.into()));
    }
    if name == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let units = strings::contents(e, name)?;
    if units.len() > 240 {
        return Err(Error::UncaughtJavaException {
            object: throwable::argument_with_message(e, "name too long")?,
        });
    }
    let mut mapped = Vec::with_capacity(units.len() + 6);
    mapped.extend("lib".encode_utf16());
    mapped.extend_from_slice(&units);
    mapped.extend(".so".encode_utf16());
    strings::create(e, &mapped)
}

// System.java:1763–1765, ClassLoader.java:1998–2006, Runtime.java:1010–1013,
// 1054–1103. The two framework forwarding calls are modeled here, so the
// top managed frame is the declaring class of the caller of System.loadLibrary.
pub(super) fn load_library(e: &mut Engine, name: u64) -> Result<(), Error> {
    use super::classes;
    let runtime = super::bootstrap::runtime::get(e, SYSTEM)?;
    for owner in ["sun/reflect/Reflection", "dalvik/system/VMStack"] {
        classes::initialize_engine(e, owner, e.current_tid)?;
    }
    let caller = e.java_methods.frames.last().map(|(k, _)| k.class.clone());
    let mirror = caller
        .as_deref()
        .map(|class| e.intern_class(class))
        .transpose()?;
    classes::initialize_engine(e, "java/lang/ClassLoader", e.current_tid)?;
    let loader = match mirror {
        Some(id) => super::class_queries::class_loader(e, id)?,
        None => 0,
    };
    super::monitor::synchronized(e, runtime, |e| load_library_locked(e, loader, mirror, name))
}

fn load_library_locked(
    e: &mut Engine,
    loader: u64,
    mirror: Option<u64>,
    name: u64,
) -> Result<(), Error> {
    use super::fields::{self, Operand};
    let separator = droidvm_apk::dex::MemberReference {
        owner: "Ljava/io/File;".into(),
        name: "separatorChar".into(),
        descriptor: "C".into(),
    };
    let Operand::Word(slash) = fields::read(e, "java/lang/Runtime", &separator, 5)? else {
        return Err(Error::InvalidJavaField("invalid File.separatorChar".into()));
    };
    if name == 0 {
        return Err(Error::UncaughtJavaException{ object:throwable::null_with_message(e,"Attempt to invoke virtual method 'int java.lang.String.indexOf(int)' on a null object reference")?});
    }
    let units = strings::contents(e, name)?;
    if units.contains(&(slash as u16)) {
        let mut message: Vec<_> = "Directory separator should not appear in library name: "
            .encode_utf16()
            .collect();
        message.extend_from_slice(&units);
        let text = strings::create(e, &message)?;
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/lang/UnsatisfiedLinkError", text)?,
        });
    }
    if loader == 0
        || e.java_instances
            .values
            .get(&loader)
            .is_some_and(|o| o.class == "java/lang/BootClassLoader")
    {
        return Err(Error::JavaLinkingUnavailable(
            "Runtime boot library path search unavailable".into(),
        ));
    }
    let filename = super::dex_path::loader::library_filename(e, loader, name)?;
    let caller = mirror
        .ok_or_else(|| Error::InvalidJavaMethod("missing application library caller".into()))?;
    if e.managed_native_loader == Some(loader) {
        return load_installed(e, filename);
    }
    let unavailable = Error::JavaNativeLoadUnavailable {
        filename: String::from_utf16_lossy(&strings::contents(e, filename)?),
        loader,
        caller,
    };
    let text = strings::create(
        e,
        &unavailable.to_string().encode_utf16().collect::<Vec<_>>(),
    )?;
    Err(Error::UncaughtJavaException {
        object: throwable::from_reference(e, "java/lang/UnsatisfiedLinkError", text)?,
    })
}

// This path accepts only exact guest installations. Never interpret a
// soname using the host's library search path or infer a namespace.
fn load_installed(e: &mut Engine, filename: u64) -> Result<(), Error> {
    let path = strings::encode_art_utf8(&strings::contents(e, filename)?);
    if !path.starts_with(b"/") {
        return Err(Error::JavaLinkingUnavailable(
            "native linker namespace lookup unavailable".into(),
        ));
    }
    e.require_idle_execution()?;
    super::dex_file::check_lookup(e)?;
    let bytes = e.installed_library_bytes(&path)?;
    let name = path
        .rsplit(|&b| b == b'/')
        .next()
        .and_then(|s| std::str::from_utf8(s).ok())
        .ok_or_else(|| Error::InvalidJavaMethod("invalid native filename".into()))?;
    let input = crate::elf::Input::new(e, name, &bytes)?;
    let tid = e.current_tid;
    let mut rejection = None;
    let result = e.load_jni_report(input, false, &mut rejection);
    let result = crate::jni::managed_return(e, tid, result).map(|_| ());
    native_load_return(e, filename, result, rejection)
}

// Android 16 OpenjdkJvm.cc JVM_NativeLoad clears the pending exception
// on rejection. Runtime.loadLibrary0 throws the returned error string.
// Keep interpreter faults and JNI boundary errors outside Java catch blocks.
fn native_load_return(
    e: &mut Engine,
    filename: u64,
    result: Result<(), Error>,
    rejection: Option<crate::startup::Rejection>,
) -> Result<(), Error> {
    use crate::startup::Rejection;
    let Some(reason) = rejection else {
        return result;
    };
    if !matches!(
        result,
        Err(Error::UncaughtJavaException { .. }
            | Error::OnLoadFailed
            | Error::InvalidJniVersion(_))
    ) {
        return result;
    }
    let prefix = match reason {
        Rejection::Previous => "JNI_OnLoad failed on a previous attempt to load ",
        Rejection::Returned(u32::MAX) => "JNI_ERR returned from JNI_OnLoad in ",
        Rejection::Returned(_) => "Bad JNI version returned from JNI_OnLoad in ",
    };
    let mut message: Vec<_> = prefix.encode_utf16().collect();
    message.push(u16::from(b'"'));
    message.extend_from_slice(&strings::contents(e, filename)?);
    message.push(u16::from(b'"'));
    if let Rejection::Returned(v) = reason {
        if v != u32::MAX {
            message.extend(format!(": {}", v as i32).encode_utf16());
        }
    }
    let text = strings::create(e, &message)?;
    Err(Error::UncaughtJavaException {
        object: throwable::from_reference(e, "java/lang/UnsatisfiedLinkError", text)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap::concurrent_map::tests::fixture, classes};

    #[test]
    fn managed_native_load_diagnostic_names_the_guest_library() {
        let error = Error::JavaNativeLoadUnavailable {
            filename: "/data/app/example/lib/arm64/libprobe.so".into(),
            loader: 0x1234,
            caller: 0x5678,
        };
        assert!(error.to_string().contains("libprobe.so"));
    }

    #[test]
    fn native_load_reports_rejections_without_masking_vm_faults() {
        use crate::startup::Rejection;
        let mut e = fixture();
        crate::jni::start_main(&mut e).unwrap();
        let path = e.new_string("/库/test.so").unwrap();
        for (reason, cause, expected) in [
            (
                Rejection::Previous,
                Error::OnLoadFailed,
                "JNI_OnLoad failed on a previous attempt to load \"/库/test.so\"",
            ),
            (
                Rejection::Returned(u32::MAX),
                Error::OnLoadFailed,
                "JNI_ERR returned from JNI_OnLoad in \"/库/test.so\"",
            ),
            (
                Rejection::Returned(u32::MAX - 1),
                Error::InvalidJniVersion(4_294_967_294),
                "Bad JNI version returned from JNI_OnLoad in \"/库/test.so\": -2",
            ),
        ] {
            let Err(Error::UncaughtJavaException { object }) =
                native_load_return(&mut e, path, Err(cause), Some(reason))
            else {
                panic!()
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/UnsatisfiedLinkError"
            );
            let text = throwable::message(&mut e, object).unwrap();
            assert!(strings::contents(&e, text)
                .unwrap()
                .iter()
                .copied()
                .eq(expected.encode_utf16()));
        }
        assert!(matches!(
            native_load_return(
                &mut e,
                path,
                Err(Error::Timeout(3)),
                Some(Rejection::Previous)
            ),
            Err(Error::Timeout(3))
        ));
        assert!(matches!(
            native_load_return(&mut e, path, Err(Error::OnLoadFailed), None),
            Err(Error::OnLoadFailed)
        ));
        assert!(matches!(
            native_load_return(
                &mut e,
                path,
                Err(Error::UncaughtJavaException { object: 123 }),
                None
            ),
            Err(Error::UncaughtJavaException { object: 123 })
        ));
    }

    #[test]
    fn library_names_reject_separators_after_resolving_the_caller() {
        let mut e = fixture();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_java_properties(crate::java_properties::fixture_plan(&[]))
            .unwrap();
        classes::initialize_engine(&mut e, SYSTEM, 1).unwrap();
        let invalid = e.new_string("dir/file").unwrap();
        let Err(Error::UncaughtJavaException { object }) = load_library(&mut e, invalid) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/UnsatisfiedLinkError"
        );
        let message = throwable::message(&mut e, object).unwrap();
        assert_eq!(
            strings::contents(&e, message).unwrap().as_ref(),
            "Directory separator should not appear in library name: dir/file"
                .encode_utf16()
                .collect::<Vec<_>>()
        );
        let Err(Error::UncaughtJavaException { object }) = load_library(&mut e, 0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        let runtime = super::super::bootstrap::runtime::get(&mut e, SYSTEM).unwrap();
        assert!(super::super::monitor::unlocked(&e, runtime).unwrap());
        let valid = e.new_string("example").unwrap();
        assert!(matches!(
            load_library(&mut e, valid),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert!(super::super::monitor::unlocked(&e, runtime).unwrap());
        assert!(e.modules.is_empty());
    }
}
