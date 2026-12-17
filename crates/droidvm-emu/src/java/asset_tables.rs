//! ApkAssets.java:317–323,352–357,500–510. VM-local identifiers only.
//! These stand for immutable decoded tables and cannot be dereferenced as C++.
mod manager;
mod strings;
pub(super) mod xml;
use super::{
    constructors::{assign, class_value::construct},
    monitor,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::resources::{Directory, FrameworkTable};
use std::{collections::HashMap, sync::Arc};

const APK: &str = "android/content/res/ApkAssets";
const BLOCK: &str = "android/content/res/StringBlock";
const BLOCK_T: &str = "Landroid/content/res/StringBlock;";
const PREFIX: u64 = 0x001a_0000_0000_0000;

#[derive(Clone, Debug)]
enum Table {
    System(Arc<FrameworkTable>),
    Application(Arc<Directory>),
}

impl Table {
    fn directory(&self) -> &Directory {
        match self {
            Self::System(table) => &table.directory,
            Self::Application(table) => table,
        }
    }
}

#[derive(Clone, Debug)]
struct Asset {
    handle: u64,
    block: u64,
    table: Table,
}

#[derive(Clone, Default, Debug)]
pub(super) struct Store {
    next: u64,
    xml: xml::Store,
    assets: HashMap<u64, Asset>,
    managers: HashMap<u64, manager::Manager>,
    themes: HashMap<u64, manager::theme::Theme>,
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid or closed APK asset".into())
}

fn get(e: &Engine, id: u64, owner: &str, key: &str, ty: &str) -> Result<Value, Error> {
    e.java_instances
        .values
        .get(&id)
        .filter(|o| o.class == owner)
        .and_then(|o| o.fields.get(&(owner.into(), key.into(), ty.into())))
        .cloned()
        .ok_or_else(invalid)
}

fn bind(e: &mut Engine, table: Table) -> Result<u64, Error> {
    let next = e.java_methods.asset_tables.next;
    if next >= (1 << 47) - 1 {
        return Err(invalid());
    }
    let handle = PREFIX | ((next + 1) << 1);
    let mut block = 0;
    let flags = i32::from(matches!(table, Table::System(_)));
    let id = construct(e, &[APK], |e, id, c| {
        assign(e, id, c, "mFlags", "I", Value::Int(flags))?;
        assign(e, id, c, "mPreviousUpToDateResult", "I", Value::Int(1))?;
        assign(e, id, c, "mNativePtr", "J", Value::Long(handle as i64))?;
        block = construct(e, &[BLOCK], |e, id, c| {
            assign(e, id, c, "mNative", "J", Value::Long((handle | 1) as i64))?;
            assign(e, id, c, "mUseSparse", "Z", Value::Boolean(true))?;
            assign(e, id, c, "mOpen", "Z", Value::Boolean(true))
        })?;
        assign(e, id, c, "mStringBlock", BLOCK_T, Value::Reference(block))
    })?;
    let store = &mut e.java_methods.asset_tables;
    store.next += 1;
    store.assets.insert(
        id,
        Asset {
            handle,
            block,
            table,
        },
    );
    Ok(id)
}

fn live(e: &Engine, id: u64) -> Result<&Asset, Error> {
    let asset = e
        .java_methods
        .asset_tables
        .assets
        .get(&id)
        .ok_or_else(invalid)?;
    if get(e, id, APK, "mNativePtr", "J")? != Value::Long(asset.handle as i64)
        || get(e, id, APK, "mStringBlock", BLOCK_T)? != Value::Reference(asset.block)
        || get(e, asset.block, BLOCK, "mNative", "J")? != Value::Long((asset.handle | 1) as i64)
        || get(e, asset.block, BLOCK, "mOpen", "Z")? != Value::Boolean(true)
        || get(e, asset.block, BLOCK, "mOwnsNative", "Z")? != Value::Boolean(false)
    {
        return Err(invalid());
    }
    Ok(asset)
}

impl Engine {
    /// Open the explicitly installed framework table as an isolated asset.
    pub fn open_framework_asset(&mut self, loader: u64) -> Result<u64, Error> {
        let table = self.framework_resources(loader)?;
        bind(self, Table::System(table))
    }
    /// Open an isolated primary asset with default flags before path registration.
    pub fn open_primary_asset(&mut self, loader: u64) -> Result<u64, Error> {
        let table = self.primary_resource_table(loader)?;
        bind(self, Table::Application(table))
    }
    /// Return the number of pool entries for a live immutable table.
    pub fn asset_string_count(&self, id: u64) -> Result<usize, Error> {
        Ok(live(self, id)?.table.directory().strings.len())
    }
    /// Close this asset and its borrowed string block, leaving other owners live.
    pub fn close_resource_asset(&mut self, id: u64) -> Result<(), Error> {
        monitor::synchronized(self, id, |e| {
            if get(e, id, APK, "mNativePtr", "J")? == Value::Long(0)
                && !e.java_methods.asset_tables.assets.contains_key(&id)
            {
                return Ok(());
            }
            let block = live(e, id)?.block;
            monitor::synchronized(e, block, |e| {
                assign(e, block, BLOCK, "mOpen", "Z", Value::Boolean(false))?;
                assign(e, block, BLOCK, "mNative", "J", Value::Long(0))
            })?;
            e.java_methods.asset_tables.assets.remove(&id);
            assign(e, id, APK, "mNativePtr", "J", Value::Long(0))
        })
    }
}

#[derive(Clone, Copy)]
enum ValueTarget {
    New,
    Text(u64),
    Existing(u64),
}

impl Engine {
    /// Resolve static assets in the given order, borrowing the final owner's
    /// live string block. All assets must remain open for the entire lookup.
    pub fn asset_resource_value(
        &mut self,
        assets: &[u64],
        resource: u32,
        density: u16,
    ) -> Result<Option<u64>, Error> {
        self.lookup_assets(assets, resource, density, None, ValueTarget::New)
    }
    fn lookup_assets(
        &mut self,
        assets: &[u64],
        resource: u32,
        density: u16,
        locale: Option<droidvm_apk::resources::ResourceLocale>,
        target: ValueTarget,
    ) -> Result<Option<u64>, Error> {
        use droidvm_apk::resources::StaticAssets;
        if !(1..=255).contains(&assets.len()) {
            return Err(invalid());
        }
        let tables = assets
            .iter()
            .map(|&id| Ok(live(self, id)?.table.directory()))
            .collect::<Result<Vec<_>, Error>>()?;
        let convert = |err: droidvm_apk::ApkError| Error::DeviceProfile(err.to_string());
        let ordered = StaticAssets::new(&tables).map_err(convert)?;
        let Some(resolved) = ordered
            .resolve_config(resource, density, 36, locale)
            .map_err(convert)?
        else {
            return Ok(None);
        };
        let cookie = resolved.cookie;
        let value = resolved.value;
        let text = if value.kind == 3 {
            Some(self.resource_asset_string(assets[cookie as usize - 1], value.data)?)
        } else {
            None
        };
        match target {
            ValueTarget::New => self.new_typed_value(&value, cookie, text).map(Some),
            ValueTarget::Text(id) => {
                let string = text.ok_or_else(|| {
                    Error::JavaLinkingUnavailable("non-string resource coercion".into())
                })?;
                self.fill_typed_value(id, &value, cookie, Some(string))?;
                Ok(Some(string))
            }
            ValueTarget::Existing(id) => {
                self.fill_typed_value(id, &value, cookie, text)?;
                Ok(Some(id))
            }
        }
    }
}
