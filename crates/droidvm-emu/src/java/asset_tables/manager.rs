//! AssetManager.java:122–140,172–219,321–329,427–435,1701–1718.
//! Static resource tables only, explicit system asset, no loaders or XML streams.
mod style;
pub(super) mod theme;
use super::{
    assign, construct, get, invalid, live, monitor, Engine, Error, Table, Value, ValueTarget,
};
use crate::java::{array_list, arrays, atomic, bootstrap::new_default};

const OWNER: &str = "android/content/res/AssetManager";
const BUILDER: &str = "android/content/res/AssetManager$Builder";
const LIST: &str = "Ljava/util/ArrayList;";
const ARRAY: &str = "[Landroid/content/res/ApkAssets;";
const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicInteger;";
const TYPED: &str = "Landroid/util/TypedValue;";

#[derive(Clone, Debug)]
pub(super) struct Manager {
    handle: u64,
    assets: Vec<u64>,
    array: u64,
    refs: u64,
    locale: Option<droidvm_apk::resources::ResourceLocale>,
}

fn reference(e: &Engine, id: u64, owner: &str, key: &str, ty: &str) -> Result<u64, Error> {
    match get(e, id, owner, key, ty)? {
        Value::Reference(v) if v != 0 => Ok(v),
        _ => Err(invalid()),
    }
}

fn record(e: &Engine, id: u64) -> Result<&Manager, Error> {
    let m = e
        .java_methods
        .asset_tables
        .managers
        .get(&id)
        .ok_or_else(invalid)?;
    if get(e, id, OWNER, "mOpen", "Z")? != Value::Boolean(true)
        || get(e, id, OWNER, "mObject", "J")? != Value::Long(m.handle as i64)
        || reference(e, id, OWNER, "mNumRefs", ATOMIC)? != m.refs
        || reference(e, id, OWNER, "mApkAssets", ARRAY)? != m.array
    {
        return Err(invalid());
    }
    Ok(m)
}

fn checked_size(e: &Engine, m: &Manager) -> Result<i32, Error> {
    for (i, &asset) in m.assets.iter().enumerate() {
        if arrays::get_reference(e, m.array, i as i32)? != asset {
            return Err(invalid());
        }
    }
    i32::try_from(m.assets.len()).map_err(|_| invalid())
}

fn create(e: &mut Engine, assets: Vec<u64>) -> Result<u64, Error> {
    let next = e.java_methods.asset_tables.next;
    if next >= (1 << 47) - 1 {
        return Err(invalid());
    }
    let handle = super::PREFIX | ((next + 1) << 1);
    let array = arrays::allocate(e, OWNER, ARRAY, assets.len() as i32)?;
    for (i, &asset) in assets.iter().enumerate() {
        arrays::put_reference(e, array, i as i32, asset)?;
    }
    let mut refs = 0;
    let id = construct(e, &[OWNER], |e, id, c| {
        let value = new_default(e, c, TYPED)?;
        assign(e, id, c, "mValue", TYPED, Value::Reference(value))?;
        let offsets = arrays::allocate(e, c, "[J", 2)?;
        assign(e, id, c, "mOffsets", "[J", Value::Reference(offsets))?;
        assign(e, id, c, "mOpen", "Z", Value::Boolean(true))?;
        refs = construct(
            e,
            &["java/lang/Number", atomic::INTEGER],
            |e, obj, owner| {
                if owner == atomic::INTEGER {
                    assign(e, obj, owner, "value", "I", Value::Int(1))?;
                }
                Ok(())
            },
        )?;
        assign(e, id, c, "mNumRefs", ATOMIC, Value::Reference(refs))?;
        assign(e, id, c, "mObject", "J", Value::Long(handle as i64))?;
        assign(e, id, c, "mApkAssets", ARRAY, Value::Reference(array))
    })?;
    let store = &mut e.java_methods.asset_tables;
    store.next += 1;
    store.managers.insert(
        id,
        Manager {
            handle,
            assets,
            array,
            refs,
            locale: None,
        },
    );
    Ok(id)
}

impl Engine {
    /// Add a live non-system table to a builder. A build snapshots the list.
    pub fn add_builder_asset(&mut self, builder: u64, asset: u64) -> Result<(), Error> {
        if !matches!(live(self, asset)?.table, Table::Application(_)) {
            return Err(invalid());
        }
        let list = reference(self, builder, BUILDER, "mUserApkAssets", LIST)?;
        array_list::append(self, list, asset)
    }

