//! Android 16 StringBlock.java:110–135,195–198. Plain strings only.
use super::{assign, get, invalid, live, monitor, Engine, Error, Value, BLOCK};
use crate::java::{arrays, bootstrap::new_default, sparse_strings};

const DENSE: &str = "[Ljava/lang/CharSequence;";
const SPARSE: &str = "Landroid/util/SparseArray;";

enum Cache {
    Dense(u64),
    Sparse(u64),
}

fn cache(e: &mut Engine, block: u64, count: usize) -> Result<Cache, Error> {
    let (Value::Reference(dense), Value::Reference(sparse)) = (
        get(e, block, BLOCK, "mStrings", DENSE)?,
        get(e, block, BLOCK, "mSparseStrings", SPARSE)?,
    ) else {
        return Err(invalid());
    };
    if dense != 0 {
        if sparse != 0 || arrays::length(e, dense)? != count {
            return Err(invalid());
        }
        return Ok(Cache::Dense(dense));
    }
    if sparse != 0 {
        return Ok(Cache::Sparse(sparse));
    }
    if count > 250 && get(e, block, BLOCK, "mUseSparse", "Z")? == Value::Boolean(true) {
        let id = new_default(e, BLOCK, SPARSE)?;
        assign(
            e,
            block,
            BLOCK,
            "mSparseStrings",
            SPARSE,
            Value::Reference(id),
        )?;
        Ok(Cache::Sparse(id))
    } else {
        let id = arrays::allocate(
            e,
            BLOCK,
            DENSE,
            i32::try_from(count).map_err(|_| invalid())?,
        )?;
        assign(e, block, BLOCK, "mStrings", DENSE, Value::Reference(id))?;
        Ok(Cache::Dense(id))
    }
}

impl Engine {
    /// Read an unstyled string using the live asset's own managed cache.
    pub fn resource_asset_string(&mut self, asset: u64, index: u32) -> Result<u64, Error> {
        monitor::synchronized(self, asset, |e| {
            let asset = live(e, asset)?.clone();
            monitor::synchronized(e, asset.block, |e| {
                let table = asset.table.directory();
                let text = table
                    .plain_string(index)
                    .map_err(|err| Error::DeviceProfile(err.to_string()))?;
                pooled(e, asset.block, table.strings.len(), index, text)
            })
        })
    }
}

pub(super) fn pooled(
    e: &mut Engine,
    block: u64,
    count: usize,
    index: u32,
    text: &str,
) -> Result<u64, Error> {
    let key = i32::try_from(index).map_err(|_| invalid())?;
    let cache = cache(e, block, count)?;
    let old = match cache {
        Cache::Dense(id) => arrays::get_reference(e, id, key)?,
        Cache::Sparse(id) => sparse_strings::get(e, id, key)?,
    };
    if old != 0 {
        return Ok(old);
    }
    let string = e.new_string(text)?;
    match cache {
        Cache::Dense(id) => arrays::put_reference(e, id, key, string)?,
        Cache::Sparse(id) => sparse_strings::put(e, id, key, string)?,
    }
    Ok(string)
}

#[test]
fn default_cache_switches_after_250_entries() {
    let mut e = Engine::new().unwrap();
    for n in [250, 251] {
        let block = super::construct(&mut e, &[BLOCK], |e, id, c| {
            assign(e, id, c, "mUseSparse", "Z", Value::Boolean(true))
        })
        .unwrap();
        match cache(&mut e, block, n).unwrap() {
            Cache::Dense(id) => {
                assert_eq!(n, 250);
                assert_eq!(arrays::length(&e, id).unwrap(), n);
            }
            Cache::Sparse(id) => {
                assert_eq!(n, 251);
                assert_eq!(sparse_strings::get(&e, id, 0).unwrap(), 0);
            }
        }
    }
}
