//! Android 16 String.java:3022–3027,3073–3075 and Pattern.java:1173–1258.
//! Pattern.fastSplit compares UTF-16 code units. Other patterns need Matcher.
use super::Register;
use crate::java::{
    arrays, classes,
    constructors::throwable,
    fields::{self, Operand},
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::MemberReference;

const PATTERN: &str = "java/util/regex/Pattern";
const EMPTY: &str = "libcore/util/EmptyArray";
const ARRAY: &str = "[Ljava/lang/String;";

fn constant(e: &mut Engine, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let key = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: ty.into(),
    };
    match fields::read(e, owner, &key, 2)? {
        Operand::Reference(id) if id != 0 => Ok(id),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

fn delimiter(e: &mut Engine, regex: u64) -> Result<u16, Error> {
    classes::initialize_engine(e, PATTERN, e.current_tid)?;
    if regex == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let meta = constant(e, PATTERN, "FASTSPLIT_METACHARACTERS", "Ljava/lang/String;")?;
    let chars = strings::contents(e, meta)?;
    match &*strings::contents(e, regex)? {
        [ch] if !(0xd800..=0xdfff).contains(ch) && !chars.contains(ch) => Ok(*ch),
        [92, ch] if chars.contains(ch) => Ok(*ch),
        _ => Err(Error::JavaLinkingUnavailable(
            "String.split requires Pattern.compile and Matcher outside fastSplit".into(),
        )),
    }
}

pub(in crate::java) fn split(
    e: &mut Engine,
    receiver: u64,
    input: &[u16],
    regex: u64,
    limit: i32,
) -> Result<u64, Error> {
    let sep = delimiter(e, regex)?;
    if input.is_empty() {
        let array = arrays::allocate(e, PATTERN, ARRAY, 1)?;
        let empty = e.intern_utf16_string(&[])?;
        arrays::put_reference(e, array, 0, empty)?;
        return Ok(array);
    }
    let end = if limit == 0 {
        let Some(last) = input.iter().rposition(|&c| c != sep) else {
            return constant(e, EMPTY, "STRING", ARRAY);
        };
        last + 1
    } else {
        input.len()
    };
    let max = usize::try_from(limit)
        .ok()
        .filter(|&v| v > 0)
        .unwrap_or(usize::MAX);
    let parts = || input[..end].splitn(max, |&c| c == sep);
    let len = i32::try_from(parts().count())
        .map_err(|_| Error::InvalidJavaObject("split array length".into()))?;
    let array = arrays::allocate(e, PATTERN, ARRAY, len)?;
    for (i, part) in parts().enumerate() {
        let value = if part.len() == input.len() {
            receiver
        } else {
            e.new_utf16_string(part)?
        };
        arrays::put_reference(e, array, i as i32, value)?;
    }
    Ok(array)
}

pub(super) fn invoke(
    e: &mut Engine,
    receiver: u64,
    input: &[u16],
    descriptor: &str,
    args: &[Register],
) -> Result<u64, Error> {
    let invalid = || Error::InvalidJavaMethod("invalid String.split arguments".into());
    let (arg, limit) = match (descriptor, args) {
        ("(Ljava/lang/String;)[Ljava/lang/String;", [arg]) => (arg, 0),
        ("(Ljava/lang/String;I)[Ljava/lang/String;", [arg, Register::Word(limit)]) => {
            (arg, *limit as i32)
        }
        _ => return Err(invalid()),
    };
    let regex = match arg {
        Register::Reference(id) => *id,
        Register::Word(0) => 0,
        _ => return Err(invalid()),
    };
    split(e, receiver, input, regex, limit)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn run(e: &mut Engine, id: u64, regex: u64, limit: i32) -> u64 {
        let input = strings::contents(e, id).unwrap();
        split(e, id, &input, regex, limit).unwrap()
    }

    #[test]
    fn limit_and_literal_delimiters_match_android_utf16_rules() {
        let mut e = Engine::new().unwrap();
        let regex = e.new_string("\\.").unwrap();
        let data = [46, 0xd801, 46, 46, 0xdc00, 46, 46];
        let id = e.new_utf16_string(&data).unwrap();
        for (limit, want) in [
            (0, vec![&data[0..0], &data[1..2], &[], &data[4..5]]),
            (-1, vec![&[], &data[1..2], &[], &data[4..5], &[], &[]]),
            (1, vec![&data[..]]),
            (2, vec![&[], &data[1..]]),
            (3, vec![&[], &data[1..2], &data[3..]]),
        ] {
            let array = run(&mut e, id, regex, limit);
            assert_eq!(arrays::length(&e, array).unwrap(), want.len());
            for (i, expected) in want.into_iter().enumerate() {
                let actual = arrays::get_reference(&e, array, i as i32).unwrap();
                assert_eq!(actual == id, limit == 1);
                assert_eq!(&*strings::contents(&e, actual).unwrap(), expected);
            }
        }
    }

    #[test]
    fn empty_input_interns_the_literal_and_only_all_delimiters_share_an_array() {
        let mut e = Engine::new().unwrap();
        let regex = e.new_string(";").unwrap();
        let empty = e.new_string("").unwrap();
        let first = run(&mut e, empty, regex, 0);
        assert_ne!(first, run(&mut e, empty, regex, 0));
        assert_eq!(arrays::length(&e, first).unwrap(), 1);
        assert_eq!(
            arrays::get_reference(&e, first, 0).unwrap(),
            e.intern_utf16_string(&[]).unwrap()
        );
        let id = e.new_string(";;;").unwrap();
        let shared = run(&mut e, id, regex, 0);
        assert_eq!(arrays::length(&e, shared).unwrap(), 0);
        assert_eq!(shared, run(&mut e, regex, regex, 0));
        let parts = run(&mut e, id, regex, -1);
        assert_eq!(arrays::length(&e, parts).unwrap(), 4);
        assert_ne!(
            arrays::get_reference(&e, parts, 0).unwrap(),
            arrays::get_reference(&e, parts, 1).unwrap()
        );
    }

    #[test]
    fn rejects_patterns_requiring_the_matcher_and_throws_on_null() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        for re in ["", ".", "\\s", "::", "[a]"] {
            let id = e.new_string(re).unwrap();
            assert!(matches!(
                delimiter(&mut e, id),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
        let id = e.new_utf16_string(&[0xd800]).unwrap();
        assert!(matches!(
            delimiter(&mut e, id),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        let Err(Error::UncaughtJavaException { object }) = delimiter(&mut e, 0) else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NullPointerException"
        );
    }

    #[test]
    fn jni_split_preserves_an_unsplit_receiver() {
        use crate::java::bytecode::file_jni_tests::{call, method};
        let mut e = Engine::new().unwrap();
        crate::jni::install_jvm(&mut e).unwrap();
        let class = e.intern_class("java/lang/String").unwrap();
        let split = method(
            &mut e,
            class,
            "split",
            "(Ljava/lang/String;)[Ljava/lang/String;",
        );
        let id = e.new_string("example.org").unwrap();
        let regex = e.new_string(";").unwrap();
        let array = call(&mut e, 34, &[id, split, regex]);
        assert_eq!(call(&mut e, 171, &[array]), 1);
        let item = call(&mut e, 173, &[array, 0]);
        assert_eq!(call(&mut e, 24, &[id, item]), 1);
    }
}
