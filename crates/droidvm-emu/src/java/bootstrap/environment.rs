//! Android 16 Environment.java lines 100–114, 160–183, 818–980 and 1545–1554.
use crate::guest_env;
mod storage;
use crate::java::{
    arrays, constructors,
    fields::{self, Operand},
    file, instances,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
pub(in crate::java) use storage::{declared, definition, directory, external};

const OWNER: &str = "android/os/Environment";
const USER: &str = "android/os/Environment$UserEnvironment";
const USER_TYPE: &str = "Landroid/os/Environment$UserEnvironment;";
const FILE: &str = "Ljava/io/File;";
const STRING: &str = "Ljava/lang/String;";
const ARRAY: &str = "[Ljava/lang/String;";

fn publish(e: &mut Engine, name: &str, ty: &str, id: u64) -> Result<(), Error> {
    let field = MemberReference {
        owner: format!("L{OWNER};"),
        name: name.into(),
        descriptor: ty.into(),
    };
    fields::write(e, OWNER, "<clinit>", &field, 2, Operand::Reference(id))
}

fn directories(e: &mut Engine) -> Result<(), Error> {
    for (key, default) in [
        ("ANDROID_ROOT", "/system"),
        ("ANDROID_DATA", "/data"),
        ("ANDROID_EXPAND", "/mnt/expand"),
        ("ANDROID_STORAGE", "/storage"),
        ("DOWNLOAD_CACHE", "/cache"),
        ("METADATA", "/metadata"),
        ("OEM_ROOT", "/oem"),
        ("ODM_ROOT", "/odm"),
        ("VENDOR_ROOT", "/vendor"),
        ("PRODUCT_ROOT", "/product"),
        ("SYSTEM_EXT_ROOT", "/system_ext"),
        ("APEX_ROOT", "/apex"),
    ] {
        let variable = if key == "METADATA" {
            None
        } else {
            guest_env::lookup(e, key)?
        };
        let path = match variable {
            Some(text) => e.new_string(&text)?,
            None => e.intern_utf16_string(&default.encode_utf16().collect::<Vec<_>>())?,
        };
        if key == "ANDROID_DATA" {
            publish(e, "DIR_ANDROID_DATA_PATH", STRING, path)?;
        }
        let id = instances::allocate(e, OWNER, FILE)?;
        file::initialize(e, id, path)?;
        publish(e, &format!("DIR_{key}"), FILE, id)?;
    }
    Ok(())
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    directories(e)?;
    let user = e.application_user_id().ok_or_else(|| {
        Error::JavaClassInitializationUnavailable(
            "android/os/Environment requires an application UID".into(),
        )
    })?;
    let current = instances::allocate(e, OWNER, USER_TYPE)?;
    constructors::bootstrap(e, current, USER, &[("mUserId", "I", Value::Int(user))])?;
    publish(e, "sCurrentUser", USER_TYPE, current)?;
    let mut standard = Vec::new();
    for (key, text) in [
        ("MUSIC", "Music"),
        ("PODCASTS", "Podcasts"),
        ("RINGTONES", "Ringtones"),
        ("ALARMS", "Alarms"),
        ("NOTIFICATIONS", "Notifications"),
        ("PICTURES", "Pictures"),
        ("MOVIES", "Movies"),
        ("DOWNLOADS", "Download"),
        ("DCIM", "DCIM"),
        ("DOCUMENTS", "Documents"),
        ("SCREENSHOTS", "Screenshots"),
        ("AUDIOBOOKS", "Audiobooks"),
        ("RECORDINGS", "Recordings"),
    ] {
        let id = e.intern_utf16_string(&text.encode_utf16().collect::<Vec<_>>())?;
        publish(e, &format!("DIRECTORY_{key}"), STRING, id)?;
        if key != "SCREENSHOTS" {
            standard.push(id);
        }
    }
    let array = arrays::allocate(e, OWNER, ARRAY, 12)?;
    for (i, id) in (0..).zip(standard) {
        arrays::put_reference(e, array, i, id)?;
    }
    publish(e, "STANDARD_DIRECTORIES", ARRAY, array)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::classes;
    fn reference(e: &Engine, name: &str, ty: &str) -> u64 {
        let Value::Reference(id) = e.java_methods.classes[OWNER].fields[&(name.into(), ty.into())]
        else {
            panic!()
        };
        id
    }
    #[test]
    fn no_current_user_without_an_installation_uid() {
        let mut e = Engine::new().unwrap();
        e.configure_java_file_properties("/", None, None, None)
            .unwrap();
        assert!(
            matches!(classes::initialize_engine(&mut e,OWNER,1),Err(Error::JavaClassInitializationUnavailable(name)) if name.contains("UID"))
        );
        assert_eq!(reference(&e, "sCurrentUser", USER_TYPE), 0);
    }

    #[test]
    fn directories_and_user_are_bound_once() {
        let mut e = Engine::new().unwrap();
        e.configure_java_file_properties("/", None, None, None)
            .unwrap();
        e.configure_application_uid(1_010_000).unwrap();
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        let user = reference(&e, "sCurrentUser", USER_TYPE);
        assert_eq!(
            e.java_instances.values[&user].fields[&(USER.into(), "mUserId".into(), "I".into())],
            Value::Int(10)
        );
        let data = reference(&e, "DIR_ANDROID_DATA", FILE);
        let path = file::absolute(&mut e, data).unwrap();
        assert_eq!(
            crate::strings::contents(&e, path).unwrap().as_ref(),
            "/data".encode_utf16().collect::<Vec<_>>()
        );
        let array = reference(&e, "STANDARD_DIRECTORIES", ARRAY);
        for (i, key) in [
            (0, "MUSIC"),
            (7, "DOWNLOADS"),
            (10, "AUDIOBOOKS"),
            (11, "RECORDINGS"),
        ] {
            assert_eq!(
                arrays::get_reference(&e, array, i).unwrap(),
                reference(&e, &format!("DIRECTORY_{key}"), STRING)
            );
        }
        classes::initialize_engine(&mut e, OWNER, 1).unwrap();
        assert_eq!(reference(&e, "sCurrentUser", USER_TYPE), user);
    }
}
