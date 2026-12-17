//! Android 16 DexPathList.java:132–190. Single installed APK, no optimized
//! directory, no trusted-Dex flag. This never publishes a class loader.
use super::{
    array_list, classes, constructors, instances, invalid, native_elements, split, Engine, Error,
    Value, ELEMENTS, OWNER,
};
use crate::java::{assignability, system_clock::SYSTEM, system_methods};

const LOADER: &str = "Ljava/lang/ClassLoader;";
const LIST: &str = "Ljava/util/List;";

fn native_paths(e: &mut Engine, search: Option<&str>) -> Result<(u64, u64, u64), Error> {
    let search = search.map(|s| e.new_string(s)).transpose()?.unwrap_or(0);
    let app = split(e, search, false)?;
    classes::initialize_engine(e, SYSTEM, e.current_tid)?;
    let key = e.new_string("java.library.path")?;
    let property = system_methods::get_property(e, key, 0)?;
    let system = split(e, property, true)?;
    // getAllNativeLibraryDirectories creates a temporary shallow copy.
    let mut all = array_list::contents(e, app)?;
    all.extend(array_list::contents(e, system)?);
    Ok((app, system, native_elements(e, all)?))
}

impl Engine {
    /// Build an unbound Java path list for a completed defining loader.
    /// The caller owns the returned open `DexFile` and its lifetime.
    pub fn open_installed_dex_path_list_without_oat(
        &mut self,
        loader: u64,
        path: &str,
        search: Option<&str>,
    ) -> Result<(u64, u64), Error> {
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        if loader == 0 {
            return Err(Error::UncaughtJavaException {
                object: constructors::throwable::null_with_message(
                    self,
                    "definingContext == null",
                )?,
            });
        }
        if !self
            .java_instances
            .values
            .get(&loader)
            .is_some_and(|o| o.construction == instances::Construction::Complete)
            || !assignability::reference(self, loader, LOADER)?
        {
            return Err(invalid("expected a constructed defining class loader"));
        }
        self.construct_installed_list(loader, path, search)
    }

    // The ClassLoader superclass has completed when BaseDexClassLoader
    // passes its own (still constructing) receiver as definingContext.
    pub(super) fn construct_installed_list(
        &mut self,
        loader: u64,
        path: &str,
        search: Option<&str>,
    ) -> Result<(u64, u64), Error> {
        let mut opened = None;
        let result = constructors::class_value::construct(self, &[OWNER], |e, id, owner| {
            let set = |e: &mut Engine, name: &str, ty: &str, value: u64| {
                constructors::assign(e, id, owner, name, ty, Value::Reference(value))
            };
            set(e, "definingContext", LOADER, loader)?;
            let (elements, dex) = e.open_installed_apk_elements_without_oat(path)?;
            opened = Some(dex);
            set(
                e,
                "dexElements",
                "[Ldalvik/system/DexPathList$Element;",
                elements,
            )?;
            let (app, system, native) = native_paths(e, search)?;
            set(e, "nativeLibraryDirectories", LIST, app)?;
            set(e, "systemNativeLibraryDirectories", LIST, system)?;
            set(e, "nativeLibraryPathElements", ELEMENTS, native)?;
            set(
                e,
                "dexElementsSuppressedExceptions",
                "[Ljava/io/IOException;",
                0,
            )
        });
        match (result, opened) {
            (Ok(list), Some(dex)) => Ok((list, dex)),
            (Err(error), dex) => {
                if let Some(dex) = dex {
                    self.close_apk_dex(dex)?;
                }
                Err(error)
            }
            _ => Err(invalid("missing DexPathList constructor result")),
        }
    }
}
