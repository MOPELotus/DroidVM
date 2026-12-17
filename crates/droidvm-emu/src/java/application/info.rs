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
        Operand::Reference(_) => ("Ljava/lang/String;", 2),
    };
    let field = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    fields::write_instance(e, INFO, "initForUser", &field, kind, id, value)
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
    fn application_icon(&self, icon: u32, round_icon: u32) -> Result<u32, Error> {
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
        if entry.process.is_some() {
            return Err(Error::DeviceProfile(
                "explicit application process unsupported".into(),
            ));
        }
        let package = prefix
            .strip_suffix('/')
            .ok_or_else(|| Error::DeviceProfile("invalid application prefix".into()))?
            .replace('/', ".");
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
        let (resources, _) = archive.application_metadata(&package)?;
        let icon = self.application_icon(resources.icon, resources.round_icon)?;
        let paths = self.installed_internal_directories(loader)?;
        let id = bootstrap::new_default(self, INFO, "Landroid/content/pm/ApplicationInfo;")?;
        let package = self.new_string(&package)?;
        let source = self.new_string(&source)?;
        set(self, id, ITEM, "labelRes", Operand::Word(resources.label))?;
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
