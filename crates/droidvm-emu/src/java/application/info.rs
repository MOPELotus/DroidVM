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
        let (resources, _) = archive.application_resources(&package)?;
        if resources.round_icon != 0 && resources.round_icon != resources.icon {
            return Err(Error::DeviceProfile(
                "round icon selection policy unavailable".into(),
            ));
        }
        let paths = self.installed_internal_directories(loader)?;
        let id = bootstrap::new_default(self, INFO, "Landroid/content/pm/ApplicationInfo;")?;
        let package = self.new_string(&package)?;
        let source = self.new_string(&source)?;
        set(self, id, ITEM, "labelRes", Operand::Word(resources.label))?;
        set(self, id, ITEM, "icon", Operand::Word(resources.icon))?;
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