    /// Build an isolated manager from one explicit framework asset and an
    /// optional primary application. No global system singleton is published.
    pub fn build_static_asset_manager(&mut self, builder: u64, system: u64) -> Result<u64, Error> {
        if !matches!(live(self, system)?.table, Table::System(_)) {
            return Err(invalid());
        }
        let loaders = reference(self, builder, BUILDER, "mLoaders", LIST)?;
        let list = reference(self, builder, BUILDER, "mUserApkAssets", LIST)?;
        let user = array_list::contents(self, list)?;
        if !array_list::contents(self, loaders)?.is_empty() || user.len() > 1 {
            return Err(Error::JavaLinkingUnavailable(
                "asset loaders or multiple user assets".into(),
            ));
        }
        let mut assets = vec![system];
        for id in user {
            if !matches!(live(self, id)?.table, Table::Application(_)) {
                return Err(invalid());
            }
            assets.push(id);
        }
        create(self, assets)
    }

    /// Apply a single explicit language from a managed configuration.
    /// Other configuration axes are supplied separately or unsupported.
    pub fn set_static_asset_locale(&mut self, id: u64, config: u64) -> Result<(), Error> {
        let tag = crate::java::bootstrap::configuration::locale_tag(self, config)?;
        let text =
            String::from_utf16(&crate::strings::contents(self, tag)?).map_err(|_| invalid())?;
        let locale = droidvm_apk::resources::ResourceLocale::parse(&text)
            .map_err(|err| Error::DeviceProfile(err.to_string()))?;
        monitor::synchronized(self, id, |e| {
            record(e, id)?;
            e.java_methods
                .asset_tables
                .managers
                .get_mut(&id)
                .ok_or_else(invalid)?
                .locale = Some(locale);
            Ok(())
        })
    }

    pub(in crate::java) fn application_asset_count(
        &mut self,
        id: u64,
        loader: u64,
    ) -> Result<i32, Error> {
        use std::sync::Arc;
        let system = self.framework_resources(loader)?;
        let primary = self.primary_resource_table(loader)?;
        monitor::synchronized(self, id, |e| {
            let m = record(e, id)?;
            let &[first, last] = m.assets.as_slice() else {
                return Err(invalid());
            };
            if !matches!(&live(e,first)?.table,Table::System(t) if Arc::ptr_eq(t,&system))
                || !matches!(&live(e,last)?.table,Table::Application(t) if Arc::ptr_eq(t,&primary))
            {
                return Err(invalid());
            }
            checked_size(e, m)
        })
    }

    /// Query the manager's original static set, rejecting changed Java arrays.
    pub fn manager_resource_value(
        &mut self,
        id: u64,
        resource: u32,
        density: u16,
    ) -> Result<Option<u64>, Error> {
        monitor::synchronized(self, id, |e| {
            let m = record(e, id)?;
            checked_size(e, m)?;
            let assets = m.assets.clone();
            e.lookup_assets(&assets, resource, density, m.locale, ValueTarget::New)
        })
    }

    fn configured_manager(&self, wrapper: u64) -> Result<(u64, u16), Error> {
        let implementation = reference(
            self,
            wrapper,
            "android/content/res/Resources",
            "mResourcesImpl",
            "Landroid/content/res/ResourcesImpl;",
        )?;
        let owner = "android/content/res/ResourcesImpl";
        let manager = reference(
            self,
            implementation,
            owner,
            "mAssets",
            "Landroid/content/res/AssetManager;",
        )?;
        let config = reference(
            self,
            implementation,
            owner,
            "mConfiguration",
            "Landroid/content/res/Configuration;",
        )?;
        let Value::Int(dpi) = get(
            self,
            config,
            "android/content/res/Configuration",
            "densityDpi",
            "I",
        )?
        else {
            return Err(invalid());
        };
        let density = u16::try_from(dpi)
            .ok()
            .filter(|d| (1..65534).contains(d))
            .ok_or_else(invalid)?;
        Ok((manager, density))
    }

    // Android 16 AssetManager.java:652–673. A caller-supplied TypedValue
    // is populated even when the selected resource is not a string.
    pub(super) fn xml_value(
        &mut self,
        wrapper: u64,
        resource: u32,
        value: u64,
    ) -> Result<bool, Error> {
        let (manager, density) = self.configured_manager(wrapper)?;
        monitor::synchronized(self, manager, |e| {
            let m = record(e, manager)?;
            checked_size(e, m)?;
            let assets = m.assets.clone();
            Ok(resource != 0
                && e.lookup_assets(
                    &assets,
                    resource,
                    density,
                    m.locale,
                    ValueTarget::Existing(value),
                )?
                .is_some())
        })
    }

