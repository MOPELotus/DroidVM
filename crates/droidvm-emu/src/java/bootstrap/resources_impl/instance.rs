//! ResourcesImpl.java:123–169,217–228,449–637. Isolated static tables,
//! no shared libraries, default compatibility, null metrics, one locale.
use super::{arrays, new_default, Engine, Error, OBJ, OWNER};
use crate::java::{
    constructors::{assign, class_value::construct},
    values::Value,
};
const THEMED: &str = "android/content/res/ThemedResourceCache";
const DRAWABLE: &str = "android/content/res/DrawableCache";
const BOUND: &str = "android/content/res/ConfigurationBoundResourceCache";
const CONFIG: &str = "android/content/res/Configuration";
const METRICS: &str = "android/util/DisplayMetrics";

fn bind(e: &mut Engine, id: u64, name: &str, ty: &str, value: u64) -> Result<(), Error> {
    assign(e, id, OWNER, name, ty, Value::Reference(value))
}

fn caches(e: &mut Engine, id: u64) -> Result<(), Error> {
    let lock = new_default(e, OWNER, OBJ)?;
    bind(e, id, "mAccessLock", OBJ, lock)?;
    for (field, class) in [
        ("mDrawableCache", DRAWABLE),
        ("mColorDrawableCache", DRAWABLE),
        ("mComplexColorCache", BOUND),
        ("mAnimatorCache", BOUND),
        ("mStateListAnimatorCache", BOUND),
    ] {
        let cache = construct(e, &[THEMED, class], |_, _, _| Ok(()))?;
        bind(e, id, field, &format!("L{class};"), cache)?;
        // The first onConfigurationChange prunes an empty map and advances generation.
        assign(e, cache, THEMED, "mGeneration", "I", Value::Int(1))?;
    }
    let key = e.new_resource_lookup_local()?;
    bind(e, id, "mLookupStack", "Ljava/lang/ThreadLocal;", key)?;
    assign(
        e,
        id,
        OWNER,
        "mLastCachedXmlBlockIndex",
        "I",
        Value::Int(-1),
    )?;
    for (field, ty) in [
        ("mCachedXmlBlockCookies", "[I"),
        ("mCachedXmlBlockFiles", "[Ljava/lang/String;"),
        ("mCachedXmlBlocks", "[Landroid/content/res/XmlBlock;"),
    ] {
        let array = arrays::allocate(e, OWNER, ty, 4)?;
        bind(e, id, field, ty, array)?;
    }
    Ok(())
}

fn display(e: &mut Engine, id: u64, src: u64) -> Result<(), Error> {
    let ty = "Landroid/util/DisplayMetrics;";
    let metrics = new_default(e, OWNER, ty)?;
    e.reset_display_metrics(metrics)?;
    bind(e, id, "mMetrics", ty, metrics)?;
    let Value::Int(density) = e.java_instances.values[&metrics].fields
        [&(METRICS.into(), "noncompatDensityDpi".into(), "I".into())]
    else {
        return Err(Error::InvalidJavaField("noncompatDensityDpi".into()));
    };
    if density <= 0 || density >= 65534 {
        return Err(Error::DeviceProfile(
            "unsupported static resource density".into(),
        ));
    }
    // CompatibilityInfo.applyToConfiguration fills undefined density. With no
    // overrides, updateFrom copies this and the single locale into a fresh config.
    for name in ["mTmpConfig", "mConfiguration"] {
        let copy = e.copy_localized_resource_configuration(src)?;
        assign(e, copy, CONFIG, "densityDpi", "I", Value::Int(density))?;
        bind(e, id, name, "Landroid/content/res/Configuration;", copy)?;
    }
    Ok(())
}

impl Engine {
    /// Offline fixture only. Use a dedicated static manager, no registered
    /// library paths or overlays, and the default unscaled display.
    pub fn new_static_resources_impl(
        &mut self,
        manager: u64,
        tag: &str,
        force_rtl: bool,
    ) -> Result<u64, Error> {
        let (src, _) = self.new_localized_resource_configuration(tag, force_rtl)?;
        let ty = "Landroid/view/DisplayAdjustments;";
        let adjustments = new_default(self, OWNER, ty)?;
        construct(self, &[OWNER], |e, id, _| {
            caches(e, id)?;
            bind(
                e,
                id,
                "mAssets",
                "Landroid/content/res/AssetManager;",
                manager,
            )?;
            assign(e, id, OWNER, "mAppliedSharedLibsHash", "I", Value::Int(0))?;
            bind(e, id, "mDisplayAdjustments", ty, adjustments)?;
            display(e, id, src)?;
            e.set_static_asset_locale(manager, src)
        })
    }
}

#[test]
fn isolated_caches_and_default_density() {
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    crate::jni::start_main(&mut e).unwrap();
    e.configure_display_properties(Some(420), None).unwrap();
    let (src, _) = e
        .new_localized_resource_configuration("zh-CN", false)
        .unwrap();
    let id = construct(&mut e, &[OWNER], |e, id, _| {
        caches(e, id)?;
        display(e, id, src)
    })
    .unwrap();
    let field = |id, class: &str, key: &str, ty: &str| {
        e.java_instances.values[&id].fields[&(class.into(), key.into(), ty.into())].clone()
    };
    let get = |key: &str, ty: &str| {
        let Value::Reference(v) = field(id, OWNER, key, ty) else {
            panic!()
        };
        v
    };
    let mut ids = std::collections::HashSet::new();
    for name in ["mTmpConfig", "mConfiguration"] {
        let config = get(name, "Landroid/content/res/Configuration;");
        assert!(ids.insert(config));
        assert_eq!(field(config, CONFIG, "densityDpi", "I"), Value::Int(420));
    }
    assert_eq!(field(src, CONFIG, "densityDpi", "I"), Value::Int(0));
    assert_eq!(
        field(id, OWNER, "mLastCachedXmlBlockIndex", "I"),
        Value::Int(-1)
    );
    for (key, ty) in [
        ("mCachedXmlBlockCookies", "[I"),
        ("mCachedXmlBlockFiles", "[Ljava/lang/String;"),
        ("mCachedXmlBlocks", "[Landroid/content/res/XmlBlock;"),
    ] {
        let arr = get(key, ty);
        assert_eq!(arrays::length(&e, arr).unwrap(), 4);
        assert!(ids.insert(arr));
    }
    for (name, class) in [
        ("mDrawableCache", DRAWABLE),
        ("mColorDrawableCache", DRAWABLE),
        ("mComplexColorCache", BOUND),
        ("mAnimatorCache", BOUND),
        ("mStateListAnimatorCache", BOUND),
    ] {
        let cache = get(name, &format!("L{class};"));
        assert!(ids.insert(cache));
        assert_eq!(field(cache, THEMED, "mGeneration", "I"), Value::Int(1));
    }
    assert_eq!(
        field(
            get("mMetrics", "Landroid/util/DisplayMetrics;"),
            METRICS,
            "densityDpi",
            "I"
        ),
        Value::Int(420)
    );
}
