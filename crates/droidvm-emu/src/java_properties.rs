//! Android 16 System.java:1050–1186,1799–1807. Plan the ordered mutations
//! before constructing guest Properties objects. This does not initialize System.
use crate::Error;
use serde::Deserialize;
use std::{collections::HashMap, sync::OnceLock};

#[derive(Deserialize)]
struct Source {
    name: String,
    keys: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct Profile {
    schema: u32,
    property_sources: Vec<Source>,
    static_properties: Vec<(String, Option<String>)>,
}

fn profile() -> &'static Profile {
    static PROFILE: OnceLock<Profile> = OnceLock::new();
    PROFILE.get_or_init(|| {
        let p: Profile = serde_json::from_str(include_str!(
            "../../../profiles/android-36/system-properties.json"
        ))
        .expect("Android 16 property declarations");
        assert_eq!(p.schema, 1);
        assert_eq!(p.property_sources[0].name, "dynamic");
        assert_eq!(p.property_sources[1].name, "specialProperties");
        p
    })
}

/// Device-specific Java startup inputs read by Android 16 `System.java`.
///
/// AOSP supplies the ordering and the hardcoded static properties, but not
/// these values: they come from the guest process, its ART runtime options and
/// its native property block. Every field is explicit so a caller cannot
/// inherit host environment variables or a guessed default.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JavaStartupInputs {
    /// `VMRuntime.getClassPath()` entries, in order. An empty class path
    /// becomes a single dot, as `dalvik_system_VMRuntime.cc` lines 200-220 do.
    pub boot_class_path: Vec<String>,
    /// `VMRuntime.getClassPath()` application part.
    pub class_path: Vec<String>,
    /// `ANDROID_ART_ROOT`, falling back to `/apex/com.android.art`.
    pub art_root: Option<String>,
    /// `VMRuntime.getVmVersion()`.
    pub vm_version: String,
    /// The guest UID account name, or `None` for the unknown case.
    pub user_name: Option<String>,
    /// `uname` machine, system and release.
    pub os_arch: String,
    pub os_name: String,
    pub os_version: String,
    /// The three ICU version strings.
    pub icu_library_version: String,
    pub icu_unicode_version: String,
    pub icu_cldr_version: String,
    /// The native `user.dir` working directory.
    pub user_dir: String,
    /// Compile-time native library versions.
    pub zlib_version: String,
    pub openssl_version: String,
    /// `LD_LIBRARY_PATH`; `None` when the linker supplies it.
    pub library_path: Option<String>,
    /// The ordered ART `-D` assignments. An explicit empty list means the VM
    /// supplied none; absence is not the same as a missing list.
    pub runtime_properties: Option<Vec<String>>,
}

/// Inputs are resolved guest values, never host environment variables. The
/// runtime argument is the ordered `VMRuntime.properties()` array without -D.
/// An explicit empty slice means that the VM supplied no overrides.
pub struct JavaPropertyPlan {
    defaults: HashMap<String, String>,
    changeable: HashMap<String, String>,
    operations: Vec<JavaPropertyOperation>,
}

pub enum JavaPropertyOperation {
    Default(String, Option<String>),
    CreateChangeable,
    Changeable(String, String),
    PublishChangeable,
    IgnoredOverride(String),
}

// Guest VM assignments may contain credentials. Do not print keys or values.
impl std::fmt::Debug for JavaPropertyPlan {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("JavaPropertyPlan")
            .field("operation_count", &self.operations.len())
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for JavaPropertyOperation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Default(..) => "Default(..)",
            Self::CreateChangeable => "CreateChangeable",
            Self::PublishChangeable => "PublishChangeable",
            Self::Changeable(..) => "Changeable(..)",
            Self::IgnoredOverride(..) => "IgnoredOverride(..)",
        })
    }
}

