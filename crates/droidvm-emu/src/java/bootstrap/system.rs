//! System.java:119–202,1050–1186,1799–1807. Boot inputs are explicit.
//! No inherited host properties or implicit empty VM argument list.
use super::{class_value::store, new_default, properties};
use crate::java::{
    classes::State, constructors::class_value::construct, fields::Operand, map_lookup, monitor,
    system_clock::SYSTEM, values::Value,
};
use crate::{Engine, Error, JavaPropertyOperation as Op, JavaPropertyPlan};
use std::sync::Arc;
const CHILD: &str = "java/lang/System$PropertiesWithNonOverrideableDefaults";
const PROP: &str = "Ljava/util/Properties;";

impl Engine {
    /// Bind the guest property sources before first active use of Java System.
    /// Explicit charset encoders still require separate runtime support.
    pub fn configure_java_properties(&mut self, plan: JavaPropertyPlan) -> Result<(), Error> {
        if self.java_property_plan.is_some()
            || self.java_methods.classes[SYSTEM].state != State::Uninitialized
        {
            return Err(Error::DeviceProfile(
                "Java boot properties already bound or active".into(),
            ));
        }
        crate::java::file::bind_boot_properties(self, &plan)?;
        self.java_property_plan = Some(Arc::new(plan));
        Ok(())
    }
}

fn child(e: &mut Engine, defaults: u64) -> Result<u64, Error> {
    construct(
        e,
        &[
            "java/util/Dictionary",
            "java/util/Hashtable",
            properties::OWNER,
            CHILD,
        ],
        |e, id, owner| {
            if owner == properties::OWNER {
                properties::construct(e, id, Some(&Value::Reference(defaults)))?;
            }
            Ok(())
        },
    )
}

fn update(e: &mut Engine, props: u64, key: &str, value: Option<&str>) -> Result<(), Error> {
    let key = e.new_string(key)?;
    let value = value.map(|s| e.new_string(s)).transpose()?;
    monitor::check_synchronized(e, props)?;
    let table = properties::table(e, props)?;
    map_lookup::startup::change(e, table, key, value)?;
    Ok(())
}

