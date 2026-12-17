//! Android 16 BaseDexClassLoader.java:150–181 and DexPathList.java:278–289.
use super::{classes, constructors, invalid, Engine, Error, Value, OWNER};
use crate::java::dex_file;

const CLASS: &str = "java/lang/ClassLoader";
const BASE: &str = "dalvik/system/BaseDexClassLoader";
const PATH: &str = "dalvik/system/PathClassLoader";
const LOADERS: &str = "[Ljava/lang/ClassLoader;";

fn verification(e: &Engine, dex: u64, data: &str) -> Result<(), Error> {
    if dex_file::backed_by_oat(e, dex)? {
        return Err(invalid("unexpected OAT in snapshot loader"));
    }
    // ART runtime/oat/oat_file_manager.cc:785–834 applies a literal
    // starts_with test to the first DEX location. Primary APKs outside
    // the process data directory do not enqueue a verification task.
    let name = dex_file::file_name(e, dex)?;
    let path = crate::strings::contents(e, name)?;
    if path.starts_with(&data.encode_utf16().collect::<Vec<_>>()) {
        return Err(Error::JavaLinkingUnavailable(
            "secondary DEX background verification".into(),
        ));
    }
    Ok(())
}

fn report(e: &Engine) -> Result<(), Error> {
    match e.java_methods.classes[BASE].fields.get(&(
        "reporter".into(),
        "Ldalvik/system/BaseDexClassLoader$Reporter;".into(),
    )) {
        Some(Value::Reference(0)) => Ok(()),
        _ => Err(Error::JavaLinkingUnavailable(
            "class loader reporter requires native contexts".into(),
        )),
    }
}

impl Engine {
    /// Construct an unbound `PathClassLoader` over a single installed primary APK.
    /// The process data directory is required. Shared loaders, reporters and
    /// secondary DEX verification are outside this offline configuration.
    pub fn open_installed_path_class_loader_without_oat(
        &mut self,
        apk: &str,
        search: Option<&str>,
        process_data_dir: &str,
    ) -> Result<(u64, u64), Error> {
        if !process_data_dir.starts_with('/')
            || process_data_dir.contains('\0')
            || process_data_dir
                .split('/')
                .skip(1)
                .any(|s| matches!(s, "" | "." | ".."))
        {
            return Err(invalid(
                "expected normalized absolute process data directory",
            ));
        }
        let parent = self.boot_class_loader()?;
        classes::initialize_engine(self, PATH, self.current_tid)?;
        let mut opened = None;
        let result =
            constructors::class_value::construct(self, &[CLASS, BASE, PATH], |e, id, owner| {
                match owner {
                    CLASS => {
                        constructors::loader::initialize(e, id, Some(&Value::Reference(parent)))
                    }
                    BASE => {
                        let set = |e: &mut Engine, name: &str, ty: &str, value: u64| {
                            constructors::assign(e, id, BASE, name, ty, Value::Reference(value))
                        };
                        set(e, "sharedLibraryLoaders", LOADERS, 0)?;
                        classes::initialize_engine(e, OWNER, e.current_tid)?;
                        let (list, dex) = e.construct_installed_list(id, apk, search)?;
                        opened = Some((list, dex));
                        set(e, "pathList", "Ldalvik/system/DexPathList;", list)?;
                        set(e, "sharedLibraryLoadersAfter", LOADERS, 0)?;
                        verification(e, dex, process_data_dir)?;
                        report(e)
                    }
                    PATH => Ok(()), // PathClassLoader.java:70–71 delegates to super.
                    _ => Err(invalid("unexpected application loader owner")),
                }
            });
        match (result, opened) {
            (Ok(loader), Some((_, dex))) => {
                self.remember_apk_loader(loader, dex, apk, process_data_dir, search)?;
                Ok((loader, dex))
            }
            (Err(error), dex) => {
                if let Some((list, dex)) = dex {
                    self.java_instances.discard_unpublished(list);
                    self.close_apk_dex(dex)?;
                }
                Err(error)
            }
            _ => Err(invalid("missing application loader result")),
        }
    }
}

// BaseDexClassLoader.findLibrary delegates to the live pathList. Only
// exact PathClassLoader has the Runtime.loadLibrary0 soname fallback here.
pub(in crate::java) fn library_filename(
    e: &mut Engine,
    loader: u64,
    name: u64,
) -> Result<u64, Error> {
    let receiver = e
        .java_instances
        .values
        .get(&loader)
        .filter(|o| o.class == PATH && o.construction == super::instances::Construction::Complete)
        .ok_or_else(|| {
            Error::JavaLinkingUnavailable("unsupported application loader override".into())
        })?;
    let Some(&Value::Reference(list)) = receiver.fields.get(&(
        BASE.into(),
        "pathList".into(),
        "Ldalvik/system/DexPathList;".into(),
    )) else {
        return Err(invalid("missing application loader path list"));
    };
    let path = super::lookup::find_library(e, list, name)?;
    if path == 0 {
        crate::java::system_methods::map_name(e, name)
    } else {
        Ok(path)
    }
}

/// Check the live class path for new resolutions. Mirrors of classes that
/// were already defined retain their loader even if this path changes.
pub(in crate::java) fn check_source(e: &Engine, loader: u64, dex: u64) -> Result<(), Error> {
    use super::{arrays, instances::Construction, path_element};
    let field = |id: u64, class: &str, owner: &str, name: &str, ty: &str| {
        let obj = e
            .java_instances
            .values
            .get(&id)
            .filter(|o| o.class == class && o.construction == Construction::Complete)
            .ok_or_else(|| invalid("invalid application class path object"))?;
        match obj.fields.get(&(owner.into(), name.into(), ty.into())) {
            Some(Value::Reference(value)) if *value != 0 => Ok(*value),
            _ => Err(invalid("invalid application class path field")),
        }
    };
    let list = field(
        loader,
        PATH,
        BASE,
        "pathList",
        "Ldalvik/system/DexPathList;",
    )?;
    let context = field(
        list,
        OWNER,
        OWNER,
        "definingContext",
        "Ljava/lang/ClassLoader;",
    )?;
    let ty = "[Ldalvik/system/DexPathList$Element;";
    let elements = field(list, OWNER, OWNER, "dexElements", ty)?;
    if context != loader
        || arrays::descriptor(e, elements) != Some(ty)
        || arrays::length(e, elements)? != 1
    {
        return Err(invalid("changed application class path"));
    }
    let element = arrays::get_reference(e, elements, 0)?;
    let class = path_element::RESOURCE;
    if field(element, class, class, "dexFile", "Ldalvik/system/DexFile;")? != dex {
        return Err(invalid(
            "application class path no longer refers to bound DexFile",
        ));
    }
    Ok(())
}
