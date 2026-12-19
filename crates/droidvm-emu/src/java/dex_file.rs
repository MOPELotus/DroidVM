//! Managed side of Android 16 `DexFile` for an explicitly unoptimized APK.
//! References identify owned VM records, never host pointers or guest C++
//! layouts. Only this module can resolve them. A native pointer dereference
//! requires an ART ABI backend and must remain unmapped.
use super::{
    arrays,
    constructors::{assign, class_value::construct},
    instances::Construction,
    source::Source,
    values::Value,
};
use crate::{Engine, Error};
use std::{collections::HashMap, sync::Arc};

const OWNER: &str = "dalvik/system/DexFile";
const OBJ: &str = "Ljava/lang/Object;";
const LONGS: &str = "[J";
const PREFIX: u64 = 0x001d_0000_0000_0000;
const LIMIT: u64 = 1 << 48;

#[derive(Clone, Debug)]
struct Entry {
    handle: u64,
    source: Arc<Source>,
}
#[derive(Clone, Debug)]
struct Installation {
    loader: u64,
    apk: String,
    process_data_dir: String,
    library_search: Option<String>,
    framework: Option<Arc<droidvm_apk::resources::FrameworkTable>>,
    resource_strings: HashMap<(u8, u32), u64>,
}

#[derive(Clone, Debug)]
struct OpenFile {
    installation: Option<Installation>,
    published: bool,
    closed: bool,
    cookie: u64,
    entries: Vec<Option<Entry>>,
}

#[derive(Clone, Default, Debug)]
pub(super) struct Store {
    next: u64,
    active: Option<u64>,
    files: HashMap<u64, OpenFile>,
}
fn invalid(reason: &str) -> Error {
    Error::InvalidJavaObject(reason.into())
}

fn cookie_field(e: &Engine, id: u64, name: &str) -> Result<u64, Error> {
    let file = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.class == OWNER && v.construction == Construction::Complete)
        .ok_or_else(|| invalid("expected an initialized DexFile"))?;
    match file.fields.get(&(OWNER.into(), name.into(), OBJ.into())) {
        Some(Value::Reference(id)) => Ok(*id),
        _ => Err(invalid("invalid DexFile cookie field")),
    }
}

fn validate(e: &Engine, id: u64) -> Result<Option<&OpenFile>, Error> {
    let public = cookie_field(e, id, "mCookie")?;
    let internal = cookie_field(e, id, "mInternalCookie")?;
    let file = e.java_methods.dex_files.files.get(&id);
    if public == 0 && internal == 0 && file.is_none() {
        return Ok(None);
    }
    let file = file
        .filter(|f| internal == f.cookie && public == if f.closed { 0 } else { internal })
        .ok_or_else(|| invalid("DexFile cookie owner mismatch"))?;
    if arrays::descriptor(e, internal) != Some(LONGS)
        || arrays::length(e, internal)? != file.entries.len() + 1
    {
        return Err(invalid("invalid DexFile cookie shape"));
    }
    let bytes = arrays::primitive_bytes(e, internal)?;
    let expected = std::iter::once(0).chain(
        file.entries
            .iter()
            .map(|slot| slot.as_ref().map_or(0, |entry| entry.handle)),
    );
    if !bytes
        .chunks_exact(8)
        .zip(expected)
        .all(|(actual, handle)| actual == handle.to_le_bytes())
    {
        return Err(invalid("changed or stale DexFile cookie slot"));
    }
    Ok(Some(file))
}

fn active_file(e: &Engine, id: u64) -> Result<&OpenFile, Error> {
    let file = validate(e, id)?.ok_or_else(|| invalid("closed APK DEX source"))?;
    if file.closed || file.entries.iter().any(Option::is_none) {
        return Err(invalid("closed APK DEX source"));
    }
    if let Some(install) = &file.installation {
        let name = file_name(e, id)?;
        if !crate::strings::contents(e, name)?
            .iter()
            .copied()
            .eq(install.apk.encode_utf16())
        {
            return Err(invalid("installed APK location changed"));
        }
        e.require_mounted_apk(&install.apk)?;
    }
    Ok(file)
}

