//! Environment.java 186–198 and 792–801. Model the first result of an
//! already filtered `StorageManager` query for the current package and user.
use super::{file, instances, Engine, Error, Value, FILE, OWNER, USER, USER_TYPE};
use droidvm_apk::dex::Method;

const NAME: &str = "getExternalStorageDirectory";
const NAMES: [&str; 4] = [
    NAME,
    "getDataDirectory",
    "getRootDirectory",
    "getDownloadCacheDirectory",
];
const DESC: &str = "()Ljava/io/File;";

impl Engine {
    /// Supply the primary path returned for this app by a writable-volume
    /// query. This does not mount a volume or grant filesystem permissions.
    pub fn configure_primary_storage(
        &mut self,
        package: &str,
        user: i32,
        path: &str,
    ) -> Result<(), Error> {
        if self.java_methods.primary_storage.is_some()
            || self.application_user_id() != Some(user)
            || package.contains('/')
            || self.java_methods.app_prefix.as_deref()
                != Some(&format!("{}/", package.replace('.', "/")))
            || !path.starts_with('/')
            || path.contains('\0')
            || path[1..]
                .split('/')
                .any(|part| matches!(part, "" | "." | ".."))
        {
            return Err(Error::DeviceProfile(
                "invalid or already bound primary storage response".into(),
            ));
        }
        self.java_methods.primary_storage = Some((user, path.to_owned()));
        Ok(())
    }
}

pub(in crate::java) fn definition(owner: &str) -> impl Iterator<Item = Method> + '_ {
    NAMES
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|name| Method {
            name: name.into(),
            descriptor: DESC.into(),
            access_flags: 9,
            code: None,
        })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !NAMES.contains(&name) || desc != DESC {
        return Ok(false);
    }
    let class = &e.java_methods.classes[OWNER];
    if class.source.is_some()
        || !matches!(
            class.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(super::super::shapes::Initializer::Environment)
        )
        || !class.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected Environment declaration".into(),
        ));
    }
    Ok(true)
}

// Android 16 Environment.java:243-245,373-375,1185-1187.
pub(in crate::java) fn directory(e: &mut Engine, name: &str) -> Result<u64, Error> {
    use crate::java::{classes, instances::Construction};
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    if e.java_methods.classes[OWNER].state != classes::State::Initialized {
        return Err(Error::JavaClassInitializationUnavailable(OWNER.into()));
    }
    let field = match name {
        "getDataDirectory" => "DIR_ANDROID_DATA",
        "getRootDirectory" => "DIR_ANDROID_ROOT",
        "getDownloadCacheDirectory" => "DIR_DOWNLOAD_CACHE",
        _ => {
            return Err(Error::InvalidJavaMethod(
                "unknown Environment directory getter".into(),
            ))
        }
    };
    let Some(Value::Reference(id)) = e.java_methods.classes[OWNER]
        .fields
        .get(&(field.into(), FILE.into()))
    else {
        return Err(Error::InvalidJavaObject(format!(
            "missing or invalid {field}"
        )));
    };
    if *id == 0
        || !e
            .java_instances
            .values
            .get(id)
            .is_some_and(|v| v.class == "java/io/File" && v.construction == Construction::Complete)
    {
        return Err(Error::InvalidJavaObject(format!(
            "null or unconstructed {field}"
        )));
    }
    file::path(e, *id)?;
    Ok(*id)
}