impl JavaStartupInputs {
    /// Build the ordered `dynamic`, `specialProperties` and `-D` sources from
    /// explicit guest inputs, following `System.java` lines 1050-1101.
    ///
    /// Values are copied verbatim. The only derived value is the class path,
    /// which joins entries with the platform path separator, and an empty
    /// class path becomes a single dot.
    pub fn sources(&self) -> (HashMap<String, String>, Vec<String>, Option<Vec<String>>) {
        let join = |paths: &[String]| {
            if paths.is_empty() {
                ".".to_owned()
            } else {
                paths.join(":")
            }
        };
        let mut dynamic = HashMap::new();
        for (key, value) in [
            ("java.boot.class.path", join(&self.boot_class_path)),
            ("java.class.path", join(&self.class_path)),
            (
                "java.home",
                self.art_root
                    .clone()
                    .unwrap_or_else(|| "/apex/com.android.art".to_owned()),
            ),
            ("java.vm.version", self.vm_version.clone()),
            ("os.arch", self.os_arch.clone()),
            ("os.name", self.os_name.clone()),
            ("os.version", self.os_version.clone()),
            (
                "android.icu.library.version",
                self.icu_library_version.clone(),
            ),
            (
                "android.icu.unicode.version",
                self.icu_unicode_version.clone(),
            ),
            ("android.icu.cldr.version", self.icu_cldr_version.clone()),
        ] {
            dynamic.insert(key.to_owned(), value);
        }
        // System.java reads the account name and leaves it unknown on error.
        dynamic.insert(
            "user.name".to_owned(),
            self.user_name.clone().unwrap_or_default(),
        );
        let mut special = vec![format!("user.dir={}", self.user_dir)];
        special.push(format!("android.zlib.version={}", self.zlib_version));
        special.push(format!("android.openssl.version={}", self.openssl_version));
        // System.c lines 172-229 always emit the assignment. On Android the
        // linker supplies the path, which the guest observes as an empty value.
        special.push(format!(
            "java.library.path={}",
            self.library_path.clone().unwrap_or_default()
        ));
        (dynamic, special, self.runtime_properties.clone())
    }
}

impl JavaPropertyPlan {
    /// Validate all required source keys before applying any ART overrides.
    /// No property values are included in diagnostics.
    pub fn from_inputs(inputs: &JavaStartupInputs) -> Result<Self, Error> {
        let (dynamic, special, runtime) = inputs.sources();
        Self::resolve(&dynamic, &special, runtime.as_deref())
    }

    /// Validate all required source keys before applying any ART overrides.
    /// No property values are included in diagnostics.
    pub fn resolve(
        dynamic: &HashMap<String, String>,
        special: &[String],
        runtime: Option<&[String]>,
    ) -> Result<Self, Error> {
        let p = profile();
        let runtime =
            runtime.ok_or_else(|| Error::DeviceProfile("missing VM property list".into()))?;
        let keys = p.property_sources[0].keys.as_ref().unwrap();
        let native = p.property_sources[1].keys.as_ref().unwrap();
        if dynamic.len() != keys.len() || special.len() != native.len() {
            return Err(Error::DeviceProfile(
                "unexpected Android property source size".into(),
            ));
        }
        let mut plan = Self {
            defaults: HashMap::new(),
            changeable: HashMap::new(),
            operations: Vec::new(),
        };
        for key in keys {
            let value = dynamic
                .get(key)
                .ok_or_else(|| Error::DeviceProfile(format!("missing Android property {key}")))?;
            plan.record(key, Some(value));
        }
        for (assignment, expected) in special.iter().zip(native) {
            let (key, value) = split(assignment)?;
            if key != expected {
                return Err(Error::DeviceProfile(format!(
                    "expected native property {expected}"
                )));
            }
            plan.record(key, Some(value));
        }
        for assignment in runtime {
            let (key, value) = split(assignment)?;
            plan.record(key, Some(value));
        }
        for (key, value) in &p.static_properties {
            if plan.defaults.contains_key(key) {
                plan.operations
                    .push(JavaPropertyOperation::IgnoredOverride(key.clone()));
            }
            plan.record(key, value.as_deref());
        }
        plan.operations
            .push(JavaPropertyOperation::CreateChangeable);
        for (key, value) in [("java.io.tmpdir", "/tmp"), ("user.home", "")] {
            if !plan.defaults.contains_key(key) {
                plan.changeable.insert(key.into(), value.into());
                plan.operations
                    .push(JavaPropertyOperation::Changeable(key.into(), value.into()));
            }
        }
        plan.operations
            .push(JavaPropertyOperation::PublishChangeable);
        if plan.get("user.locale").is_some_and(|s| !s.is_empty()) {
            return Err(Error::JavaLinkingUnavailable(
                "user.locale requires Locale.forLanguageTag".into(),
            ));
        }
        for (key, value) in [("user.language", "en"), ("user.region", "US")] {
            if plan.get(key).unwrap_or_default().is_empty() {
                plan.record(key, Some(value));
            }
        }
        // sun.misc.Version.initSystemProperties, lines 30–44.
        for (key, value) in [
            ("java.version", "0"),
            ("java.runtime.version", "0.9"),
            ("java.runtime.name", "Android Runtime"),
        ] {
            plan.record(key, Some(value));
        }
        Ok(plan)
    }

