//! Android 16 ApplicationInfo.initForUser and Environment.java:559–616.
//! Only a normal application on the internal volume is in scope.
use crate::java::{classes, file, instances, values::Value};
use crate::{strings, Engine, Error};

const ENV: &str = "android/os/Environment";
const FILE: &str = "Ljava/io/File;";

/// Managed String references in one VM. The default directory aliases one
/// of the protected paths. This does not create or mount any directories.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplicationDirectories {
    pub device_protected: u64,
    pub credential_protected: u64,
    pub data: u64,
}

fn child(e: &mut Engine, parent: u64, component: &str) -> Result<u64, Error> {
    let name = e.new_string(component)?;
    let id = instances::allocate(e, ENV, FILE)?;
    file::initialize_child(e, id, parent, name)?;
    Ok(id)
}

fn directories(
    e: &mut Engine,
    package: &str,
    device_default: bool,
) -> Result<ApplicationDirectories, Error> {
    if package == "android"
        || package.contains(['/', '\0'])
        || package.split('.').any(str::is_empty)
    {
        return Err(Error::DeviceProfile(
            "expected a regular application package".into(),
        ));
    }
    let user = e
        .application_user_id()
        .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?
        .to_string();
    classes::initialize_engine(e, ENV, e.current_tid)?;
    let Value::Reference(root) =
        e.java_methods.classes[ENV].fields[&("DIR_ANDROID_DATA".into(), FILE.into())]
    else {
        return Err(Error::InvalidJavaObject(
            "missing internal data root".into(),
        ));
    };
    if root == 0 {
        return Err(Error::InvalidJavaObject("null internal data root".into()));
    }
    let resolve = |e: &mut Engine, base: &str| {
        let parent = child(e, root, base)?;
        let home = child(e, parent, &user)?;
        let app = child(e, home, package)?;
        file::absolute(e, app)
    };
    let device_protected = resolve(e, "user_de")?;
    let credential_protected = resolve(e, "user")?;
    Ok(ApplicationDirectories {
        device_protected,
        credential_protected,
        data: if device_default {
            device_protected
        } else {
            credential_protected
        },
    })
}

impl Engine {
    /// Derive primary internal-storage paths from the verified APK and
    /// guest UID. Reject mismatches with the loader's process data directory.
    pub fn installed_internal_directories(
        &mut self,
        loader: u64,
    ) -> Result<ApplicationDirectories, Error> {
        let expected = self.installed_apk_paths(loader)?.1.to_owned();
        let package = self
            .java_methods
            .app_prefix
            .as_deref()
            .and_then(|s| s.strip_suffix('/'))
            .ok_or_else(|| Error::DeviceProfile("missing application package".into()))?
            .replace('/', ".");
        let device_default = self
            .java_methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?
            .default_device_storage()?
            .unwrap_or(false);
        let paths = directories(self, &package, device_default)?;
        if !strings::contents(self, paths.data)?
            .iter()
            .copied()
            .eq(expected.encode_utf16())
        {
            return Err(Error::DeviceProfile(
                "loader and internal application data directories differ".into(),
            ));
        }
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn internal_paths_use_the_bound_user_and_select_the_same_string_reference() {
        for (uid, user) in [(10_001, 0), (1_010_001, 10)] {
            let mut e = Engine::new().unwrap();
            e.configure_java_file_properties("/", None, None, None)
                .unwrap();
            e.configure_application_uid(uid).unwrap();
            for device_default in [true, false] {
                let paths = directories(&mut e, "example.app", device_default).unwrap();
                assert_ne!(paths.credential_protected, paths.device_protected);
                assert_eq!(
                    paths.data,
                    if device_default {
                        paths.device_protected
                    } else {
                        paths.credential_protected
                    }
                );
                for (id, base) in [
                    (paths.device_protected, "user_de"),
                    (paths.credential_protected, "user"),
                ] {
                    let expected = format!("/data/{base}/{user}/example.app");
                    assert!(strings::contents(&e, id)
                        .unwrap()
                        .iter()
                        .copied()
                        .eq(expected.encode_utf16()));
                }
            }
        }
    }

    #[test]
    fn missing_user_and_invalid_packages_fail_before_environment_initialization() {
        let mut e = Engine::new().unwrap();
        assert!(directories(&mut e, "example.app", false).is_err());
        e.configure_application_uid(10_001).unwrap();
        for name in ["", "android", "a/../b", "a..b", ".a", "a.", "a\0b"] {
            assert!(directories(&mut e, name, false).is_err());
        }
        assert_eq!(
            e.java_methods.classes[ENV].state,
            classes::State::Uninitialized
        );
    }
}