pub(in crate::java) fn external(e: &mut Engine) -> Result<u64, Error> {
    let fields = &e.java_methods.classes[OWNER].fields;
    if fields.get(&("sUserRequired".into(), "Z".into())) != Some(&Value::Boolean(false)) {
        return Err(Error::JavaLinkingUnavailable(
            "Environment user requirement needs Log.wtf".into(),
        ));
    }
    let Some(Value::Reference(id)) = fields.get(&("sCurrentUser".into(), USER_TYPE.into())) else {
        return Err(Error::InvalidJavaObject("missing current user".into()));
    };
    let user = e
        .java_instances
        .values
        .get(id)
        .filter(|v| v.class == USER)
        .and_then(|v| v.fields.get(&(USER.into(), "mUserId".into(), "I".into())));
    let (_, path) = e
        .java_methods
        .primary_storage
        .as_ref()
        .filter(|(uid, _)| user == Some(&Value::Int(*uid)))
        .ok_or_else(|| {
            Error::JavaLinkingUnavailable("missing current user's writable primary volume".into())
        })?;
    let path = path.clone();
    let input = e.new_string(&path)?;
    let id = instances::allocate(e, OWNER, FILE)?;
    file::initialize(e, id, input)?;
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::classes;

    #[test]
    fn primary_volume_is_explicit_scoped_and_does_not_mount_files() {
        let mut e = Engine::new().unwrap();
        e.configure_java_file_properties("/", None, None, None)
            .unwrap();
        e.configure_application_uid(1_010_000).unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert!(matches!(
            external(&mut e),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        let path = "/storage/emulated/10";
        let pkg = "org.example";
        assert!(e.configure_primary_storage(pkg, 10, path).is_err());
        e.java_methods.app_prefix = Some("org/example/".into());
        for (package, user, dir) in [
            (pkg, 0, path),
            ("org.other", 10, path),
            ("org/example", 10, path),
            (pkg, 10, "relative"),
            (pkg, 10, "/test/../other"),
            (pkg, 10, ""),
            (pkg, 10, "/test\0path"),
        ] {
            assert!(e.configure_primary_storage(package, user, dir).is_err());
        }
        e.configure_primary_storage(pkg, 10, path).unwrap();
        assert!(e.configure_primary_storage(pkg, 10, "/changed").is_err());
        let id = external(&mut e).unwrap();
        let name = file::path(&e, id).unwrap();
        assert_eq!(
            crate::strings::contents(&e, name).unwrap().as_ref(),
            path.encode_utf16().collect::<Vec<_>>()
        );
        assert!(
            matches!(file::access::check(&mut e,id,"exists"),Err(Error::UnsupportedImport(reason)) if reason.starts_with("access unmodeled guest path: "))
        );
        assert!(declared(&e, OWNER, NAME, DESC).unwrap());
        assert!(!declared(&e, OWNER, NAME, "()V").unwrap());
    }
}

#[cfg(test)]
mod directory_tests {
    use super::*;
    #[test]
    fn guest_snapshot_identity_and_invalid_fields() {
        for input in [None, Some(""), Some("/guest/internal-data")] {
            let mut e = Engine::new().unwrap();
            e.configure_java_file_properties("/", None, None, None)
                .unwrap();
            e.configure_application_uid(10000).unwrap();
            let cell = e.data_import("environ").unwrap();
            if let Some(input) = input {
                let bytes = format!("ANDROID_DATA={input}\0");
                let text = e.alloc_data(bytes.len() as u64, 8).unwrap();
                e.write(text, bytes.as_bytes()).unwrap();
                let table = e.alloc_data(16, 8).unwrap();
                e.write_u64(table, text).unwrap();
                e.write_u64(table + 8, 0).unwrap();
                e.write_u64(cell, table).unwrap();
            }
            let id = directory(&mut e, "getDataDirectory").unwrap();
            assert_eq!(directory(&mut e, "getDataDirectory").unwrap(), id);
            assert_eq!(
                e.java_methods.classes[OWNER].fields[&("DIR_ANDROID_DATA".into(), FILE.into())],
                Value::Reference(id)
            );
            let path = file::path(&e, id).unwrap();
            assert_eq!(
                crate::strings::contents(&e, path).unwrap().as_ref(),
                input.unwrap_or("/data").encode_utf16().collect::<Vec<_>>()
            );
            let abs = file::absolute(&mut e, id).unwrap();
            assert_eq!(
                crate::strings::contents(&e, abs).unwrap().as_ref(),
                if input == Some("") {
                    "/"
                } else {
                    input.unwrap_or("/data")
                }
                .encode_utf16()
                .collect::<Vec<_>>()
            );
            e.write_u64(cell, 0).unwrap();
            assert_eq!(directory(&mut e, "getDataDirectory").unwrap(), id);
            assert!(external(&mut e).is_err());
            for name in NAMES {
                assert!(declared(&e, OWNER, name, DESC).unwrap());
                assert!(!declared(&e, OWNER, name, "()V").unwrap());
            }
            assert!(!declared(
                &e,
                OWNER,
                "getDataDirectory",
                "(Ljava/lang/String;)Ljava/io/File;"
            )
            .unwrap());
            for value in [
                Value::Reference(0),
                Value::Int(1),
                Value::Reference(u64::MAX),
            ] {
                e.java_methods
                    .classes
                    .get_mut(OWNER)
                    .unwrap()
                    .fields
                    .insert(("DIR_ANDROID_DATA".into(), FILE.into()), value);
                assert!(directory(&mut e, "getDataDirectory").is_err());
            }
            e.java_methods
                .classes
                .get_mut(OWNER)
                .unwrap()
                .fields
                .remove(&("DIR_ANDROID_DATA".into(), FILE.into()));
            assert!(directory(&mut e, "getDataDirectory").is_err());
        }
        let mut e = Engine::new().unwrap();
        assert!(directory(&mut e, "getDataDirectory").is_err());
    }
}
