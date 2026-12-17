//! AssetManager.java:1303–1319,1690–1718 and `android_util_AssetManager.cpp`:1369–1380.
//! Each VM-local theme retains one reference to its originating manager.
use super::super::PREFIX;
use super::{atomic, checked_size, invalid, monitor, record, Engine, Error};
#[derive(Clone, Debug)]
pub(in crate::java::asset_tables) struct Theme {
    manager: u64,
    implementation: u64,
    runner: u64,
    pub(super) style: Option<std::sync::Arc<droidvm_apk::resources::Style>>,
}

impl Engine {
    pub(in crate::java) fn register_asset_theme(
        &mut self,
        manager: u64,
        implementation: u64,
        register: impl FnOnce(&mut Engine, u64) -> Result<u64, Error>,
    ) -> Result<(), Error> {
        let (handle, refs) = monitor::synchronized(self, manager, |e| {
            let m = record(e, manager)?;
            checked_size(e, m)?;
            let refs = m.refs;
            let next = e.java_methods.asset_tables.next;
            if next >= (1 << 47) - 1
                || !matches!(
                    atomic::access(e, atomic::INTEGER, refs, None)?,
                    Some(1..=0x7fff_fffe)
                )
            {
                return Err(invalid());
            }
            e.java_methods
                .asset_tables
                .themes
                .try_reserve(1)
                .map_err(|_| invalid())?;
            atomic::get_and_add(e, refs, 1)?;
            e.java_methods.asset_tables.next += 1;
            Ok((PREFIX | ((next + 1) << 1), refs))
        })?;
        let runner = match register(self, handle) {
            Ok(runner) => runner,
            Err(err) => {
                atomic::get_and_add(self, refs, -1)?;
                return Err(err);
            }
        };
        self.java_methods.asset_tables.themes.insert(
            handle,
            Theme {
                manager,
                implementation,
                runner,
                style: None,
            },
        );
        Ok(())
    }

    pub(in crate::java) fn asset_theme_runner(
        &self,
        manager: u64,
        implementation: u64,
        handle: u64,
    ) -> Result<u64, Error> {
        checked_size(self, record(self, manager)?)?;
        self.java_methods
            .asset_tables
            .themes
            .get(&handle)
            .filter(|t| t.manager == manager && t.implementation == implementation)
            .map(|t| t.runner)
            .ok_or_else(invalid)
    }

    pub(in crate::java) fn discard_asset_theme(
        &mut self,
        manager: u64,
        implementation: u64,
        handle: u64,
        destroy: u64,
    ) -> Result<(), Error> {
        let runner = self.asset_theme_runner(manager, implementation, handle)?;
        let refs = record(self, manager)?.refs;
        if !self.release_native_allocation(runner, |free, ptr| {
            if (free, ptr) == (destroy, handle) {
                Ok(())
            } else {
                Err(invalid())
            }
        })? {
            return Err(invalid());
        }
        self.java_methods.asset_tables.themes.remove(&handle);
        atomic::get_and_add(self, refs, -1)?;
        Ok(())
    }
}

#[cfg(test)]
impl Engine {
    pub(in crate::java) fn empty_test_asset_manager(&mut self) -> Result<u64, Error> {
        super::create(self, Vec::new())
    }
}