    fn record(&mut self, key: &str, value: Option<&str>) {
        match value {
            Some(v) => {
                self.defaults.insert(key.into(), v.into());
            }
            None => {
                self.defaults.remove(key);
            }
        }
        self.operations.push(JavaPropertyOperation::Default(
            key.into(),
            value.map(str::to_owned),
        ));
    }

    /// Effective startup value, preserving the distinction between absent and empty.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.changeable
            .get(key)
            .or_else(|| self.defaults.get(key))
            .map(String::as_str)
    }

    /// Replay in source order, including removals and ignored override warnings.
    pub fn operations(&self) -> &[JavaPropertyOperation] {
        &self.operations
    }
}

#[cfg(test)]
mod input_tests {
    use super::*;

    fn inputs() -> JavaStartupInputs {
        JavaStartupInputs {
            boot_class_path: vec!["/system/framework/core-oj.jar".into()],
            class_path: vec!["/data/app/example.app/base.apk".into()],
            art_root: None,
            vm_version: "2.1.0".into(),
            user_name: Some("u0_a123".into()),
            os_arch: "aarch64".into(),
            os_name: "Linux".into(),
            os_version: "6.1.75".into(),
            icu_library_version: "76.1".into(),
            icu_unicode_version: "15.1".into(),
            icu_cldr_version: "45.0".into(),
            user_dir: "/data/user/0/example.app".into(),
            zlib_version: "1.3.1".into(),
            openssl_version: "3.0.0".into(),
            library_path: None,
            runtime_properties: Some(vec![]),
        }
    }

    #[test]
    fn sources_follow_the_published_order_and_derivation() {
        let (dynamic, special, runtime) = inputs().sources();
        assert_eq!(dynamic.len(), 11);
        assert_eq!(
            dynamic["java.boot.class.path"],
            "/system/framework/core-oj.jar"
        );
        assert_eq!(dynamic["java.class.path"], "/data/app/example.app/base.apk");
        // ANDROID_ART_ROOT is absent, so the documented fallback applies.
        assert_eq!(dynamic["java.home"], "/apex/com.android.art");
        assert_eq!(dynamic["user.name"], "u0_a123");
        // All four native assignments are emitted in source order. An absent
        // library path is an empty value, not a missing key.
        assert_eq!(
            special,
            [
                "user.dir=/data/user/0/example.app",
                "android.zlib.version=1.3.1",
                "android.openssl.version=3.0.0",
                "java.library.path=",
            ]
        );
        // An explicit empty -D list is distinct from an absent one.
        assert_eq!(runtime, Some(vec![]));
    }

    #[test]
    fn an_empty_class_path_becomes_a_single_dot() {
        let mut values = inputs();
        values.boot_class_path.clear();
        values.class_path.clear();
        let (dynamic, _, _) = values.sources();
        assert_eq!(dynamic["java.boot.class.path"], ".");
        assert_eq!(dynamic["java.class.path"], ".");
    }

    #[test]
    fn an_unknown_account_name_is_empty_not_absent() {
        let mut values = inputs();
        values.user_name = None;
        let (dynamic, _, _) = values.sources();
        assert_eq!(dynamic["user.name"], "");
        // The key is still present, so the plan sees the documented size.
        assert_eq!(dynamic.len(), 11);
    }

    #[test]
    fn explicit_art_root_and_library_path_override_the_defaults() {
        let mut values = inputs();
        values.art_root = Some("/apex/com.android.art.debug".into());
        values.library_path = Some("/vendor/lib64".into());
        let (dynamic, special, _) = values.sources();
        assert_eq!(dynamic["java.home"], "/apex/com.android.art.debug");
        assert_eq!(special.len(), 4);
        assert_eq!(special[3], "java.library.path=/vendor/lib64");
        assert_eq!(dynamic["java.home"], "/apex/com.android.art.debug");
    }

    #[test]
    fn an_absent_runtime_list_is_rejected_but_an_empty_one_is_accepted() {
        let mut values = inputs();
        let plan = JavaPropertyPlan::from_inputs(&values).unwrap();
        assert_eq!(plan.get("user.dir"), Some("/data/user/0/example.app"));
        values.runtime_properties = None;
        assert!(matches!(
            JavaPropertyPlan::from_inputs(&values),
            Err(Error::DeviceProfile(_))
        ));
    }
}

fn split(assignment: &str) -> Result<(&str, &str), Error> {
    assignment
        .split_once('=')
        .ok_or_else(|| Error::DeviceProfile("malformed Android property assignment".into()))
}

