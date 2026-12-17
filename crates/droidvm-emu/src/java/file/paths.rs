//! Android 16 libcore `UnixFileSystem.java` methods `normalize`, `prefixLength` and `resolve`.
//! Work in Java char units so path operations preserve unpaired surrogates.
use crate::{strings, Engine, Error};

const SLASH: u16 = b'/' as u16;

fn buffer(len: usize) -> Result<Vec<u16>, Error> {
    if len > strings::MAX_UNITS {
        return Err(Error::InvalidJavaString(
            "file path exceeds string limit".into(),
        ));
    }
    let mut units = Vec::new();
    units
        .try_reserve_exact(len)
        .map_err(|_| Error::Allocation("file path allocation failed".into()))?;
    Ok(units)
}

pub(super) fn normalize(e: &mut Engine, input: u64) -> Result<(u64, i32), Error> {
    let original = strings::contents(e, input)?;
    let mut path = buffer(original.len())?;
    for &unit in original.iter() {
        if unit != SLASH || path.last() != Some(&SLASH) {
            path.push(unit);
        }
    }
    // Android tests the original length here. A run of two or more
    // slashes with no other characters therefore becomes the empty path.
    if original.len() > 1 && path.last() == Some(&SLASH) {
        path.pop();
    }
    let prefix = i32::from(path.first() == Some(&SLASH));
    let result = if path.len() == original.len() {
        input
    } else {
        strings::create(e, &path)?
    };
    Ok((result, prefix))
}

pub(super) fn absolute(e: &mut Engine, path: u64, user_dir: u64) -> Result<u64, Error> {
    let child = strings::contents(e, path)?;
    if child.first() == Some(&SLASH) {
        return Ok(path);
    }
    resolve(e, user_dir, path)
}

// UnixFileSystem.java:135–151. An initial slash in the child suppresses
// the separator but does not replace a non-root parent.
pub(super) fn resolve(e: &mut Engine, base: u64, path: u64) -> Result<u64, Error> {
    let child = strings::contents(e, path)?;
    let parent = strings::contents(e, base)?;
    if child.is_empty() || child.as_ref() == [SLASH] {
        return Ok(base);
    }
    let leading = child[0] == SLASH;
    if leading && parent.as_ref() == [SLASH] {
        return Ok(path);
    }
    let separator = !leading && parent.as_ref() != [SLASH];
    let mut joined = buffer(parent.len() + usize::from(separator) + child.len())?;
    joined.extend_from_slice(&parent);
    if separator {
        joined.push(SLASH);
    }
    joined.extend_from_slice(&child);
    strings::create(e, &joined)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalization_preserves_identity_unless_slashes_are_removed() {
        let mut e = Engine::new().unwrap();
        for (source, expected, prefix) in [
            ("", "", 0),
            ("/", "/", 1),
            ("//", "", 0),
            ("////", "", 0),
            ("a", "a", 0),
            ("a/", "a", 0),
            ("//a///b//", "/a/b", 1),
            ("/a/./../b", "/a/./../b", 1),
            ("a//./../b/", "a/./../b", 0),
        ] {
            let input = e.new_string(source).unwrap();
            let (path, length) = normalize(&mut e, input).unwrap();
            assert_eq!(path == input, source == expected);
            assert_eq!(length, prefix);
            assert_eq!(
                strings::contents(&e, path).unwrap().as_ref(),
                expected.encode_utf16().collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn absolute_reuses_absolute_and_empty_path_results_and_joins_relative_paths() {
        let mut e = Engine::new().unwrap();
        let empty = e.new_string("").unwrap();
        let root = e.new_string("/").unwrap();
        let full = e.new_string("/a/..").unwrap();
        let relative = e.new_string("./a/../b").unwrap();
        for (directory, expected) in [("/", "/./a/../b"), ("/dir", "/dir/./a/../b")] {
            let parent = e.new_string(directory).unwrap();
            assert_eq!(absolute(&mut e, empty, parent).unwrap(), parent);
            assert_eq!(absolute(&mut e, root, parent).unwrap(), root);
            assert_eq!(absolute(&mut e, full, parent).unwrap(), full);
            let joined = absolute(&mut e, relative, parent).unwrap();
            assert_ne!(absolute(&mut e, relative, parent).unwrap(), joined);
            assert_eq!(
                strings::contents(&e, joined).unwrap().as_ref(),
                expected.encode_utf16().collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn path_operations_preserve_unpaired_surrogates_and_embedded_nul() {
        let mut e = Engine::new().unwrap();
        let input = strings::create(&mut e, &[0xd800, SLASH, SLASH, 0, 0xdc00, SLASH]).unwrap();
        let (path, prefix) = normalize(&mut e, input).unwrap();
        assert_eq!(prefix, 0);
        assert_eq!(
            &*strings::contents(&e, path).unwrap(),
            &[0xd800, SLASH, 0, 0xdc00]
        );
        let parent = strings::create(&mut e, &[SLASH, 0xdc01]).unwrap();
        let joined = absolute(&mut e, path, parent).unwrap();
        assert_eq!(
            &*strings::contents(&e, joined).unwrap(),
            &[SLASH, 0xdc01, SLASH, 0xd800, SLASH, 0, 0xdc00]
        );
    }
}