    pub(in crate::java) fn primary_xml_resource(
        &mut self,
        wrapper: u64,
        resource: u32,
    ) -> Result<Vec<droidvm_apk::resources::XmlElement>, Error> {
        Ok(self.xml_document(wrapper, resource)?.elements)
    }
    pub(super) fn xml_document(
        &mut self,
        wrapper: u64,
        resource: u32,
    ) -> Result<droidvm_apk::resources::XmlDocument, Error> {
        self.resource_metrics(wrapper)?;
        let (manager, density) = self.configured_manager(wrapper)?;
        monitor::synchronized(self, manager, |e| {
            let m = record(e, manager)?;
            checked_size(e, m)?;
            let &[_, app] = m.assets.as_slice() else {
                return Err(invalid());
            };
            let Table::Application(table) = &live(e, app)?.table else {
                return Err(invalid());
            };
            let archive = e.java_methods.archive.as_ref().ok_or_else(invalid)?;
            archive.xml_resource(table, resource, density, m.locale)
        })
    }

    /// Resources.java:464 and AssetManager.java:684. Plain pooled strings only.
    /// Use the configured density when no explicit override is requested.
    pub fn static_resource_text(&mut self, wrapper: u64, resource: u32) -> Result<u64, Error> {
        let (manager, density) = self.configured_manager(wrapper)?;
        monitor::synchronized(self, manager, |e| {
            let target = reference(e, manager, OWNER, "mValue", TYPED)?;
            let m = record(e, manager)?;
            checked_size(e, m)?;
            let assets = m.assets.clone();
            if resource != 0 {
                if let Some(text) = e.lookup_assets(
                    &assets,
                    resource,
                    density,
                    m.locale,
                    ValueTarget::Text(target),
                )? {
                    return Ok(text);
                }
            }
            missing_string(e, resource)
        })
    }

    /// Release the sole manager reference without closing shared APK assets.
    pub fn close_static_asset_manager(&mut self, id: u64) -> Result<(), Error> {
        monitor::synchronized(self, id, |e| {
            if get(e, id, OWNER, "mOpen", "Z")? == Value::Boolean(false)
                && get(e, id, OWNER, "mObject", "J")? == Value::Long(0)
                && !e.java_methods.asset_tables.managers.contains_key(&id)
            {
                return Ok(());
            }
            let refs = record(e, id)?.refs;
            if atomic::access(e, atomic::INTEGER, refs, None)? != Some(1) {
                return Err(invalid());
            }
            let empty = e.java_methods.classes[OWNER].fields
                [&("sEmptyApkAssets".into(), ARRAY.into())]
                .clone();
            e.managed_identity_hash(id)?;
            atomic::get_and_add(e, refs, -1)?;
            assign(e, id, OWNER, "mOpen", "Z", Value::Boolean(false))?;
            assign(e, id, OWNER, "mObject", "J", Value::Long(0))?;
            assign(e, id, OWNER, "mApkAssets", ARRAY, empty)?;
            e.java_methods.asset_tables.managers.remove(&id);
            Ok(())
        })
    }
}

// Resources.java:260–266,464–470. Produce a catchable framework exception.
fn missing_string(e: &mut Engine, id: u32) -> Result<u64, Error> {
    use crate::java::constructors::throwable;
    let text = format!("String resource ID #0x{id:x}");
    let object = throwable::construct_native(
        e,
        throwable::RESOURCE_NOT_FOUND,
        throwable::Message::Text(&text),
    )?;
    Err(Error::UncaughtJavaException { object })
}

#[test]
fn missing_resource_uses_a_guest_exception_and_unsigned_hex_id() {
    use crate::java::{constructors::throwable, native_methods};
    let mut e = Engine::new().unwrap();
    let owner = "android/content/res/Resources";
    assert!(native_methods::check_context_declaration(
        &e,
        owner,
        "getString",
        "(I)Ljava/lang/String;"
    )
    .unwrap());
    assert!(!native_methods::check_context_declaration(
        &e,
        owner,
        "getString",
        "()Ljava/lang/String;"
    )
    .unwrap());
    for id in [0u32, 0x7f0b_002a, 0xffff_ffff] {
        let Err(Error::UncaughtJavaException { object }) = missing_string(&mut e, id) else {
            panic!("expected guest resource exception")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            throwable::RESOURCE_NOT_FOUND
        );
        let text = throwable::message(&mut e, object).unwrap();
        assert_eq!(
            crate::strings::contents(&e, text).unwrap().as_ref(),
            format!("String resource ID #0x{id:x}")
                .encode_utf16()
                .collect::<Vec<_>>()
        );
    }
}