#[cfg(test)]
pub(crate) fn fixture_plan(extra: &[String]) -> JavaPropertyPlan {
    let mut dynamic: std::collections::HashMap<String, String> = [
        "java.boot.class.path",
        "java.class.path",
        "java.home",
        "java.vm.version",
        "user.name",
        "os.arch",
        "os.name",
        "os.version",
        "android.icu.library.version",
        "android.icu.unicode.version",
        "android.icu.cldr.version",
    ]
    .into_iter()
    .map(|k| (k.to_owned(), "fixture".to_owned()))
    .collect();
    dynamic.insert("java.home".into(), "/apex/com.android.art".into());
    let native = [
        "user.dir=/",
        "android.zlib.version=test",
        "android.openssl.version=test",
        "java.library.path=/lib",
    ]
    .map(str::to_owned);
    JavaPropertyPlan::resolve(
        &dynamic,
        &native,
        Some(
            &[
                &["user.name=guest".into(), "user.language=zh".into()][..],
                extra,
            ]
            .concat(),
        ),
    )
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn inputs() -> (HashMap<String, String>, Vec<String>) {
        let sources = &profile().property_sources;
        let keys = sources[0].keys.as_ref().unwrap();
        assert_eq!(keys.len(), 11);
        (
            keys.iter().map(|k| (k.clone(), "fixture".into())).collect(),
            [
                "user.dir=/tmp",
                "android.zlib.version=z",
                "android.openssl.version=ssl",
                "java.library.path=/lib",
            ]
            .map(str::to_owned)
            .to_vec(),
        )
    }

    #[test]
    fn override_order_preserves_empty_values_deletions_and_stream_selection() {
        let (dynamic, native) = inputs();
        let args = [
            "file.encoding=ASCII",
            "http.keepAlive=true",
            "user.dir=/a",
            "user.dir=/b=c",
            "java.vm.version=override",
            "sun.stdout.encoding=",
            "sun.stderr.encoding=UTF-8",
            "java.io.tmpdir=",
            "user.language=zh",
            "user.region=",
            "java.runtime.name=ignored",
        ]
        .map(str::to_owned);
        let plan = JavaPropertyPlan::resolve(&dynamic, &native, Some(&args)).unwrap();
        for (k, v) in [
            ("file.encoding", "UTF-8"),
            ("user.dir", "/b=c"),
            ("java.vm.version", "override"),
            ("sun.stdout.encoding", ""),
            ("sun.stderr.encoding", "UTF-8"),
            ("java.io.tmpdir", ""),
            ("user.home", ""),
            ("user.language", "zh"),
            ("user.region", "US"),
            ("java.runtime.name", "Android Runtime"),
            ("java.compiler", ""),
            ("line.separator", "\n"),
        ] {
            assert_eq!(plan.get(k), Some(v));
        }
        let log = format!("{plan:?} {:?}", plan.operations());
        assert!(!log.contains("http.keepAlive"));
        assert!(!log.contains("/b=c"));
        assert_eq!(plan.get("http.keepAlive"), None);
        let mut ops = plan.operations().iter().skip_while(
            |op| !matches!(op,JavaPropertyOperation::IgnoredOverride(k) if k=="http.keepAlive"),
        );
        assert!(ops.next().is_some());
        assert!(
            matches!(ops.next(),Some(JavaPropertyOperation::Default(k,None)) if k=="http.keepAlive")
        );
        assert!(!plan
            .operations()
            .iter()
            .any(|op| matches!(op,JavaPropertyOperation::Changeable(k,_) if k=="java.io.tmpdir")));
    }

    #[test]
    fn explicit_empty_runtime_differs_from_unknown_and_malformed_sources() {
        let (mut dynamic, mut native) = inputs();
        let plan = JavaPropertyPlan::resolve(&dynamic, &native, Some(&[])).unwrap();
        assert_eq!(plan.get("sun.stdout.encoding"), None);
        assert_eq!(plan.get("sun.stderr.encoding"), None);
        assert_eq!(plan.get("java.io.tmpdir"), Some("/tmp"));
        assert_eq!(plan.get("user.language"), Some("en"));
        assert!(JavaPropertyPlan::resolve(&dynamic, &native, None).is_err());
        for bad in ["malformed", "user.locale=en-US"] {
            assert!(JavaPropertyPlan::resolve(&dynamic, &native, Some(&[bad.into()])).is_err());
        }
        native.swap(0, 1);
        assert!(JavaPropertyPlan::resolve(&dynamic, &native, Some(&[])).is_err());
        native.swap(0, 1);
        dynamic.remove("java.home");
        dynamic.insert("other".into(), String::new());
        assert!(JavaPropertyPlan::resolve(&dynamic, &native, Some(&[])).is_err());
    }
}
