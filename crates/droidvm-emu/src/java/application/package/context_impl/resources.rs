//! ContextImpl.java:2351–2356,2943–2950,3485–3494,3664–3679.
//! Non-activity context with a cached single-language package wrapper.
use super::{assign, Engine, Error, Value, OWNER, PKG, THREAD, THREAD_T};
use crate::java::{bootstrap::configuration, instances::Construction};

const RES: &str = "android/content/res/Resources";
const TY: &str = "Landroid/content/res/Resources;";
const IMPL: &str = "android/content/res/ResourcesImpl";

fn field(e: &Engine, obj: u64, class: &str, name: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&obj)
        .filter(|o| o.class == class && o.construction == Construction::Complete)
        .and_then(|o| o.fields.get(&(class.into(), name.into(), ty.into())))
        .cloned()
        .ok_or_else(|| Error::InvalidJavaField(name.into()))
}
fn get(e: &Engine, obj: u64, class: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match field(e, obj, class, name, ty)? {
        Value::Reference(id) if id != 0 => Ok(id),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

fn context_type(e: &Engine, permission: Option<bool>) -> Result<i32, Error> {
    let current =
        &e.java_methods.classes[THREAD].fields[&("sCurrentActivityThread".into(), THREAD_T.into())];
    let &Value::Reference(thread) = current else {
        return Err(Error::InvalidJavaField("sCurrentActivityThread".into()));
    };
    if thread != 0 && field(e, thread, THREAD, "mSystemThread", "Z")? == Value::Boolean(true) {
        return Ok(4);
    }
    match permission {
        Some(true) => Ok(4),
        Some(false) => Ok(0),
        None => Err(Error::DeviceProfile(
            "missing STATUS_BAR_SERVICE permission result".into(),
        )),
    }
}

impl Engine {
    /// Finish a detached app context using an already resolved package.
    /// The permission input is the result for the current caller. No IPC
    /// or virtual display lookup is attempted.
    pub fn bind_static_context_resources(
        &mut self,
        context: u64,
        rro_constraints: bool,
        status_bar_service: Option<bool>,
    ) -> Result<u64, Error> {
        if field(self, context, OWNER, "mResources", TY)? != Value::Reference(0) {
            return Err(Error::InvalidJavaObject(
                "context already has resources".into(),
            ));
        }
        if field(self, context, OWNER, "mDisplay", "Landroid/view/Display;")? != Value::Reference(0)
            || field(self, context, OWNER, "mDeviceId", "I")? != Value::Int(0)
        {
            return Err(Error::JavaLinkingUnavailable(
                "non-default resource overlay constraints".into(),
            ));
        }
        let kind = context_type(self, status_bar_service)?;
        let package = get(
            self,
            context,
            OWNER,
            "mPackageInfo",
            "Landroid/app/LoadedApk;",
        )?;
        let wrapper = get(self, package, PKG, "mResources", TY)?;
        let implementation = get(
            self,
            wrapper,
            RES,
            "mResourcesImpl",
            "Landroid/content/res/ResourcesImpl;",
        )?;
        let config = get(
            self,
            implementation,
            IMPL,
            "mConfiguration",
            "Landroid/content/res/Configuration;",
        )?;
        configuration::locale_tag(self, config)?;
        if rro_constraints {
            // AssetManager2.cpp:523–543. Initial default IDs are unchanged.
            let assets = get(
                self,
                implementation,
                IMPL,
                "mAssets",
                "Landroid/content/res/AssetManager;",
            )?;
            let loader = get(
                self,
                wrapper,
                RES,
                "mClassLoader",
                "Ljava/lang/ClassLoader;",
            )?;
            self.application_asset_count(assets, loader)?;
        }
        assign(
            self,
            context,
            OWNER,
            "mResources",
            TY,
            Value::Reference(wrapper),
        )?;
        assign(self, context, OWNER, "mContextType", "I", Value::Int(kind))?;
        Ok(wrapper)
    }
}

const METRICS: &str = "android/util/DisplayMetrics";
#[derive(serde::Deserialize)]
struct Device {
    locale: String,
    display: Display,
}
#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Display {
    width_px: i32,
    height_px: i32,
    density_dpi: i32,
    density: String,
}

fn input(file: &str) -> Result<Vec<u8>, Error> {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(file);
    std::fs::read(path).map_err(|err| Error::DeviceProfile(format!("{file}: {err}")))
}

impl Display {
    fn apply(&self, e: &mut Engine, implementation: u64) -> Result<(), Error> {
        let metrics = get(
            e,
            implementation,
            IMPL,
            "mMetrics",
            "Landroid/util/DisplayMetrics;",
        )?;
        self.write_metrics(e, metrics)?;
        for name in ["mTmpConfig", "mConfiguration"] {
            let config = get(
                e,
                implementation,
                IMPL,
                name,
                "Landroid/content/res/Configuration;",
            )?;
            assign(
                e,
                config,
                "android/content/res/Configuration",
                "densityDpi",
                "I",
                Value::Int(self.density_dpi),
            )?;
        }
        Ok(())
    }
    fn write_metrics(&self, e: &mut Engine, metrics: u64) -> Result<(), Error> {
        let scale = self
            .density
            .parse::<f32>()
            .map_err(|err| Error::DeviceProfile(err.to_string()))?;
        if !scale.is_finite()
            || scale <= 0.
            || self.width_px <= 0
            || self.height_px <= 0
            || !(1..65534).contains(&self.density_dpi)
        {
            return Err(Error::DeviceProfile("invalid logical display".into()));
        }

        for (names, value) in [
            (["widthPixels", "noncompatWidthPixels"], self.width_px),
            (["heightPixels", "noncompatHeightPixels"], self.height_px),
            (["densityDpi", "noncompatDensityDpi"], self.density_dpi),
        ] {
            for name in names {
                assign(e, metrics, METRICS, name, "I", Value::Int(value))?;
            }
        }
        for name in [
            "density",
            "scaledDensity",
            "noncompatDensity",
            "noncompatScaledDensity",
        ] {
            assign(
                e,
                metrics,
                METRICS,
                name,
                "F",
                Value::FloatBits(scale.to_bits()),
            )?;
        }
        Ok(())
    }
}

impl Engine {
    fn load_package_resources(&mut self, package: u64) -> Result<u64, Error> {
        let loader = get(
            self,
            package,
            PKG,
            "mClassLoader",
            "Ljava/lang/ClassLoader;",
        )?;
        let device: Device = serde_json::from_slice(&input("device/device.json")?)
            .map_err(|err| Error::DeviceProfile(err.to_string()))?;
        if self.framework_resources(loader).is_err() {
            self.install_framework_resources(
                loader,
                &input("target/android36-public-resources.arsc")?,
            )?;
        }
        let system = self.open_framework_asset(loader)?;
        let primary = self.open_primary_asset(loader)?;
        let builder = self.new_asset_builder(true)?;
        self.add_builder_asset(builder, primary)?;
        let assets = self.build_static_asset_manager(builder, system)?;
        let implementation = self.new_static_resources_impl(assets, &device.locale, false)?;
        device.display.apply(self, implementation)?;
        self.static_package_resources(package, implementation, true)
    }

    // Complete only the resource binding for a detached default-display context.
    // Do not infer permissions or change mContextType from a getter.
    pub(in crate::java) fn context_resources(&mut self, id: u64) -> Result<u64, Error> {
        let Value::Reference(mut wrapper) = field(self, id, OWNER, "mResources", TY)? else {
            return Err(Error::InvalidJavaField("mResources".into()));
        };
        if wrapper == 0 {
            if field(self, id, OWNER, "mDisplay", "Landroid/view/Display;")? != Value::Reference(0)
                || field(self, id, OWNER, "mDeviceId", "I")? != Value::Int(0)
            {
                return Err(Error::JavaLinkingUnavailable(
                    "non-default resource display".into(),
                ));
            }
            let pkg = get(self, id, OWNER, "mPackageInfo", "Landroid/app/LoadedApk;")?;
            wrapper = match field(self, pkg, PKG, "mResources", TY)? {
                Value::Reference(0) => self.load_package_resources(pkg)?,
                Value::Reference(value) => value,
                _ => return Err(Error::InvalidJavaField("mResources".into())),
            };
            self.resource_metrics(wrapper)?;
            assign(self, id, OWNER, "mResources", TY, Value::Reference(wrapper))?;
        } else {
            self.resource_metrics(wrapper)?;
        }
        Ok(wrapper)
    }

    pub(in crate::java) fn resource_metrics(&mut self, wrapper: u64) -> Result<u64, Error> {
        let implementation = get(
            self,
            wrapper,
            RES,
            "mResourcesImpl",
            "Landroid/content/res/ResourcesImpl;",
        )?;
        let config = get(
            self,
            implementation,
            IMPL,
            "mConfiguration",
            "Landroid/content/res/Configuration;",
        )?;
        configuration::locale_tag(self, config)?;
        let assets = get(
            self,
            implementation,
            IMPL,
            "mAssets",
            "Landroid/content/res/AssetManager;",
        )?;
        let loader = get(
            self,
            wrapper,
            RES,
            "mClassLoader",
            "Ljava/lang/ClassLoader;",
        )?;
        self.application_asset_count(assets, loader)?;
        let metrics = get(
            self,
            implementation,
            IMPL,
            "mMetrics",
            "Landroid/util/DisplayMetrics;",
        )?;
        field(self, metrics, METRICS, "density", "F")?;
        Ok(metrics)
    }
}

#[test]
fn logical_display_tracks_profile_inputs() {
    let mut e = Engine::new().unwrap();
    e.configure_display_properties(Some(420), None).unwrap();
    let metrics =
        crate::java::bootstrap::new_default(&mut e, METRICS, "Landroid/util/DisplayMetrics;")
            .unwrap();
    for (width, height, dpi, density) in [(800, 1280, 240, 1.5_f32), (1080, 1920, 320, 2.0)] {
        let display:Display=serde_json::from_value(serde_json::json!({"widthPx":width,"heightPx":height,"densityDpi":dpi,"density":density.to_string()})).unwrap();
        display.write_metrics(&mut e, metrics).unwrap();
        for (name, value) in [
            ("widthPixels", width),
            ("heightPixels", height),
            ("densityDpi", dpi),
        ] {
            assert_eq!(
                field(&e, metrics, METRICS, name, "I").unwrap(),
                Value::Int(value)
            );
        }
        assert_eq!(
            field(&e, metrics, METRICS, "density", "F").unwrap(),
            Value::FloatBits(density.to_bits())
        );
    }
}
