//! Android 16 File.java:196,770,796,819,1739 and UnixFileSystem.java:312.
//! Android System.getSecurityManager always returns null (System.java:279).
use super::{invalid, path, Value, FILE};
use crate::{java::classes, strings, Engine, Error};

const STATUS: &str = "java/io/File$PathStatus";
const TYPE: &str = "Ljava/io/File$PathStatus;";

fn constant(e: &Engine, name: &str) -> Result<u64, Error> {
    let Some(Value::Reference(id)) = e.java_methods.classes[STATUS]
        .fields
        .get(&(name.into(), TYPE.into()))
    else {
        return Err(invalid("missing PathStatus constant"));
    };
    if *id == 0 {
        return Err(invalid("uninitialized PathStatus"));
    }
    Ok(*id)
}

pub(in crate::java) fn is_invalid(e: &mut Engine, id: u64, units: &[u16]) -> Result<bool, Error> {
    let key = (FILE.into(), "status".into(), TYPE.into());
    let Some(&Value::Reference(cached)) = e.java_instances.values[&id].fields.get(&key) else {
        return Err(invalid("missing File.status"));
    };
    classes::initialize_engine(e, STATUS, e.current_tid)?;
    let bad = constant(e, "INVALID")?;
    let good = constant(e, "CHECKED")?;
    if cached != 0 {
        if cached != good && cached != bad {
            return Err(invalid("invalid cached PathStatus"));
        }
        return Ok(cached == bad);
    }
    let nul = units.contains(&0);
    e.java_instances
        .values
        .get_mut(&id)
        .unwrap()
        .fields
        .insert(key, Value::Reference(if nul { bad } else { good }));
    Ok(nul)
}

pub(in crate::java) fn check(e: &mut Engine, id: u64, method: &str) -> Result<bool, Error> {
    let units = strings::contents(e, path(e, id)?)?;
    if is_invalid(e, id, &units)? {
        return Ok(false);
    }
    // Libcore.os.access uses getPath(), not the Java user.dir snapshot.
    let bytes = strings::encode_art_utf8(&units);
    // File.java:851–860,884–892 and UnixFileSystem.java:299–308.
    // Under the default lax BlockGuard policies only the requested stat bit
    // matters. Hidden names do not change either type bit.
    if matches!(method, "isDirectory" | "isFile") {
        use crate::files::PathKind;
        let expected = if method == "isDirectory" {
            PathKind::Directory
        } else {
            PathKind::Regular
        };
        return Ok(crate::files::path_kind(e, &bytes)? == Ok(expected));
    }
    let mode = match method {
        "exists" => 0,
        "canRead" => 4,
        "canWrite" => 2,
        "canExecute" => 1,
        _ => return Err(invalid("unknown File access method")),
    };
    Ok(crate::files::access_path(e, &bytes, mode)?.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::instances;

    fn file(e: &mut Engine, text: &str) -> u64 {
        let id = instances::allocate(e, FILE, "Ljava/io/File;").unwrap();
        let input = e.new_string(text).unwrap();
        super::super::initialize(e, id, input).unwrap();
        id
    }
    #[test]
    fn invalidity_is_cached_but_access_is_rechecked_after_mount() {
        let mut e = Engine::new().unwrap();
        e.configure_java_file_properties("/guest", None, None, None)
            .unwrap();
        let id = file(&mut e, "/guest//🌿");
        let key = (FILE.into(), "status".into(), TYPE.into());
        assert_eq!(
            e.java_instances.values[&id].fields[&key],
            Value::Reference(0)
        );
        assert!(matches!(
            check(&mut e, id, "exists"),
            Err(Error::UnsupportedImport(_))
        ));
        let checked = constant(&e, "CHECKED").unwrap();
        assert_eq!(
            e.java_instances.values[&id].fields[&key],
            Value::Reference(checked)
        );
        e.mount_read_only(
            b"/guest",
            [("🌿".as_bytes().to_vec(), std::sync::Arc::from([]))],
        )
        .unwrap();
        assert!(check(&mut e, id, "exists").unwrap());
        let relative = file(&mut e, "🌿");
        assert!(matches!(
            check(&mut e, relative, "exists"),
            Err(Error::UnsupportedImport(_))
        ));
        let nul = file(&mut e, "/unknown/\0x");
        assert!(!check(&mut e, nul, "exists").unwrap());
        assert_eq!(
            e.java_instances.values[&nul].fields[&key],
            Value::Reference(constant(&e, "INVALID").unwrap())
        );
        assert!(!check(&mut e, nul, "canRead").unwrap());
    }
}
