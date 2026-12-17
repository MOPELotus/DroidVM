//! DexPathList.java:372–425, successful single-archive branch only.
use super::{
    array_list, arrays, classes, file, invalid, path_element, split, Engine, Error, OWNER,
};

impl Engine {
    /// Construct an `Element[]` and return it with its open `DexFile`. The caller
    /// owns the unbound `DexFile` and must close it if loader setup fails.
    pub fn open_installed_apk_elements_without_oat(
        &mut self,
        path: &str,
    ) -> Result<(u64, u64), Error> {
        if path.contains(':')
            || !path
                .rsplit_once('.')
                .is_some_and(|(_, ext)| ext.eq_ignore_ascii_case("apk"))
        {
            return Err(invalid("expected a single APK path"));
        }
        self.require_mounted_apk(path)?;
        classes::initialize_engine(self, OWNER, self.current_tid)?;
        let name = self.new_string(path)?;
        let paths = split(self, name, false)?;
        let [entry] = array_list::contents(self, paths)?[..] else {
            return Err(invalid("expected one archive file"));
        };
        if !file::access::check(self, entry, "isFile")?
            || file::access::check(self, entry, "canWrite")?
            || !file::access::check(self, entry, "canRead")?
        {
            return Err(invalid("expected a readable, read-only APK"));
        }
        let absolute = file::absolute(self, entry)?;
        let elements = arrays::allocate(self, OWNER, "[Ldalvik/system/DexPathList$Element;", 1)?;
        let dex = self.open_named_apk_dex(path, Some(absolute))?;
        let result = (|| {
            classes::initialize_engine(self, path_element::RESOURCE, self.current_tid)?;
            let element = path_element::resource(self, None, dex, entry)?;
            arrays::put_reference(self, elements, 0, element)?;
            Ok((elements, dex))
        })();
        if result.is_err() {
            self.close_apk_dex(dex)?;
        }
        result
    }
}