pub(super) fn defining_loader(e: &Engine, source: &Arc<Source>) -> Result<Option<u64>, Error> {
    let Some(id) = e.java_methods.dex_files.active else {
        return Ok(None);
    };
    let Some(file) = validate(e, id)? else {
        return Ok(None);
    };
    if !file.published
        || !file
            .entries
            .iter()
            .flatten()
            .any(|entry| Arc::ptr_eq(&entry.source, source))
    {
        return Ok(None);
    }
    Ok(file.loader())
}

pub(super) fn check_bound_loader(e: &Engine, loader: u64) -> Result<(), Error> {
    let id = e
        .java_methods
        .dex_files
        .active
        .ok_or_else(|| invalid("no bound APK source"))?;
    let file = active_file(e, id)?;
    if !file.published || file.loader() != Some(loader) {
        return Err(invalid("unbound application loader"));
    }
    super::dex_path::loader::check_source(e, loader, id)
}

pub(super) fn check_lookup(e: &Engine) -> Result<(), Error> {
    if let Some(id) = e.java_methods.dex_files.active {
        let file = active_file(e, id)?;
        if file.published {
            let loader = file
                .loader()
                .ok_or_else(|| invalid("missing published application loader"))?;
            super::dex_path::loader::check_source(e, loader, id)?;
        }
    }
    Ok(())
}

impl OpenFile {
    fn loader(&self) -> Option<u64> {
        self.installation.as_ref().map(|i| i.loader)
    }
}

impl Engine {
    /// Original guest APK location and process data directory for the
    /// published primary loader. No host paths or storage grants are inferred.
    pub fn installed_apk_paths(&self, loader: u64) -> Result<(&str, &str), Error> {
        let installation = self.primary_installation(loader)?;
        Ok((&installation.apk, &installation.process_data_dir))
    }

    /// Install an explicit Android framework resource snapshot for this loader.
    /// This does not publish a system `AssetManager` or install overlays.
    pub fn install_framework_resources(&mut self, loader: u64, bytes: &[u8]) -> Result<(), Error> {
        if self.primary_installation(loader)?.framework.is_some() {
            return Err(invalid("framework resources already installed"));
        }
        let table = droidvm_apk::resources::framework(bytes)
            .map_err(|err| Error::DeviceProfile(err.to_string()))?;
        self.resource_installation_mut()?.framework = Some(Arc::new(table));
        Ok(())
    }

    pub(super) fn active_apk_loader(&self) -> Result<u64, Error> {
        let store = &self.java_methods.dex_files;
        store
            .active
            .and_then(|id| store.files.get(&id))
            .filter(|file| file.published)
            .and_then(OpenFile::loader)
            .ok_or_else(|| invalid("missing published application loader"))
    }

    pub(super) fn installed_framework_table(
        &self,
        loader: u64,
    ) -> Result<Option<&droidvm_apk::resources::FrameworkTable>, Error> {
        Ok(self.primary_installation(loader)?.framework.as_deref())
    }

    pub(super) fn framework_resources(
        &self,
        loader: u64,
    ) -> Result<Arc<droidvm_apk::resources::FrameworkTable>, Error> {
        self.primary_installation(loader)?
            .framework
            .clone()
            .ok_or_else(|| invalid("missing framework resources"))
    }

    fn resource_installation_mut(&mut self) -> Result<&mut Installation, Error> {
        let store = &mut self.java_methods.dex_files;
        store
            .active
            .and_then(|active| store.files.get_mut(&active))
            .and_then(|file| file.installation.as_mut())
            .ok_or_else(|| invalid("missing resource installation"))
    }

    // Android 16 StringBlock.java:110–129,194–198. Each immutable string pool
    // lives with this installation. Its object IDs never enter the shared
    // archive or the VM-wide intern table.
    pub(super) fn resource_pool_string(
        &mut self,
        loader: u64,
        package: u8,
        index: u32,
        text: &str,
    ) -> Result<u64, Error> {
        if let Some(&id) = self
            .primary_installation(loader)?
            .resource_strings
            .get(&(package, index))
        {
            return Ok(id);
        }
        let id = self.new_string(text)?;
        self.resource_installation_mut()?
            .resource_strings
            .insert((package, index), id);
        Ok(id)
    }

