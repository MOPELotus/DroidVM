//! Android 16 libcore Throwable.toString, printStackTrace and getOurStackTrace.
//! Only pinned Throwable subclasses are supported. Guest printing and read-only host diagnostics are separate.
mod elements;

pub(in crate::java) fn current_thread_trace(e: &mut crate::Engine) -> Result<u64, crate::Error> {
    let trace = super::trace::pack(e, e.java_methods.frames.clone())?;
    elements::convert(e, trace)
}
use super::{
    arrays, fields, load_shared, store, MemberReference, Operand, ARGUMENT, ARRAY_BOUNDS,
    ARRAY_STORE, CHANGE, CLASS_DEF_ERROR, CLASS_NOT_FOUND, FIELD_ERROR, INITIALIZER_ERROR,
    INTERRUPTED, METHOD_ERROR, MONITOR_STATE, STRING_BOUNDS, THREAD_STATE, THROWABLE,
};
use crate::{Engine, Error};

const STACK: &str = "[Ljava/lang/StackTraceElement;";

fn field(e: &mut Engine, object: u64, name: &str, descriptor: &str) -> Result<u64, Error> {
    let target = MemberReference {
        owner: format!("L{THROWABLE};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    match fields::read_instance(e, THROWABLE, &target, 2, object)? {
        Operand::Reference(value) => Ok(value),
        _ => Err(Error::InvalidJavaObject(
            "non-reference Throwable field".into(),
        )),
    }
}

fn unsupported() -> Error {
    Error::JavaLinkingUnavailable("unsupported Throwable dispatch or invalid trace data".into())
}

pub(crate) fn describe_exception(e: &mut Engine, object: u64) -> Result<(), Error> {
    describe_uncaught(e, object, String::new())
}

// Assemble the prefix and trace before writing either to the guest sink.
pub(crate) fn describe_uncaught(e: &mut Engine, object: u64, text: String) -> Result<(), Error> {
    let text = render(e, object, text)?;
    crate::stdio::write_java_stderr(e, text.as_bytes())
}

pub(in crate::java) fn render(
    e: &mut Engine,
    object: u64,
    mut text: String,
) -> Result<String, Error> {
    let mut enclosing = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut current = object;
    loop {
        let circular = !seen.insert(current);
        if circular {
            text.push_str("[CIRCULAR REFERENCE: ");
        }
        append_title(e, current, &mut text)?;
        if circular {
            text.push_str("]\n");
            break;
        }
        text.push('\n');
        let stack = materialize_trace(e, current)?;
        enclosing = elements::append(e, stack, &enclosing, &mut text)?;
        let cause = if e.java_instances.values[&current].class == super::INVOCATION_TARGET {
            super::cause::target(e, current)?
        } else {
            field(e, current, "cause", "Ljava/lang/Throwable;")?
        };
        if cause == 0 || cause == current {
            break;
        }
        text.push_str("Caused by: ");
        current = cause;
    }
    Ok(text)
}

// Android 16 Throwable.java:397–399. Only dispatch on known leaves
// inheriting the base implementation. Never stringify a null message.
pub(in crate::java) fn message(e: &mut Engine, object: u64) -> Result<u64, Error> {
    if !crate::java::is_throwable(e, object)? {
        return Err(Error::InvalidJavaObject("invalid pending Throwable".into()));
    }
    let class = &e.java_instances.values[&object].class;
    if !matches!(
        class.as_str(),
        THROWABLE
            | super::IO
            | super::SQL
            | super::SQLITE
            | super::NOT_FOUND
            | FIELD_ERROR
            | METHOD_ERROR
            | CHANGE
            | CLASS_DEF_ERROR
            | super::UNSATISFIED
            | INITIALIZER_ERROR
            | CLASS_NOT_FOUND
            | super::INVOCATION_TARGET
            | super::METHOD_EXCEPTION
            | super::ILLEGAL_ACCESS
            | super::INSTANTIATION
            | super::FIELD_EXCEPTION
            | STRING_BOUNDS
            | ARRAY_BOUNDS
            | super::CURSOR_BOUNDS
            | super::STALE_DATA
            | ARRAY_STORE
            | super::RESOURCE_NOT_FOUND
            | super::CLASS_CAST
            | super::NUMBER_FORMAT
            | super::EXCEPTION
            | "java/lang/RuntimeException"
            | "android/app/StackTrace"
            | "java/lang/SecurityException"
            | "android/app/BackgroundServiceStartNotAllowedException"
            | "android/app/ForegroundServiceStartNotAllowedException"
            | super::ILLEGAL_STATE
            | super::NULL_POINTER
            | ARGUMENT
            | THREAD_STATE
            | INTERRUPTED
            | MONITOR_STATE
    ) && super::sqlite::hierarchy(class).is_none()
        || e.java_methods.classes[class].source.is_some()
    {
        return Err(unsupported());
    }
    super::validate_chain(e, super::hierarchy(class).ok_or_else(unsupported)?)?;
    field(e, object, "detailMessage", "Ljava/lang/String;")
}

fn append_title(e: &mut Engine, object: u64, text: &mut String) -> Result<(), Error> {
    let message = message(e, object)?;
    let class = &e.java_instances.values[&object].class;
    text.push_str(&class.replace('/', "."));
    if message != 0 {
        text.push_str(": ");
        let units = crate::strings::contents(e, message)?;
        text.try_reserve(units.len().saturating_mul(3))
            .map_err(|_| Error::Allocation("Throwable description allocation failed".into()))?;
        text.extend(char::decode_utf16(units.iter().copied()).map(|ch| ch.unwrap_or('?')));
    }
    Ok(())
}

fn materialize_trace(e: &mut Engine, object: u64) -> Result<u64, Error> {
    let suppressed = field(e, object, "suppressedExceptions", "Ljava/util/List;")?;
    if suppressed != 0
        && suppressed != load_shared(e, "java/util/Collections", "EMPTY_LIST", "Ljava/util/List;")?
    {
        return Err(unsupported());
    }
    let stack = field(e, object, "stackTrace", STACK)?;
    let trace = field(e, object, "backtrace", "Ljava/lang/Object;")?;
    if trace == 0 {
        return Ok(stack);
    }
    if (stack != 0
        && stack != load_shared(e, "libcore/util/EmptyArray", "STACK_TRACE_ELEMENT", STACK)?)
        || arrays::descriptor(e, trace) != Some("[Ljava/lang/Object;")
    {
        return Err(unsupported());
    }
    let materialized = elements::convert(e, trace)?;
    store(e, object, "stackTrace", STACK, materialized)?;
    store(e, object, "backtrace", "Ljava/lang/Object;", 0)?;
    Ok(materialized)
}

impl Error {
    /// Identity of a Java exception, with or without a host diagnostic.
    pub fn uncaught_java_object(&self) -> Option<u64> {
        match self {
            Self::UncaughtJavaException { object } | Self::JavaExceptionReport { object, .. } => {
                Some(*object)
            }
            _ => None,
        }
    }
}

impl Engine {
    // Snapshot only at host boundaries. Never reenter guest code or consume a pending exception.
    pub(in crate::java) fn report_java_exception(&self, error: Error) -> Error {
        use crate::java::values::Value;
        let Error::UncaughtJavaException { object } = error else {
            return error;
        };
        let Some(instance) = self.java_instances.values.get(&object) else {
            return error;
        };
        let reference = |name: &str, descriptor: &str| match instance.fields.get(&(
            THROWABLE.into(),
            name.into(),
            descriptor.into(),
        )) {
            Some(Value::Reference(id)) => *id,
            _ => 0,
        };
        let mut summary = instance.class.clone();
        let message = reference("detailMessage", "Ljava/lang/String;");
        if message != 0 {
            if let Ok(units) = crate::strings::contents(self, message) {
                summary.push_str(": ");
                summary.push_str(&String::from_utf16_lossy(&units));
            }
        }
        let mut trace = String::new();
        let raw = reference("backtrace", "Ljava/lang/Object;");
        if raw != 0 {
            if let Ok(frames) = elements::resolve_trace(self, raw) {
                elements::append_frames(&frames, &[], &mut trace);
            }
        } else {
            let _ = elements::append(self, reference("stackTrace", STACK), &[], &mut trace);
        }
        if !trace.is_empty() {
            trace.pop();
            trace.insert(0, '\n');
        }
        Error::JavaExceptionReport {
            object,
            summary,
            trace,
            source: Box::new(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::no_such_method;
    use super::*;
    use crate::{jni, stdio};

    #[test]
    fn describe_is_silent_without_a_pending_exception() {
        let mut e = Engine::new().unwrap();
        jni::call(&mut e, 16).unwrap();
        assert_eq!(stdio::captured_stderr(&e), b"");
        assert!(jni::pending(&e).is_none());
    }

    #[test]
    fn describe_materializes_once_and_restores_the_pending_exception() {
        let mut e = Engine::new().unwrap();
        let object = no_such_method(&mut e, "missing\0方法🦀").unwrap();
        let before = field(&mut e, object, "stackTrace", STACK).unwrap();
        jni::raise(&mut e, object).unwrap();
        jni::call(&mut e, 16).unwrap();
        let after = field(&mut e, object, "stackTrace", STACK).unwrap();
        assert_ne!(before, after);
        assert_eq!(arrays::length(&e, after).unwrap(), 0);
        assert_eq!(
            field(&mut e, object, "backtrace", "Ljava/lang/Object;").unwrap(),
            0
        );
        assert_eq!(jni::pending(&e), Some(object));
        let line = "java.lang.NoSuchMethodError: missing\0方法🦀\n";
        assert_eq!(stdio::captured_stderr(&e), line.as_bytes());
        jni::call(&mut e, 16).unwrap();
        assert_eq!(field(&mut e, object, "stackTrace", STACK).unwrap(), after);
        assert_eq!(stdio::captured_stderr(&e), line.repeat(2).as_bytes());
        assert_eq!(jni::pending(&e), Some(object));
        jni::call(&mut e, 17).unwrap();
        jni::call(&mut e, 16).unwrap();
        assert_eq!(stdio::captured_stderr(&e), line.repeat(2).as_bytes());
    }

    #[test]
    fn describe_includes_resolution_cause_and_preserves_the_pending_root() {
        let mut e = Engine::new().unwrap();
        let cause = super::super::class_not_found(&mut e, "test.Missing").unwrap();
        let error =
            super::super::no_class_def_found(&mut e, "Failed resolution of: Ltest/Missing;", cause)
                .unwrap();
        jni::raise(&mut e, error).unwrap();
        let expected = concat!(
            "java.lang.NoClassDefFoundError: Failed resolution of: Ltest/Missing;\n",
            "Caused by: java.lang.ClassNotFoundException: test.Missing\n"
        );
        for n in 1..=2 {
            jni::call(&mut e, 16).unwrap();
            assert_eq!(jni::pending(&e), Some(error));
            assert_eq!(stdio::captured_stderr(&e), expected.repeat(n).as_bytes());
        }
        assert_eq!(
            field(&mut e, error, "cause", "Ljava/lang/Throwable;").unwrap(),
            cause
        );
    }

    #[test]
    fn describe_keeps_the_initialization_cause_chain_on_retry() {
        use super::super::{class_not_found, initialization_error};
        let mut e = Engine::new().unwrap();
        let cause = class_not_found(&mut e, "test.Missing").unwrap();
        let first = initialization_error(&mut e, cause, None).unwrap();
        jni::raise(&mut e, first).unwrap();
        jni::call(&mut e, 16).unwrap();
        let initial = concat!(
            "java.lang.ExceptionInInitializerError\n",
            "Caused by: java.lang.ClassNotFoundException: test.Missing\n"
        );
        assert_eq!(stdio::captured_stderr(&e), initial.as_bytes());
        assert_eq!(jni::pending(&e), Some(first));
        let stack = field(&mut e, first, "stackTrace", STACK).unwrap();
        assert_eq!(arrays::length(&e, stack).unwrap(), 0);
        jni::call(&mut e, 17).unwrap();

        let retry = initialization_error(&mut e, first, Some("test/Class")).unwrap();
        jni::raise(&mut e, retry).unwrap();
        jni::call(&mut e, 16).unwrap();
        let both =
            format!("{initial}java.lang.NoClassDefFoundError: test.Class\nCaused by: {initial}");
        assert_eq!(stdio::captured_stderr(&e), both.as_bytes());
        assert_eq!(jni::pending(&e), Some(retry));
        assert_eq!(field(&mut e, first, "stackTrace", STACK).unwrap(), stack);
        for (outer, inner) in [(retry, first), (first, cause)] {
            assert_eq!(
                field(&mut e, outer, "cause", "Ljava/lang/Throwable;").unwrap(),
                inner
            );
        }
    }

    #[test]
    fn describe_resolves_file_and_line_from_the_declaring_dex() {
        use crate::java::{classes::RuntimeClass, source::Source, Key};
        use std::sync::Arc;

        // Add a source file and a debug program to the one-method DEX.
        let mut bytes = crate::java::tests::minimal_dex();
        bytes.copy_within(112..128, 300);
        bytes[56..60].copy_from_slice(&5_u32.to_le_bytes());
        bytes[60..64].copy_from_slice(&300_u32.to_le_bytes());
        bytes[316..320].copy_from_slice(&320_u32.to_le_bytes());
        bytes[320..332].copy_from_slice(b"\x0aClass.java\0");
        bytes[176..180].copy_from_slice(&4_u32.to_le_bytes());
        bytes[520..524].copy_from_slice(&340_u32.to_le_bytes());
        bytes[340..344].copy_from_slice(&[42, 0, 0x0e, 0]); // line 42, pc 0
        let source = Source::from_bytes("classes.dex".into(), bytes).unwrap();
        let definition = source
            .dex()
            .unwrap()
            .class("Ltest/Class;")
            .unwrap()
            .unwrap();
        let mut runtime = RuntimeClass::new(definition).unwrap();
        runtime.source = Some(Arc::new(source));
        let mut e = Engine::new().unwrap();
        e.java_methods.classes.insert("test/Class".into(), runtime);
        e.java_methods.frames.push((
            Key {
                class: "test/Class".into(),
                name: "method".into(),
                descriptor: "()V".into(),
                is_static: false,
            },
            0,
        ));
        e.java_methods.execution_depth = 1;
        let object = no_such_method(&mut e, "test").unwrap();
        e.java_methods.execution_depth = 0;
        e.java_methods.frames.clear();
        jni::raise(&mut e, object).unwrap();
        jni::call(&mut e, 16).unwrap();
        assert_eq!(
            stdio::captured_stderr(&e),
            b"java.lang.NoSuchMethodError: test\n\tat test.Class.method(Class.java:42)\n"
        );
        assert_eq!(jni::pending(&e), Some(object));
    }

    fn error_with_frames(e: &mut Engine, name: &str, pcs: &[usize]) -> u64 {
        e.java_methods.frames = pcs
            .iter()
            .map(|&pc| {
                (
                    crate::java::Key {
                        class: "java/lang/Object".into(),
                        name: "run".into(),
                        descriptor: "()V".into(),
                        is_static: false,
                    },
                    pc,
                )
            })
            .collect();
        e.java_methods.execution_depth = pcs.len();
        let object = no_such_method(e, name).unwrap();
        e.java_methods.execution_depth = 0;
        e.java_methods.frames.clear();
        object
    }

    #[test]
    fn describe_materializes_frames_once_and_folds_only_the_shared_tail() {
        let mut e = Engine::new().unwrap();
        let outer = error_with_frames(&mut e, "outer", &[7, 12]);
        let inner = error_with_frames(&mut e, "inner", &[7, 13]);
        store(&mut e, outer, "cause", "Ljava/lang/Throwable;", inner).unwrap();
        jni::raise(&mut e, outer).unwrap();
        let expected = concat!(
            "java.lang.NoSuchMethodError: outer\n",
            "\tat java.lang.Object.run(Unknown Source:12)\n",
            "\tat java.lang.Object.run(Unknown Source:7)\n",
            "Caused by: java.lang.NoSuchMethodError: inner\n",
            "\tat java.lang.Object.run(Unknown Source:13)\n",
            "\t... 1 more\n"
        );
        jni::call(&mut e, 16).unwrap();
        assert_eq!(stdio::captured_stderr(&e), expected.as_bytes());
        let stacks = [outer, inner].map(|id| field(&mut e, id, "stackTrace", STACK).unwrap());
        assert_ne!(stacks[0], stacks[1]);
        jni::call(&mut e, 16).unwrap();
        assert_eq!(stdio::captured_stderr(&e), expected.repeat(2).as_bytes());
        assert_eq!(jni::pending(&e), Some(outer));
        for (id, stack) in [outer, inner].into_iter().zip(stacks) {
            assert_eq!(field(&mut e, id, "stackTrace", STACK).unwrap(), stack);
            assert_eq!(arrays::length(&e, stack).unwrap(), 2);
            assert_eq!(
                field(&mut e, id, "backtrace", "Ljava/lang/Object;").unwrap(),
                0
            );
        }
    }

    #[test]
    fn invalid_method_or_mirror_keeps_the_raw_trace_without_partial_output() {
        for corrupt_method in [true, false] {
            let mut e = Engine::new().unwrap();
            let error = error_with_frames(&mut e, "missing", &[31]);
            let trace = field(&mut e, error, "backtrace", "Ljava/lang/Object;").unwrap();
            let data = arrays::get_reference(&e, trace, 0).unwrap();
            if corrupt_method {
                arrays::put_element(&mut e, data, 0, "[J", &0_u64.to_le_bytes()).unwrap();
            } else {
                let other = e.intern_class("java/lang/String").unwrap();
                arrays::put_reference(&mut e, trace, 1, other).unwrap();
            }
            jni::raise(&mut e, error).unwrap();
            assert!(jni::call(&mut e, 16).is_err());
            assert_eq!(jni::pending(&e), Some(error));
            assert_eq!(
                field(&mut e, error, "backtrace", "Ljava/lang/Object;").unwrap(),
                trace
            );
            assert_eq!(stdio::captured_stderr(&e), b"");
        }
    }

    #[test]
    fn cycles_use_throwable_identity_and_preserve_the_uncaught_prefix() {
        let mut e = Engine::new().unwrap();
        let outer = super::super::incompatible_class_change(&mut e, "type").unwrap();
        let inner = super::super::incompatible_class_change(&mut e, "type").unwrap();
        for (from, to) in [(outer, inner), (inner, outer)] {
            store(&mut e, from, "cause", "Ljava/lang/Throwable;", to).unwrap();
        }
        describe_uncaught(&mut e, outer, "thread: ".into()).unwrap();
        assert_eq!(
            stdio::captured_stderr(&e),
            concat!(
                "thread: java.lang.IncompatibleClassChangeError: type\n",
                "Caused by: java.lang.IncompatibleClassChangeError: type\n",
                "Caused by: [CIRCULAR REFERENCE: java.lang.IncompatibleClassChangeError: type]\n"
            )
            .as_bytes()
        );
    }

    #[test]
    fn unsupported_nested_stack_does_not_lose_the_original_or_print_partial_output() {
        let mut e = Engine::new().unwrap();
        let cause = no_such_method(&mut e, "inner").unwrap();
        let object = no_such_method(&mut e, "outer").unwrap();
        store(&mut e, object, "cause", "Ljava/lang/Throwable;", cause).unwrap();
        let frames = arrays::allocate(&mut e, THROWABLE, STACK, 1).unwrap();
        store(&mut e, cause, "backtrace", "Ljava/lang/Object;", 0).unwrap();
        store(&mut e, cause, "stackTrace", STACK, frames).unwrap();
        jni::raise(&mut e, object).unwrap();
        assert!(matches!(
            jni::call(&mut e, 16),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(jni::pending(&e), Some(object));
        assert_eq!(stdio::captured_stderr(&e), b"");
    }
}
