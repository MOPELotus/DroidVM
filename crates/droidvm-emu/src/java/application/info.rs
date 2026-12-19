//! Primary, single-APK metadata for an internal install in the default process.
use crate::java::{
    bootstrap,
    fields::{self, Operand},
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const INFO: &str = "android/content/pm/ApplicationInfo";
const ITEM: &str = "android/content/pm/PackageItemInfo";

fn set(e: &mut Engine, id: u64, owner: &str, name: &str, value: Operand) -> Result<(), Error> {
    let (descriptor, kind) = match value {
        Operand::Word(_) => ("I", 0),
        Operand::Wide(_) => ("J", 1),
        Operand::Reference(_) if name == "nonLocalizedLabel" => ("Ljava/lang/CharSequence;", 2),
        Operand::Reference(_) => ("Ljava/lang/String;", 2),
    };
    let field = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    fields::write_instance(e, INFO, "initForUser", &field, kind, id, value)
}

// Android 16 ParsingPackageUtils.java:2010–2015,2051–2095.
fn install_metadata(
    e: &mut Engine,
    id: u64,
    metadata: &droidvm_apk::resources::ApplicationMetadata,
) -> Result<(), Error> {
    set(
        e,
        id,
        ITEM,
        "labelRes",
        Operand::Word(metadata.resources.label),
    )?;
    if let Some(text) = &metadata.non_localized_label {
        let label = e.new_string(text)?;
        set(e, id, ITEM, "nonLocalizedLabel", Operand::Reference(label))?;
    }
    set(
        e,
        id,
        INFO,
        "fullBackupContent",
        Operand::Word(metadata.full_backup_content as u32),
    )
}

impl Engine {
    /// Supply the guest's `config_useRoundIcon` overlay value once.
    /// Android 16 ParsingPackageUtils.java:3363–3393.
    pub fn configure_use_round_icon(&mut self, enabled: bool) -> Result<(), Error> {
        if self.java_methods.use_round_icon.is_some() {
            return Err(Error::DeviceProfile(
                "round icon policy already configured".into(),
            ));
        }
        self.java_methods.use_round_icon = Some(enabled);
        Ok(())
    }

    // Android 16 PackageImpl.java:2660–2663. Only PackageItemInfo.icon
    // uses the policy. ApplicationInfo keeps both original resource IDs.
    pub(super) fn application_icon(&self, icon: u32, round_icon: u32) -> Result<u32, Error> {
        if round_icon == 0 || round_icon == icon {
            return Ok(icon);
        }
        match self.java_methods.use_round_icon {
            Some(true) => Ok(round_icon),
            Some(false) => Ok(icon),
            None => Err(Error::DeviceProfile(
                "round icon selection policy unavailable".into(),
            )),
        }
    }

    /// Construct a detached `ApplicationInfo` with identity, version and internal
    /// paths. Other package-manager state (including permissions
    /// and unrelated flags) remains unpopulated. Never publish it as a package.
    pub fn new_primary_application_info(&mut self, loader: u64) -> Result<u64, Error> {
        let source = self.installed_apk_paths(loader)?.0.to_owned();
        let library = self.primary_arm64_directory(loader)?.map(str::to_owned);
        let abi = library.as_ref().map(|_| "arm64-v8a".to_owned());
        let uid = self
            .application_uid
            .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?;
        let (prefix, entry) = self.application_entry()?;
        let package = prefix
            .strip_suffix('/')
            .ok_or_else(|| Error::DeviceProfile("invalid application prefix".into()))?
            .replace('/', ".");
        // An explicit package name and an empty declaration both select
        // the same default process as an omitted android:process.
        if entry
            .process
            .as_deref()
            .is_some_and(|p| !p.is_empty() && p != package)
        {
            return Err(Error::DeviceProfile(
                "non-default application process unsupported".into(),
            ));
        }
        let component = |name: Option<String>| {
            name.map(|s| super::manifest_name(prefix, Some(&s)).map(|n| n.replace('/', ".")))
                .transpose()
        };
        let class = component(entry.name)?;
        let factory = component(entry.app_component_factory)?;
        let archive = self
            .java_methods
            .archive
            .as_ref()
            .ok_or_else(|| Error::DeviceProfile("missing APK snapshot".into()))?;
        let version = archive.application_version()?;
        let (metadata, _) =
            archive.application_metadata(&package, self.installed_framework_table(loader)?)?;
        let resources = metadata.resources;
        let icon = self.application_icon(resources.icon, resources.round_icon)?;
        let paths = self.installed_internal_directories(loader)?;
        let id = bootstrap::new_default(self, INFO, "Landroid/content/pm/ApplicationInfo;")?;
        let package = self.new_string(&package)?;
        let source = self.new_string(&source)?;
        install_metadata(self, id, &metadata)?;
        set(self, id, ITEM, "icon", Operand::Word(icon))?;
        set(self, id, ITEM, "packageName", Operand::Reference(package))?;
        for (name, value) in [
            ("processName", package),
            ("sourceDir", source),
            ("publicSourceDir", source),
            ("dataDir", paths.data),
            ("deviceProtectedDataDir", paths.device_protected),
            ("credentialProtectedDataDir", paths.credential_protected),
        ] {
            set(self, id, INFO, name, Operand::Reference(value))?;
        }
        for (name, value) in [
            ("nativeLibraryDir", library),
            ("primaryCpuAbi", abi),
            ("className", class),
            ("appComponentFactory", factory),
            ("compileSdkVersionCodename", version.compile_codename),
        ] {
            if let Some(value) = value {
                let string = self.new_string(&value)?;
                set(self, id, INFO, name, Operand::Reference(string))?;
            }
        }
        for (name, value) in [
            ("theme", resources.theme),
            ("iconRes", resources.icon),
            ("roundIconRes", resources.round_icon),
            ("networkSecurityConfigRes", resources.network_security),
            ("uid", uid),
            ("minSdkVersion", version.min_sdk),
            ("targetSdkVersion", version.target_sdk),
            ("compileSdkVersion", version.compile_sdk.unwrap_or_default()),
            ("versionCode", version.long_version_code as u32),
        ] {
            set(self, id, INFO, name, Operand::Word(value))?;
        }
        if paths.data == paths.device_protected {
            set(self, id, INFO, "privateFlags", Operand::Word(1 << 5))?;
        }
        set(
            self,
            id,
            INFO,
            "longVersionCode",
            Operand::Wide(version.long_version_code),
        )?;
        Ok(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_label_uses_char_sequence_and_preserves_whitespace_before_copy() {
        use crate::java::values::Value;
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        let id =
            bootstrap::new_default(&mut e, INFO, "Landroid/content/pm/ApplicationInfo;").unwrap();
        let metadata = droidvm_apk::resources::ApplicationMetadata {
            resources: droidvm_apk::resources::ApplicationResources::default(),
            non_localized_label: Some(" hello ".into()),
            full_backup_content: -1,
        };
        install_metadata(&mut e, id, &metadata).unwrap();
        let copy = e.copy_application_info(id).unwrap();
        for (obj, expected) in [(id, " hello "), (copy, "hello")] {
            let fields = &e.java_instances.values[&obj].fields;
            assert_eq!(
                fields[&(ITEM.into(), "labelRes".into(), "I".into())],
                Value::Int(0)
            );
            assert_eq!(
                fields[&(INFO.into(), "fullBackupContent".into(), "I".into())],
                Value::Int(-1)
            );
            let Value::Reference(text) = fields[&(
                ITEM.into(),
                "nonLocalizedLabel".into(),
                "Ljava/lang/CharSequence;".into(),
            )] else {
                panic!("expected label")
            };
            assert_eq!(
                crate::strings::contents(&e, text).unwrap().as_ref(),
                expected.encode_utf16().collect::<Vec<_>>()
            );
        }
    }

    #[test]
    fn round_icon_policy_is_required_only_if_it_changes_the_result() {
        const ICON: u32 = 0x7f08_0001;
        const ROUND: u32 = 0x7f08_0002;
        for enabled in [false, true] {
            let mut e = Engine::new().unwrap();
            for (regular, round) in [(0, 0), (ICON, 0), (ICON, ICON)] {
                assert_eq!(e.application_icon(regular, round).unwrap(), regular);
            }
            for regular in [0, ICON] {
                assert!(matches!(
                    e.application_icon(regular, ROUND),
                    Err(Error::DeviceProfile(_))
                ));
            }
            e.configure_use_round_icon(enabled).unwrap();
            assert!(e.configure_use_round_icon(!enabled).is_err());
            assert_eq!(e.application_icon(ICON, 0).unwrap(), ICON);
            for regular in [0, ICON] {
                assert_eq!(
                    e.application_icon(regular, ROUND).unwrap(),
                    if enabled { ROUND } else { regular }
                );
            }
        }
    }
}
