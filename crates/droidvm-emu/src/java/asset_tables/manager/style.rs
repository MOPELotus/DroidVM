//! Android 16 Resources.java:1555–1560,1757–1761,2048–2069 and
//! ResourcesImpl.java:1488–1492,1539–1541. First forced style on a
//! newly constructed theme, with the originating static manager's assets.
use super::{arrays, assign, get, invalid, live, monitor, record, reference, Engine, Error, Value};
use crate::java::{constructors::throwable, instances::Construction};
use droidvm_apk::resources::{AssetConfig, StaticAssets, Style};
use std::sync::Arc;

const THEME: &str = "android/content/res/Resources$Theme";
const IMPL: &str = "android/content/res/ResourcesImpl$ThemeImpl";
const KEY: &str = "android/content/res/Resources$ThemeKey";
const TYPED: &str = "android/util/TypedValue";

fn convert(error: &droidvm_apk::ApkError) -> Error {
    Error::DeviceProfile(error.to_string())
}

fn config(e: &Engine, theme: u64, manager: u64) -> Result<AssetConfig, Error> {
    let wrapper = reference(e, theme, THEME, "this$0", "Landroid/content/res/Resources;")?;
    let (expected, density) = e.configured_manager(wrapper)?;
    if expected != manager {
        return Err(invalid());
    }
    let implementation = reference(
        e,
        wrapper,
        "android/content/res/Resources",
        "mResourcesImpl",
        "Landroid/content/res/ResourcesImpl;",
    )?;
    let config = reference(
        e,
        implementation,
        "android/content/res/ResourcesImpl",
        "mConfiguration",
        "Landroid/content/res/Configuration;",
    )?;
    let Value::Int(mode) = get(
        e,
        config,
        "android/content/res/Configuration",
        "uiMode",
        "I",
    )?
    else {
        return Err(invalid());
    };
    Ok(AssetConfig {
        density,
        sdk: 36,
        locale: record(e, manager)?.locale,
        ui_mode: Some(u8::try_from(mode).map_err(|_| invalid())?),
    })
}

// The first append creates parallel four-element arrays. The hash is a
// signed Java int with two wrapping multiply-add operations from zero.
fn first_key(e: &mut Engine, implementation: u64, style: u32) -> Result<(), Error> {
    let key = reference(
        e,
        implementation,
        IMPL,
        "mKey",
        "Landroid/content/res/Resources$ThemeKey;",
    )?;
    if get(e, key, KEY, "mCount", "I")? != Value::Int(0)
        || get(e, key, KEY, "mHashCode", "I")? != Value::Int(0)
        || get(e, key, KEY, "mResId", "[I")? != Value::Reference(0)
        || get(e, key, KEY, "mForce", "[Z")? != Value::Reference(0)
    {
        return Err(invalid());
    }
    let ids = arrays::allocate(e, KEY, "[I", 4)?;
    let flags = arrays::allocate(e, KEY, "[Z", 4)?;
    arrays::put_element(e, ids, 0, "[I", &style.to_le_bytes())?;
    arrays::put_element(e, flags, 0, "[Z", &[1])?;
    assign(
        e,
        implementation,
        IMPL,
        "mThemeResId",
        "I",
        Value::Int(style as i32),
    )?;
    assign(e, key, KEY, "mResId", "[I", Value::Reference(ids))?;
    assign(e, key, KEY, "mForce", "[Z", Value::Reference(flags))?;
    assign(e, key, KEY, "mCount", "I", Value::Int(1))?;
    let hash = (style as i32).wrapping_mul(31).wrapping_add(1);
    assign(e, key, KEY, "mHashCode", "I", Value::Int(hash))
}