fn populate(e: &mut Engine, plan: &JavaPropertyPlan) -> Result<u64, Error> {
    let defaults = new_default(e, SYSTEM, PROP)?;
    let mut props = 0;
    for op in plan.operations() {
        match op {
            Op::Default(k, v) => update(e, defaults, k, v.as_deref())?,
            Op::CreateChangeable => {
                store(
                    e,
                    SYSTEM,
                    "unchangeableProps",
                    PROP,
                    Operand::Reference(defaults),
                )?;
                props = child(e, defaults)?;
            }
            Op::Changeable(k, v) => {
                if properties::get(e, defaults, k)? != 0 {
                    return Err(Error::InvalidJavaObject(
                        "attempted protected property override".into(),
                    ));
                }
                update(e, props, k, Some(v))?;
            }
            Op::PublishChangeable => store(e, SYSTEM, "props", PROP, Operand::Reference(props))?,
            Op::IgnoredOverride(_) => {
                return Err(Error::JavaLinkingUnavailable(
                    "System.logE for ignored boot property unavailable".into(),
                ))
            }
        }
    }
    Ok(props)
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let plan = e
        .java_property_plan
        .clone()
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(SYSTEM.into()))?;
    let lock = new_default(e, SYSTEM, "Ljava/lang/Object;")?;
    store(
        e,
        SYSTEM,
        "LOCK",
        "Ljava/lang/Object;",
        Operand::Reference(lock),
    )?;
    store(
        e,
        SYSTEM,
        "cons",
        "Ljava/io/Console;",
        Operand::Reference(0),
    )?;
    let props = populate(e, &plan)?;
    let separator = properties::get(e, props, "line.separator")?;
    store(
        e,
        SYSTEM,
        "lineSeparator",
        "Ljava/lang/String;",
        Operand::Reference(separator),
    )?;
    super::standard_streams::publish(e, props)?;
    super::vm::finish(e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{bootstrap::concurrent_map::tests::fixture, classes};
    use crate::java_properties::fixture_plan as plan;
    #[test]
    fn boot_properties_bind_file_paths_once_and_reject_inconsistent_snapshots() {
        let mut e = fixture();
        e.configure_java_file_properties("/", None, None, None)
            .unwrap();
        for arg in ["java.home=/another", "user.dir=/other"] {
            assert!(e.configure_java_properties(plan(&[arg.into()])).is_err());
            assert!(e.java_property_plan.is_none());
        }
        e.configure_java_properties(plan(&[])).unwrap();
        assert_eq!(
            e.java_file_directories(),
            Some(("/apex/com.android.art", "/"))
        );
        let mut e = fixture();
        e.configure_java_properties(plan(&["user.dir=/guest".into()]))
            .unwrap();
        assert_eq!(
            e.java_file_directories(),
            Some(("/apex/com.android.art", "/guest"))
        );
        assert!(e
            .configure_java_file_properties("/", None, None, None)
            .is_err());
    }

    fn field(e: &Engine, name: &str, ty: &str) -> u64 {
        let Value::Reference(id) = e.java_methods.classes[SYSTEM].fields[&(name.into(), ty.into())]
        else {
            panic!()
        };
        id
    }
    #[test]
    fn boot_properties_are_guest_objects_before_standard_streams() {
        let mut e = fixture();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_java_properties(plan(&[])).unwrap();
        assert!(e.configure_java_properties(plan(&[])).is_err());
        classes::initialize_engine(&mut e, SYSTEM, 1).unwrap();
        let defaults = field(&e, "unchangeableProps", PROP);
        let props = field(&e, "props", PROP);
        assert_ne!(defaults, props);
        assert_eq!(e.java_instances.values[&props].class, CHILD);
        for (k, v) in [
            ("file.encoding", "UTF-8"),
            ("user.language", "zh"),
            ("user.name", "guest"),
            ("java.io.tmpdir", "/tmp"),
            ("user.home", ""),
            ("java.runtime.name", "Android Runtime"),
        ] {
            let value = properties::get(&mut e, props, k).unwrap();
            assert_eq!(
                crate::strings::contents(&e, value).unwrap().as_ref(),
                v.encode_utf16().collect::<Vec<_>>()
            );
        }
        assert_eq!(properties::get(&mut e, defaults, "user.home").unwrap(), 0);
        assert_eq!(
            properties::get(&mut e, props, "line.separator").unwrap(),
            field(&e, "lineSeparator", "Ljava/lang/String;")
        );
        assert_eq!(e.java_methods.classes[SYSTEM].state, State::Initialized);
    }
    fn instance_ref(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> u64 {
        let Value::Reference(value) =
            e.java_instances.values[&id].fields[&(owner.into(), name.into(), ty.into())]
        else {
            panic!()
        };
        value
    }
    #[test]
    fn stream_publication_preserves_standard_descriptors_and_buffer_sizes() {
        let mut e = fixture();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_java_properties(plan(&[])).unwrap();
        classes::initialize_engine(&mut e, SYSTEM, 1).unwrap();
        let mut buffers = std::collections::HashSet::new();
        for (name, kind) in [("in", "Input"), ("out", "Output"), ("err", "Output")] {
            let buffered = if kind == "Input" {
                field(&e, name, "Ljava/io/InputStream;")
            } else {
                let print = field(&e, name, "Ljava/io/PrintStream;");
                assert_eq!(
                    e.java_instances.values[&print].fields
                        [&("java/io/PrintStream".into(), "autoFlush".into(), "Z".into())],
                    Value::Boolean(true)
                );
                instance_ref(
                    &e,
                    print,
                    "java/io/FilterOutputStream",
                    "out",
                    "Ljava/io/OutputStream;",
                )
            };
            let buf = instance_ref(
                &e,
                buffered,
                &format!("java/io/Buffered{kind}Stream"),
                "buf",
                "[B",
            );
            assert!(buffers.insert(buf));
            assert_eq!(crate::java::arrays::length(&e, buf).unwrap(), 128);
            let raw = instance_ref(
                &e,
                buffered,
                &format!("java/io/Filter{kind}Stream"),
                if kind == "Input" { "in" } else { "out" },
                &format!("Ljava/io/{kind}Stream;"),
            );
            let fd = instance_ref(
                &e,
                raw,
                &format!("java/io/File{kind}Stream"),
                "fd",
                "Ljava/io/FileDescriptor;",
            );
            assert_eq!(
                e.java_methods.classes["java/io/FileDescriptor"].fields
                    [&(name.into(), "Ljava/io/FileDescriptor;".into())],
                Value::Reference(fd)
            );
        }
    }

    #[test]
    fn explicit_encoding_stops_before_publishing_that_output() {
        for (key, out_ready) in [
            ("sun.stdout.encoding=", false),
            ("sun.stderr.encoding=UTF-8", true),
        ] {
            let mut e = fixture();
            crate::jni::start_main(&mut e).unwrap();
            e.configure_java_properties(plan(&[key.into()])).unwrap();
            let result = classes::initialize_engine(&mut e, SYSTEM, 1);
            assert!(
                matches!(&result,Err(Error::JavaLinkingUnavailable(s)) if s.contains("charset construction")),
                "{result:?}"
            );
            assert_ne!(field(&e, "in", "Ljava/io/InputStream;"), 0);
            assert_eq!(field(&e, "out", "Ljava/io/PrintStream;") != 0, out_ready);
            assert_eq!(field(&e, "err", "Ljava/io/PrintStream;"), 0);
            assert_ne!(e.java_methods.classes[SYSTEM].state, State::Initialized);
        }
    }
}
