//! Resources.java:1539–1559,2020–2026,2131–2154 and ResourcesImpl.java:1427–1466.
//! Static managers, pre-GC. No rebase, automatic finalizers or stale references.
use super::{
    append_reference, array_list, assign, construct, monitor, new_default, reference, weak_map,
    Engine, Error, Value, LIST, OBJ, OWNER,
};
use crate::java::{
    bootstrap::resources_impl::{DESTROY_THEME, REGISTRY},
    instances::Construction,
};

const THEME: &str = "android/content/res/Resources$Theme";
const KEY: &str = "android/content/res/Resources$ThemeKey";
const RESOURCE_IMPL: &str = "android/content/res/ResourcesImpl";
const THEME_IMPL: &str = "android/content/res/ResourcesImpl$ThemeImpl";
const IMPL_TYPE: &str = "Landroid/content/res/ResourcesImpl;";
const ASSETS: &str = "Landroid/content/res/AssetManager;";
const THEME_TYPE: &str = "Landroid/content/res/ResourcesImpl$ThemeImpl;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid resource theme".into())
}
fn completed(e: &Engine, id: u64, class: &str) -> Result<(), Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|o| o.class == class && o.construction == Construction::Complete)
        .map(|_| ())
        .ok_or_else(invalid)
}

fn native_handle(e: &Engine, implementation: u64) -> Result<u64, Error> {
    let Value::Long(handle) = weak_map::get(e, implementation, "mTheme", "J")? else {
        return Err(invalid());
    };
    Ok(handle as u64)
}

impl Engine {
    pub(in crate::java) fn resource_theme_parts(
        &self,
        theme: u64,
    ) -> Result<(u64, u64, u64), Error> {
        completed(self, theme, THEME)?;
        let t = reference(self, theme, THEME, "mThemeImpl", THEME_TYPE)?;
        completed(self, t, THEME_IMPL)?;
        let manager = reference(self, t, THEME_IMPL, "mAssets", ASSETS)?;
        let handle = native_handle(self, t)?;
        self.asset_theme_runner(manager, t, handle)?;
        Ok((t, manager, handle))
    }