    fn primary_installation(&self, loader: u64) -> Result<&Installation, Error> {
        check_bound_loader(self, loader)?;
        let store = &self.java_methods.dex_files;
        store
            .active
            .and_then(|id| store.files.get(&id))
            .and_then(|file| file.installation.as_ref())
            .ok_or_else(|| invalid("no installed application paths"))
    }

    // Only a single extracted ARM64 directory with verified provenance
    // can describe this installation. Never select the first search entry.
    pub(super) fn primary_arm64_directory(&self, loader: u64) -> Result<Option<&str>, Error> {
        let Some(dir) = self.primary_installation(loader)?.library_search.as_deref() else {
            return Ok(None);
        };
        if dir.contains(':') || dir.contains("!/") {
            return Err(invalid("expected one extracted APK library directory"));
        }
        self.require_apk_library_root(dir.as_bytes())?;
        Ok(Some(dir))
    }

    /// Open the verified contract snapshot at a caller-supplied absolute
    /// guest location in an explicit no-OAT runtime. This does not install a
    /// class loader or discover device artifacts. The returned managed object
    /// is scoped to this VM, just like the IDs returned by `new_string`.
    pub fn open_apk_dex_without_oat(&mut self, guest_name: &str) -> Result<u64, Error> {
        self.open_named_apk_dex(guest_name, None)
    }

    pub(super) fn open_named_apk_dex(
        &mut self,
        guest_name: &str,
        existing: Option<u64>,
    ) -> Result<u64, Error> {
        if !guest_name.starts_with('/')
            || guest_name.contains('\0')
            || guest_name
                .split('/')
                .skip(1)
                .any(|v| matches!(v, "" | "." | ".."))
        {
            return Err(invalid(
                "expected an absolute normalized guest APK filename",
            ));
        }
        let archive = self
            .java_methods
            .archive
            .as_ref()
            .ok_or_else(|| invalid("missing contract APK snapshot"))?;
        let sources = archive.verified_dex_files()?;
        let count = sources.len();
        let first = self.java_methods.dex_files.next;
        let next = first
            .checked_add(count as u64)
            .filter(|&v| v < LIMIT)
            .ok_or_else(|| invalid("DEX handle limit"))?;
        let entries: Vec<_> = sources
            .into_iter()
            .enumerate()
            .map(|(i, source)| {
                Some(Entry {
                    handle: PREFIX + first + i as u64 + 1,
                    source,
                })
            })
            .collect();
        let name = match existing {
            Some(id)
                if crate::strings::contents(self, id)?
                    .iter()
                    .copied()
                    .eq(guest_name.encode_utf16()) =>
            {
                id
            }
            Some(_) => return Err(invalid("APK filename mismatch")),
            None => self.new_string(guest_name)?,
        };
        let len = i32::try_from(count + 1).map_err(|_| invalid("DEX cookie too long"))?;
        let cookie = arrays::allocate(self, OWNER, LONGS, len)?;
        // ART dalvik_system_DexFile.cc:102–122 reserves slot zero for OatFile.
        for (index, entry) in entries.iter().flatten().enumerate() {
            arrays::put_element(
                self,
                cookie,
                index as i32 + 1,
                LONGS,
                &entry.handle.to_le_bytes(),
            )?;
        }
        let id = construct(self, &[OWNER], |e, id, owner| {
            for field in ["mCookie", "mInternalCookie"] {
                assign(e, id, owner, field, OBJ, Value::Reference(cookie))?;
            }
            assign(
                e,
                id,
                owner,
                "mFileName",
                "Ljava/lang/String;",
                Value::Reference(name),
            )
        })?;
        self.java_methods.dex_files.next = next;
        self.java_methods.dex_files.files.insert(
            id,
            OpenFile {
                cookie,
                entries,
                installation: None,
                published: false,
                closed: false,
            },
        );
        Ok(id)
    }