fn with_assets<R>(
    e: &Engine,
    manager: u64,
    f: impl FnOnce(&StaticAssets<'_>) -> Result<R, Error>,
) -> Result<R, Error> {
    let assets = &record(e, manager)?.assets;
    let tables = assets
        .iter()
        .map(|&id| Ok(live(e, id)?.table.directory()))
        .collect::<Result<Vec<_>, Error>>()?;
    f(&StaticAssets::new(&tables).map_err(|err| convert(&err))?)
}

impl Engine {
    /// Apply the initial forced style selected by ContextImpl.getTheme.
    /// Reapplying a style or rebasing the theme is outside this operation.
    pub fn apply_initial_resource_style(&mut self, theme: u64, style: u32) -> Result<(), Error> {
        let lock = reference(self, theme, THEME, "mLock", "Ljava/lang/Object;")?;
        monitor::synchronized(self, lock, |e| {
            let (implementation, manager, handle) = e.resource_theme_parts(theme)?;
            if e.java_methods.asset_tables.themes[&handle].style.is_some() {
                return Err(Error::JavaLinkingUnavailable("theme already styled".into()));
            }
            let selected = monitor::synchronized(e, manager, |e| {
                let config = config(e, theme, manager)?;
                with_assets(e, manager, |assets| {
                    assets
                        .style_config(style, config)
                        .map_err(|err| convert(&err))
                })?
                .ok_or_else(|| {
                    Error::JavaLinkingUnavailable(format!("missing theme style {style:#x}"))
                })
            })?;
            first_key(e, implementation, style)?;
            e.java_methods
                .asset_tables
                .themes
                .get_mut(&handle)
                .ok_or_else(invalid)?
                .style = Some(Arc::new(selected));
            Ok(())
        })
    }

    /// Resolve an attribute against this theme, leaving the output untouched
    /// when the key or its target resource is absent.
    pub fn resolve_resource_attribute(
        &mut self,
        theme: u64,
        key: u32,
        out: u64,
        resolve: bool,
    ) -> Result<bool, Error> {
        let lock = reference(self, theme, THEME, "mLock", "Ljava/lang/Object;")?;
        monitor::synchronized(self, lock, |e| {
            let (_, manager, handle) = e.resource_theme_parts(theme)?;
            if out == 0 {
                return Err(Error::UncaughtJavaException {
                    object: throwable::null_with_message(e, "outValue")?,
                });
            }
            if !e
                .java_instances
                .values
                .get(&out)
                .is_some_and(|v| v.class == TYPED && v.construction == Construction::Complete)
            {
                return Err(invalid());
            }
            monitor::synchronized(e, manager, |e| {
                let Some(style) = e.java_methods.asset_tables.themes[&handle].style.as_deref()
                else {
                    return Ok(false);
                };
                let config = config(e, theme, manager)?;
                let result = with_assets(e, manager, |assets| {
                    resolve_entry(assets, style, key, resolve, config)
                })?;
                let Some((cookie, value)) = result else {
                    return Ok(false);
                };
                let string = if value.kind == 3 {
                    let asset = record(e, manager)?.assets[cookie as usize - 1];
                    Some(e.resource_asset_string(asset, value.data)?)
                } else {
                    None
                };
                e.fill_typed_value(out, &value, cookie, string)?;
                // android_util_AssetManager.cpp:131–144 clears both stale fields.
                if string.is_none() {
                    assign(
                        e,
                        out,
                        TYPED,
                        "string",
                        "Ljava/lang/CharSequence;",
                        Value::Reference(0),
                    )?;
                }
                assign(
                    e,
                    out,
                    TYPED,
                    "usesFeatureFlags",
                    "Z",
                    Value::Boolean(false),
                )?;
                Ok(true)
            })
        })
    }
}
fn resolve_entry(
    assets: &StaticAssets<'_>,
    style: &Style,
    key: u32,
    resolve: bool,
    config: AssetConfig,
) -> Result<Option<(u32, droidvm_apk::resources::ResourceValue)>, Error> {
    Ok(assets
        .resolve_attribute(style, key, resolve, config)
        .map_err(|err| convert(&err))?
        .map(|v| (v.cookie, v.value)))
}

#[cfg(test)]
impl Engine {
    pub(in crate::java) fn test_framework_manager(
        &mut self,
        table: droidvm_apk::resources::FrameworkTable,
    ) -> Result<u64, Error> {
        let asset = super::super::bind(self, super::Table::System(Arc::new(table)))?;
        super::create(self, vec![asset])
    }
}
