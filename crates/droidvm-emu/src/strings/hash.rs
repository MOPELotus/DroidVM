//! Android 16 `String.hashCode()` (String.java:1882). ART's
//! `String::GetHashCode` (string-inl.h:91) recomputes a stored zero via
//! `ComputeAndSetHashCode` (string.cc:64), even for a nonempty string.
use crate::{Engine, Error};

pub(crate) fn hash_code(engine: &mut Engine, object: u64) -> Result<u32, Error> {
    // String contents are immutable and remain rooted for the engine lifetime.
    if let Some(&cached) = engine.strings.hashes.get(&object) {
        return Ok(cached);
    }
    let contents = super::contents(engine, object)?;
    // Java charAt visits each unsigned UTF-16 unit, including lone surrogates.
    // Preserve the bit pattern of the Java int result across overflow.
    let hash = contents.iter().fold(0_u32, |hash, &unit| {
        hash.wrapping_mul(31).wrapping_add(u32::from(unit))
    });
    if hash != 0 {
        engine
            .strings
            .hashes
            .try_reserve(1)
            .map_err(|_| Error::Allocation("String hash cache allocation failed".into()))?;
        engine.strings.hashes.insert(object, hash);
    }
    Ok(hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_including_wrapped_nonempty_results_remains_uncached() {
        let mut engine = Engine::new().unwrap();
        // The last vector is 2^32 in base 31.
        let cases: &[&[u16]] = &[&[], &[0], &[0, 0], &[4, 26, 0, 19, 29, 24, 4]];
        for &units in cases {
            let object = engine.new_utf16_string(units).unwrap();
            for _ in 0..2 {
                assert_eq!(hash_code(&mut engine, object).unwrap(), 0);
                assert!(!engine.strings.hashes.contains_key(&object));
            }
        }
    }

    #[test]
    fn hash_uses_utf16_units_in_order_with_java_int_overflow() {
        let mut engine = Engine::new().unwrap();
        let cases: &[(&[u16], u32)] = &[
            (&[0x0080, 0x00ff], 0x107f),
            (&[65, 0, 66], 0xf443),
            (&[0xd83d, 0xde00], 0x001b_0d63),
            (&[0xd800], 0xd800),
            (&[0xdc00], 0xdc00),
            (&[0xd800, 65, 0xdc00], 0x032b_bbdf),
            (&[0xffff; 17], 0xdeda_00ff),
        ];
        for &(units, expected) in cases {
            let object = engine.new_utf16_string(units).unwrap();
            assert_eq!(hash_code(&mut engine, object).unwrap(), expected);
            assert_eq!(engine.strings.hashes.get(&object), Some(&expected));
            assert_eq!(hash_code(&mut engine, object).unwrap(), expected);
        }
        let object = engine.new_string("polygenelubricants").unwrap();
        assert_eq!(hash_code(&mut engine, object).unwrap(), 0x8000_0000);
    }

    #[test]
    fn equal_and_colliding_strings_cache_independently_in_each_vm() {
        let mut first = Engine::new().unwrap();
        let mut second = Engine::new().unwrap();
        let original = first.new_string("FB").unwrap();
        let duplicate = first.new_string("FB").unwrap();
        let collision = first.new_string("Ea").unwrap();
        let other = second.new_string("world").unwrap();
        assert_ne!(original, duplicate);
        assert_eq!(hash_code(&mut first, original).unwrap(), 0x08bc);
        assert!(!first.strings.hashes.contains_key(&duplicate));
        assert!(!first.strings.hashes.contains_key(&collision));
        assert!(!second.strings.hashes.contains_key(&other));
        assert_eq!(hash_code(&mut second, other).unwrap(), 0x06c1_1b92);
        for id in [duplicate, collision, original] {
            assert_eq!(hash_code(&mut first, id).unwrap(), 0x08bc);
            assert_eq!(first.strings.hashes.get(&id), Some(&0x08bc));
        }
        assert_eq!(hash_code(&mut second, other).unwrap(), 0x06c1_1b92);
    }

    #[test]
    fn invalid_handles_cannot_populate_the_cache() {
        let mut engine = Engine::new().unwrap();
        let object = engine.new_string("hello").unwrap();
        assert_eq!(hash_code(&mut engine, object).unwrap(), 0x05e9_18d2);
        let before = engine.strings.hashes.clone();
        for bad in [0, object + 1, u64::MAX] {
            assert!(matches!(
                hash_code(&mut engine, bad),
                Err(Error::InvalidJavaString(_))
            ));
        }
        assert_eq!(engine.strings.hashes, before);
    }
}