    pub(super) fn remember_apk_loader(
        &mut self,
        loader: u64,
        dex: u64,
        apk: &str,
        process_data_dir: &str,
        library_search: Option<&str>,
    ) -> Result<(), Error> {
        let open = self
            .java_methods
            .dex_files
            .files
            .get_mut(&dex)
            .ok_or_else(|| invalid("missing loader DEX"))?;
        if open.installation.is_some() {
            return Err(invalid("DEX already owned by a loader"));
        }
        open.installation = Some(Installation {
            loader,
            apk: apk.into(),
            process_data_dir: process_data_dir.into(),
            library_search: library_search.map(str::to_owned),
            framework: None,
            resource_strings: HashMap::new(),
        });
        Ok(())
    }

    /// Publish only the loader paired with this exact open. Retained classes
    /// keep that defining loader after public DEX lookup has been closed.
    pub fn bind_apk_class_loader(&mut self, loader: u64, dex: u64) -> Result<(), Error> {
        if active_file(self, dex)?.loader() != Some(loader)
            || !self.java_instances.values.get(&loader).is_some_and(|v| {
                v.class == "dalvik/system/PathClassLoader"
                    && v.construction == Construction::Complete
            })
        {
            return Err(invalid("APK loader and DEX do not belong together"));
        }
        super::dex_path::loader::check_source(self, loader, dex)?;
        self.bind_apk_dex(dex)?;
        self.java_methods
            .dex_files
            .files
            .get_mut(&dex)
            .unwrap()
            .published = true;
        Ok(())
    }

    /// Opt in to guest execution only for the bound primary loader in a
    /// fresh VM. A VM cannot transfer already mapped images to another loader.
    pub fn enable_installed_jni_loading(&mut self, loader: u64) -> Result<(), Error> {
        check_bound_loader(self, loader)?;
        if !self.modules.is_empty()
            || self.managed_native_loader.is_some()
            || self.native_execution_active
        {
            return Err(invalid("native loader already configured or active"));
        }
        self.managed_native_loader = Some(loader);
        Ok(())
    }

    /// Bind the loaded contract and subsequent lazy definitions to this open
    /// copy. A second open may share immutable bytes but owns different records.
    /// This selects a DEX source only. It does not publish a Java class loader.
    pub fn bind_apk_dex(&mut self, id: u64) -> Result<(), Error> {
        if self.java_methods.dex_files.active.is_some_and(|other| {
            other != id && self.java_methods.dex_files.files.contains_key(&other)
        }) {
            return Err(invalid("APK DEX source is already bound"));
        }
        let file = active_file(self, id)?;
        // Closing the last unpinned record must not release a JNI loader's
        // identity. Both binding entry points pass through this check.
        if let Some(loader) = self.managed_native_loader {
            if self.java_methods.dex_files.active != Some(id)
                || file.loader() != Some(loader)
                || !file.published
            {
                return Err(invalid("native loader requires its original APK source"));
            }
            super::dex_path::loader::check_source(self, loader, id)?;
        }
        for source in self
            .java_methods
            .classes
            .values()
            .filter_map(|c| c.source.as_ref())
        {
            if !file
                .entries
                .iter()
                .flatten()
                .any(|entry| Arc::ptr_eq(source, &entry.source))
            {
                return Err(invalid("loaded class has a different DEX source"));
            }
        }
        self.java_methods.dex_files.active = Some(id);
        Ok(())
    }

