//! Android 16 ContextImpl.java:3566–3583 and Context.java:7532–7540.
use super::{member, reference, APP, FILE, INFO, PKG, STRING};
use crate::java::fields::{self, Operand};
use crate::java::file;
use crate::{strings, Engine, Error};

const DEVICE: u32 = 0x08;
const CREDENTIAL: u32 = 0x10;

// Objects.equals followed by File.equals and UnixFileSystem.compare.
// File constructors normalize separators. No canonicalization or disk I/O.
fn same_path(e: &Engine, a: u64, b: u64) -> Result<bool, Error> {
    if a == b {
        return Ok(true);
    }
    if a == 0 || b == 0 {
        return Ok(false);
    }
    Ok(strings::contents(e, file::path(e, a)?)? == strings::contents(e, file::path(e, b)?)?)
}

/// Managed input references for the default, non-container application
/// context. No process registration, service cache or attached resources.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ApplicationContextInputs {
    pub package: u64,
    pub params: u64,
    pub user: u64,
    pub storage_flags: u32,
    pub resources_manager: u64,
    pub base_package_name: u64,
    pub op_package_name: u64,
    pub attribution_source: u64,
}

impl Engine {
    /// Android 16 ContextImpl.java:3481–3494,3566–3632. Pass a null
    /// reference (0) to inherit the application package for app operations.
    pub fn application_context_inputs(
        &mut self,
        package: u64,
        override_name: u64,
    ) -> Result<ApplicationContextInputs, Error> {
        if override_name != 0 {
            strings::contents(self, override_name)?;
        }
        let params = self.empty_context_params()?;
        let storage_flags = self.context_storage_flags(package, 0)?;
        let user = self.application_user_handle()?;
        let resources_manager = self.resources_manager()?;
        let base_package_name = reference(self, package, PKG, "mPackageName", STRING)?;
        if base_package_name == 0 {
            return Err(Error::InvalidJavaObject(
                "missing application package name".into(),
            ));
        }
        let info = reference(self, package, PKG, "mApplicationInfo", APP)?;
        let Operand::Word(uid) =
            fields::read_instance(self, PKG, &member(INFO, "uid", "I"), 0, info)?
        else {
            return Err(Error::InvalidJavaField("uid".into()));
        };
        if uid == 1000 && self.application_uid != Some(uid) {
            return Err(Error::JavaLinkingUnavailable(
                "ActivityThread.currentPackageName".into(),
            ));
        }
        let op_package_name = if override_name == 0 {
            base_package_name
        } else {
            override_name
        };
        let attribution_source = self.new_default_attribution_source(op_package_name)?;
        Ok(ApplicationContextInputs {
            package,
            params,
            user,
            storage_flags,
            resources_manager,
            base_package_name,
            op_package_name,
            attribution_source,
        })
    }

    /// Select the storage flags for a context using a loaded package.
    /// Explicit choices are preserved, including unrelated context bits.
    pub fn context_storage_flags(&mut self, package: u64, flags: u32) -> Result<u32, Error> {
        if flags & (DEVICE | CREDENTIAL) != 0 {
            return Ok(flags);
        }
        let data = reference(self, package, PKG, "mDataDirFile", FILE)?;
        for (key, bit) in [
            ("mCredentialProtectedDataDirFile", CREDENTIAL),
            ("mDeviceProtectedDataDirFile", DEVICE),
        ] {
            let other = reference(self, package, PKG, key, FILE)?;
            if same_path(self, data, other)? {
                return Ok(flags | bit);
            }
        }
        Ok(flags)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{constructors::assign, values::Value};
    #[test]
    fn default_context_preserves_package_identity_and_requires_system_process_evidence() {
        let (mut e, pkg, info) = super::super::tests::fixture();
        assert!(e.application_context_inputs(pkg, 0).is_err());
        let base = e.new_string("example.app").unwrap();
        assign(
            &mut e,
            info,
            "android/content/pm/PackageItemInfo",
            "packageName",
            STRING,
            Value::Reference(base),
        )
        .unwrap();
        assign(&mut e, info, INFO, "uid", "I", Value::Int(10000)).unwrap();
        let pkg = e.new_detached_code_package(info).unwrap();
        let initial = e.application_context_inputs(pkg, 0).unwrap();
        let second = e.application_context_inputs(pkg, 0).unwrap();
        assert_ne!(initial.attribution_source, second.attribution_source);
        assert_eq!(
            second,
            ApplicationContextInputs {
                attribution_source: second.attribution_source,
                ..initial
            }
        );
        assert_eq!(
            (initial.base_package_name, initial.op_package_name),
            (base, base)
        );
        let other = e.new_string("example.operations").unwrap();
        let overridden = e.application_context_inputs(pkg, other).unwrap();
        assert_eq!(
            overridden,
            ApplicationContextInputs {
                attribution_source: overridden.attribution_source,
                op_package_name: other,
                ..initial
            }
        );
        for inputs in [initial, overridden] {
            let source = inputs.attribution_source;
            let Value::Reference(state) = e.java_instances.values[&source].fields[&(
                "android/content/AttributionSource".into(),
                "mAttributionSourceState".into(),
                "Landroid/content/AttributionSourceState;".into(),
            )] else {
                panic!()
            };
            assert_eq!(
                reference(
                    &mut e,
                    state,
                    "android/content/AttributionSourceState",
                    "packageName",
                    STRING
                )
                .unwrap(),
                inputs.op_package_name
            );
        }
        assert!(e.application_context_inputs(pkg, info).is_err());
        assign(&mut e, info, INFO, "uid", "I", Value::Int(1000)).unwrap();
        assert!(
            matches!(e.application_context_inputs(pkg,other),Err(Error::JavaLinkingUnavailable(reason)) if reason=="ActivityThread.currentPackageName")
        );
    }

    #[test]
    fn storage_selection_uses_normalized_file_paths_and_credential_precedence() {
        let (mut e, pkg, info) = super::super::tests::fixture();
        assert_eq!(e.context_storage_flags(pkg, 0).unwrap(), CREDENTIAL);
        for (path, ce, de, expected) in [
            ("/data//x/", "/data/x", "/data/y", CREDENTIAL),
            ("/data/a", "/data/x", "/data/a/", DEVICE),
            ("/data/x", "/data/x", "/data/x", CREDENTIAL),
            ("/data/a", "/data/A", "/data/./a", 0),
        ] {
            for (key, text) in [
                ("dataDir", path),
                ("credentialProtectedDataDir", ce),
                ("deviceProtectedDataDir", de),
            ] {
                let value = e.new_string(text).unwrap();
                assign(
                    &mut e,
                    info,
                    super::super::INFO,
                    key,
                    super::super::STRING,
                    Value::Reference(value),
                )
                .unwrap();
            }
            assert!(e.set_primary_package_info(pkg, info).unwrap());
            assert_eq!(e.context_storage_flags(pkg, 1).unwrap(), expected | 1);
            for explicit in [DEVICE, CREDENTIAL, DEVICE | CREDENTIAL] {
                assert_eq!(
                    e.context_storage_flags(pkg, explicit | 1).unwrap(),
                    explicit | 1
                );
            }
        }
    }
}