    /// Resources.newTheme for a wrapper bound to a static `ResourcesImpl`.
    pub fn new_resource_theme(&mut self, resources: u64) -> Result<u64, Error> {
        completed(self, resources, OWNER)?;
        let implementation = reference(self, resources, OWNER, "mResourcesImpl", IMPL_TYPE)?;
        completed(self, implementation, RESOURCE_IMPL)?;
        let manager = reference(self, implementation, RESOURCE_IMPL, "mAssets", ASSETS)?;
        let list = reference(self, resources, OWNER, "mThemeRefs", LIST)?;
        monitor::check_synchronized(self, list)?;
        let theme = construct(self, &[THEME], |e, id, c| {
            assign(
                e,
                id,
                c,
                "this$0",
                "Landroid/content/res/Resources;",
                Value::Reference(resources),
            )?;
            let lock = new_default(e, c, OBJ)?;
            assign(e, id, c, "mLock", OBJ, Value::Reference(lock))
        })?;
        let lock = reference(self, theme, THEME, "mLock", OBJ)?;
        let t = construct(self, &[THEME_IMPL], |e, id, c| {
            assign(
                e,
                id,
                c,
                "this$0",
                IMPL_TYPE,
                Value::Reference(implementation),
            )?;
            let key = construct(e, &[KEY], |_, _, _| Ok(()))?;
            assign(
                e,
                id,
                c,
                "mKey",
                "Landroid/content/res/Resources$ThemeKey;",
                Value::Reference(key),
            )?;
            assign(e, id, c, "mAssets", ASSETS, Value::Reference(manager))?;
            let Value::Reference(registry) = e.java_methods.classes[RESOURCE_IMPL].fields
                [&("sThemeRegistry".into(), REGISTRY.into())]
            else {
                return Err(invalid());
            };
            e.register_asset_theme(manager, id, |e, handle| {
                assign(e, id, c, "mTheme", "J", Value::Long(handle as i64))?;
                e.track_native_allocation(registry, id, handle)
            })
        })?;
        let publish = monitor::synchronized(self, lock, |e| {
            assign(
                e,
                theme,
                THEME,
                "mThemeImpl",
                THEME_TYPE,
                Value::Reference(t),
            )
        })
        .and_then(|()| self.resource_theme_parts(theme))
        .and_then(|_| {
            monitor::synchronized(self, list, |e| {
                let Value::Int(limit) =
                    weak_map::get(e, resources, "mThemeRefsNextFlushSize", "I")?
                else {
                    return Err(invalid());
                };
                let (_, count) = array_list::indexed_storage(e, list)?;
                if count > limit {
                    for weak in array_list::contents(e, list)? {
                        reference(e, weak, super::REF, "referent", OBJ)?;
                    }
                    // Resources.java:2127–2136 uses a right shift, so the
                    // minimum remains 32 for every supported live list.
                    assign(
                        e,
                        resources,
                        OWNER,
                        "mThemeRefsNextFlushSize",
                        "I",
                        Value::Int(32),
                    )?;
                }
                append_reference(e, theme, list, 0)
            })
        });
        if let Err(err) = publish {
            self.discard_asset_theme(manager, t, native_handle(self, t)?, DESTROY_THEME)?;
            return Err(err);
        }
        Ok(theme)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn setup() -> (Engine, u64, u64, u64, u64) {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_display_properties(Some(420), None).unwrap();
        let manager = e.empty_test_asset_manager().unwrap();
        let implementation = e
            .new_static_resources_impl(manager, "en-US", false)
            .unwrap();
        let loader = e.boot_class_loader().unwrap();
        let resources = super::super::create(&mut e, loader, false).unwrap();
        assert!(e.new_resource_theme(resources).is_err());
        super::super::bind(&mut e, resources, implementation, 0, 0).unwrap();
        let list = reference(&e, resources, OWNER, "mThemeRefs", LIST).unwrap();
        let Value::Reference(registry) = e.java_methods.classes[RESOURCE_IMPL].fields
            [&("sThemeRegistry".into(), REGISTRY.into())]
        else {
            panic!()
        };
        (e, resources, manager, list, registry)
    }
    #[test]
    fn theme_ownership_and_cleaner_match_the_weak_list() {
        let (mut e, resources, manager, list, registry) = setup();
        let bytes = e.registered_native_bytes();
        let mut seen = std::collections::HashSet::new();
        let mut themes = Vec::new();
        for i in 0..34 {
            let theme = e.new_resource_theme(resources).unwrap();
            let (t, m, ptr) = e.resource_theme_parts(theme).unwrap();
            assert_eq!(m, manager);
            assert!(seen.insert(ptr));
            let key = reference(
                &e,
                t,
                THEME_IMPL,
                "mKey",
                "Landroid/content/res/Resources$ThemeKey;",
            )
            .unwrap();
            assert_eq!(
                weak_map::get(&e, key, "mCount", "I").unwrap(),
                Value::Int(0)
            );
            let weak = array_list::contents(&e, list).unwrap()[i];
            assert_eq!(
                reference(&e, weak, super::super::REF, "referent", OBJ).unwrap(),
                theme
            );
            themes.push((theme, t, ptr));
        }
        assert_eq!(
            weak_map::get(&e, registry, "counter", "I").unwrap(),
            Value::Int(34)
        );
        assert_eq!(e.registered_native_bytes(), bytes);
        assert!(e.close_static_asset_manager(manager).is_err());
        assert!(e
            .asset_theme_runner(manager, themes[0].1, themes[1].2)
            .is_err());
        for (theme, t, ptr) in themes {
            e.discard_asset_theme(manager, t, ptr, DESTROY_THEME)
                .unwrap();
            assert!(e.resource_theme_parts(theme).is_err());
            assert!(e
                .discard_asset_theme(manager, t, ptr, DESTROY_THEME)
                .is_err());
        }
        assert_eq!(
            weak_map::get(&e, registry, "counter", "I").unwrap(),
            Value::Int(0)
        );
        e.close_static_asset_manager(manager).unwrap();
        assert!(e.new_resource_theme(resources).is_err());
    }
    #[test]
    fn failed_weak_list_publication_rolls_back_native_registration() {
        let (mut e, resources, manager, list, registry) = setup();
        assign(
            &mut e,
            list,
            "java/util/ArrayList",
            "size",
            "I",
            Value::Int(-1),
        )
        .unwrap();
        assert!(e.new_resource_theme(resources).is_err());
        assert_eq!(e.java_methods.malloc_allocation_count, 1);
        assert_eq!(
            weak_map::get(&e, registry, "counter", "I").unwrap(),
            Value::Int(0)
        );
        e.close_static_asset_manager(manager).unwrap();
    }

    #[test]
    fn failed_theme_registration_releases_manager() {
        let (mut e, resources, manager, list, registry) = setup();
        e.java_methods.malloc_allocation_count = 63;
        assert!(matches!(
            e.new_resource_theme(resources),
            Err(Error::JavaLinkingUnavailable(_))
        ));
        assert_eq!(array_list::contents(&e, list).unwrap(), Vec::<u64>::new());
        assert_eq!(
            weak_map::get(&e, registry, "counter", "I").unwrap(),
            Value::Int(0)
        );
        e.close_static_asset_manager(manager).unwrap();
    }
}