    /// Android 16 `DexFile.close`. Closing detaches the public cookie. A DEX
    /// registered to a live class must survive until a later close can free it.
    pub fn close_apk_dex(&mut self, id: u64) -> Result<(), Error> {
        let Some(file) = validate(self, id)? else {
            return Ok(());
        };
        let cookie = file.cookie;
        let mut release = Vec::new();
        for (i, slot) in file.entries.iter().enumerate() {
            if let Some(entry) = slot {
                if self.java_methods.dex_files.active != Some(id)
                    || !self.java_methods.classes.values().any(|class| {
                        class
                            .source
                            .as_ref()
                            .is_some_and(|s| Arc::ptr_eq(s, &entry.source))
                    })
                {
                    release.push(i);
                }
            }
        }
        for &i in &release {
            arrays::put_element(self, cookie, i as i32 + 1, LONGS, &0u64.to_le_bytes())?;
        }
        let file = self.java_methods.dex_files.files.get_mut(&id).unwrap();
        file.closed = true;
        for i in release {
            file.entries[i] = None;
        }
        if file.entries.iter().all(Option::is_none) {
            self.java_methods.dex_files.files.remove(&id);
            assign(self, id, OWNER, "mInternalCookie", OBJ, Value::Reference(0))?;
        }
        assign(self, id, OWNER, "mCookie", OBJ, Value::Reference(0))
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
pub(super) fn loader_fixture() -> Engine {
    let mut e = super::bootstrap::concurrent_map::tests::fixture();
    e.java_methods.archive = tests::fixture(&[("classes.dex", tests::class_dex())])
        .java_methods
        .archive;
    crate::jni::start_main(&mut e).unwrap();
    e.configure_java_properties(crate::java_properties::fixture_plan(&[]))
        .unwrap();
    e.mount_apk_snapshot("/guest/base.apk").unwrap();
    e.mount_read_only(b"/lib", []).unwrap();
    e
}
#[cfg(test)]
pub(super) fn sample_engine() -> Engine {
    tests::fixture(&[("classes.dex", tests::dex())])
}

const METHODS: [(&str, &str, u32); 4] = [
    ("getName", "()Ljava/lang/String;", 1),
    ("toString", "()Ljava/lang/String;", 1),
    ("close", "()V", 1),
    ("isBackedByOatFile", "()Z", 0),
];
pub(super) fn definitions(owner: &str) -> impl Iterator<Item = droidvm_apk::dex::Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(
            |(name, descriptor, access_flags)| droidvm_apk::dex::Method {
                name: name.into(),
                descriptor: descriptor.into(),
                access_flags,
                code: None,
            },
        )
}
pub(super) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    let Some(method) = definitions(owner).find(|m| m.name == name && m.descriptor == descriptor)
    else {
        return Ok(false);
    };
    let class = e
        .java_methods
        .classes
        .get(OWNER)
        .ok_or_else(|| invalid("missing DexFile class"))?;
    if class.source.is_some()
        || class.definition.name != "Ldalvik/system/DexFile;"
        || class.definition.access_flags != 17
        || !class.bootstrap_shape.as_ref().is_some_and(|s| {
            s.declares_finalizer
                && matches!(s.initializer, super::bootstrap::shapes::Initializer::Empty)
        })
        || !class.definition.methods.iter().any(|m| {
            m.name == name
                && m.descriptor == descriptor
                && m.access_flags == method.access_flags
                && m.code.is_none()
        })
    {
        return Err(invalid("untrusted DexFile declaration"));
    }
    Ok(true)
}

// Android 16 DexFile.java:244–254. The file name survives close.
pub(super) fn file_name(e: &Engine, id: u64) -> Result<u64, Error> {
    let file = e
        .java_instances
        .values
        .get(&id)
        .filter(|o| o.class == OWNER && o.construction == Construction::Complete)
        .ok_or_else(|| invalid("invalid DexFile receiver"))?;
    match file.fields.get(&(
        OWNER.into(),
        "mFileName".into(),
        "Ljava/lang/String;".into(),
    )) {
        Some(Value::Reference(name)) if crate::strings::is_string(e, *name) => Ok(*name),
        _ => Err(Error::JavaLinkingUnavailable(
            "in-memory DexFile name".into(),
        )),
    }
}

// DexFile.java:450–452. Never treat a closed or altered cookie as no OAT.
pub(super) fn backed_by_oat(e: &Engine, id: u64) -> Result<bool, Error> {
    // ART passes mCookie directly to GetArrayLength. A null jarray
    // aborts the guest in both normal JNI and CheckJNI.
    if cookie_field(e, id, "mCookie")? == 0 {
        return Err(Error::GuestAbort(
            "DexFile.isBackedByOatFile: null JNI array".into(),
        ));
    }
    let open = active_file(e, id)?;
    let (_, bytes) = arrays::element(e, open.cookie, 0)?;
    Ok(bytes != [0u8; 8])
}
