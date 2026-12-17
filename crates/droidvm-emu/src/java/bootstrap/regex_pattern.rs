//! Android 16 Pattern.java:1376–1420,3520–3534, PatternNative.java:26–53.
//! Each native address names a compiled program owned by this engine.
use super::class_value::store;
use crate::java::{
    constructors::{assign, class_value::construct, throwable},
    fields::Operand,
    instances::Construction,
    values::Value,
};
use crate::{
    regex::{AsciiPattern, PatternError},
    strings, Engine, Error,
};
use std::collections::HashMap;

const OWNER: &str = "java/util/regex/Pattern";
const NATIVE: &str = "com/android/icu/util/regex/PatternNative";
const TYPE: &str = "Lcom/android/icu/util/regex/PatternNative;";
const REG: &str = "Llibcore/util/NativeAllocationRegistry;";
const DESTROY: u64 = 0x0020_0000_0000_0000;

#[derive(Debug, Clone, Default)]
pub(in crate::java) struct Store {
    next: u64,
    programs: HashMap<u64, Binding>,
}
#[derive(Debug, Clone)]
struct Binding {
    native: u64,
    runner: u64,
    program: AsciiPattern,
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid compiled pattern".into())
}
fn unsupported(error: PatternError) -> Error {
    Error::JavaLinkingUnavailable(format!("ASCII pattern subset: {error:?}"))
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let registry = e.new_malloced_registry(DESTROY)?;
    store(e, NATIVE, "REGISTRY", REG, Operand::Reference(registry))
}

fn create(e: &mut Engine, pattern: u64) -> Result<u64, Error> {
    construct(e, &[NATIVE], |e, id, owner| {
        let program =
            AsciiPattern::compile(&strings::contents(e, pattern)?).map_err(unsupported)?;
        let index = e.java_methods.patterns.next + 1;
        if index >= 1 << 48 {
            return Err(invalid());
        }
        let handle = DESTROY | index;
        assign(e, id, owner, "address", "J", Value::Long(handle as i64))?;
        let Value::Reference(registry) =
            e.java_methods.classes[NATIVE].fields[&("REGISTRY".into(), REG.into())]
        else {
            return Err(invalid());
        };
        let runner = e.track_native_allocation(registry, id, handle)?;
        e.java_methods.patterns.next = index;
        e.java_methods.patterns.programs.insert(
            handle,
            Binding {
                native: id,
                runner,
                program,
            },
        );
        Ok(())
    })
}

fn binding(e: &Engine, pattern: u64) -> Result<(u64, &Binding), Error> {
    let instance = |id, owner: &str| {
        e.java_instances
            .values
            .get(&id)
            .filter(|o| o.class == owner && o.construction == Construction::Complete)
            .ok_or_else(invalid)
    };
    let outer = instance(pattern, OWNER)?;
    let Some(&Value::Reference(native)) =
        outer
            .fields
            .get(&(OWNER.into(), "nativePattern".into(), TYPE.into()))
    else {
        return Err(invalid());
    };
    let inner = instance(native, NATIVE)?;
    let Some(&Value::Long(address)) =
        inner
            .fields
            .get(&(NATIVE.into(), "address".into(), "J".into()))
    else {
        return Err(invalid());
    };
    let bound = e
        .java_methods
        .patterns
        .programs
        .get(&(address as u64))
        .filter(|b| b.native == native)
        .ok_or_else(invalid)?;
    Ok((address as u64, bound))
}

impl Engine {
    /// Build a zero-flag guest pattern from a Java String using the ASCII subset.
    pub fn compile_ascii_pattern(&mut self, pattern: u64) -> Result<u64, Error> {
        construct(self, &[OWNER], |e, id, owner| {
            if pattern == 0 {
                return Err(Error::UncaughtJavaException {
                    object: throwable::null_with_message(e, "pattern == null")?,
                });
            }
            if !strings::is_string(e, pattern) {
                return Err(invalid());
            }
            assign(
                e,
                id,
                owner,
                "pattern",
                "Ljava/lang/String;",
                Value::Reference(pattern),
            )?;
            let native = create(e, pattern)?;
            assign(
                e,
                id,
                owner,
                "nativePattern",
                TYPE,
                Value::Reference(native),
            )
        })
    }

    /// Apply a literal replacement to all non-overlapping matches in a guest String.
    pub fn replace_all_ascii(
        &mut self,
        pattern: u64,
        input: u64,
        replacement: &[u16],
    ) -> Result<u64, Error> {
        let (_, bound) = binding(self, pattern)?;
        let text = strings::contents(self, input)?;
        match bound
            .program
            .replace_all(&text, replacement)
            .map_err(unsupported)?
        {
            Some(result) => self.new_utf16_string(&result),
            None => Ok(input),
        }
    }

    /// Run this program's registered cleaner once and retire its handle.
    pub fn release_ascii_pattern(&mut self, pattern: u64) -> Result<(), Error> {
        let (handle, bound) = binding(self, pattern)?;
        let runner = bound.runner;
        if !self.release_native_allocation(runner, |free, ptr| {
            if (free, ptr) == (DESTROY, handle) {
                Ok(())
            } else {
                Err(invalid())
            }
        })? {
            return Err(invalid());
        }
        self.java_methods.patterns.programs.remove(&handle);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn engine() -> Engine {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e
    }
    #[test]
    fn patterns_own_different_handles_and_retire_independently() {
        let mut e = engine();
        let source = e.new_string(r"\w+\.db").unwrap();
        let a = e.compile_ascii_pattern(source).unwrap();
        let b = e.compile_ascii_pattern(source).unwrap();
        assert_ne!(binding(&e, a).unwrap().0, binding(&e, b).unwrap().0);
        let input = e.new_string("/abc.db/xyz.db").unwrap();
        let replacement = [88];
        let out = e.replace_all_ascii(a, input, &replacement).unwrap();
        assert_eq!(
            String::from_utf16(&strings::contents(&e, out).unwrap()).unwrap(),
            "/X/X"
        );
        e.release_ascii_pattern(a).unwrap();
        assert!(e.release_ascii_pattern(a).is_err());
        assert!(e.replace_all_ascii(a, input, &replacement).is_err());
        assert_eq!(e.replace_all_ascii(b, out, &replacement).unwrap(), out);
        e.release_ascii_pattern(b).unwrap();
        assert_eq!(e.java_methods.patterns.programs.len(), 0);
    }
    #[test]
    fn null_and_unsupported_patterns_publish_no_program() {
        let mut e = engine();
        let Err(Error::UncaughtJavaException { object }) = e.compile_ascii_pattern(0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
        let source = e.new_string("(test)").unwrap();
        assert!(matches!(
            e.compile_ascii_pattern(source),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(e.java_methods.patterns.next, 0);
    }
}
