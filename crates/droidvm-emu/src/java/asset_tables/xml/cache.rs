//! Android 16 ResourcesImpl.java:149–156,1340–1375, XmlBlock.java:73–106,
//! 131–146,645–698, AssetManager.java:1224–1243. Cache and parser hold
//! separate references. Native handles are local identifiers only.
use super::{
    arrays, assign, block, construct, get, invalid, monitor, Arc, Cursor, Engine, Error, Value,
    BLOCK, PARSER, TY,
};
use crate::java::atomic;
const IMPL: &str = "android/content/res/ResourcesImpl";
const ASSETS: &str = "android/content/res/AssetManager";
const STRINGS: &str = "android/content/res/StringBlock";
const STRING_T: &str = "Landroid/content/res/StringBlock;";
const MANAGER: &str = "Landroid/content/res/AssetManager;";
const BLOCKS: &str = "[Landroid/content/res/XmlBlock;";

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match get(e, id, owner, name, ty)? {
        Value::Reference(r) if r != 0 => Ok(r),
        _ => Err(invalid()),
    }
}

fn refs(e: &mut Engine, assets: u64, delta: i32) -> Result<(), Error> {
    monitor::synchronized(e, assets, |e| {
        let counter = reference(
            e,
            assets,
            ASSETS,
            "mNumRefs",
            "Ljava/util/concurrent/atomic/AtomicInteger;",
        )?;
        atomic::get_and_add(e, counter, delta)?;
        Ok(())
    })
}

fn count(e: &Engine, id: u64) -> Result<i32, Error> {
    match get(e, id, BLOCK, "mOpenCount", "I")? {
        Value::Int(n) if n > 0 => Ok(n),
        _ => Err(invalid()),
    }
}
fn release(e: &mut Engine, id: u64) -> Result<(), Error> {
    let remaining = count(e, id)? - 1;
    assign(e, id, BLOCK, "mOpenCount", "I", Value::Int(remaining))?;
    if remaining == 0 {
        let pool = reference(e, id, BLOCK, "mStrings", STRING_T)?;
        assign(e, pool, STRINGS, "mOpen", "Z", Value::Boolean(false))?;
        assign(e, pool, STRINGS, "mNative", "J", Value::Long(0))?;
        assign(e, id, BLOCK, "mNative", "J", Value::Long(0))?;
        e.java_methods.asset_tables.xml.documents.remove(&id);
        let assets = reference(e, id, BLOCK, "mAssets", MANAGER)?;
        refs(e, assets, -1)?;
    }
    Ok(())
}

pub(super) fn close(e: &mut Engine, id: u64) -> Result<(), Error> {
    let owner = block(e, id)?;
    monitor::synchronized(e, owner, |e| {
        if get(e, id, PARSER, "mParseState", "J")? != Value::Long(0) {
            e.java_methods
                .asset_tables
                .xml
                .cursors
                .remove(&id)
                .ok_or_else(invalid)?;
            assign(e, id, PARSER, "mParseState", "J", Value::Long(0))?;
            release(e, owner)?;
        }
        Ok(())
    })
}

fn parser(e: &mut Engine, owner: u64) -> Result<u64, Error> {
    monitor::synchronized(e, owner, |e| {
        let updated = count(e, owner)?.checked_add(1).ok_or_else(invalid)?;
        let parser = construct(e, &[PARSER], |e, id, c| {
            assign(e, id, c, "this$0", TY, Value::Reference(owner))?;
            assign(e, id, c, "mBlock", TY, Value::Reference(owner))?;
            assign(e, id, c, "mParseState", "J", Value::Long(id as i64))
        })?;
        assign(e, owner, BLOCK, "mOpenCount", "I", Value::Int(updated))?;
        e.java_methods
            .asset_tables
            .xml
            .cursors
            .insert(parser, Cursor::default());
        Ok(parser)
    })
}

fn new_block(e: &mut Engine, wrapper: u64, res: u32, manager: u64) -> Result<u64, Error> {
    let doc = e.xml_document(wrapper, res)?;
    let owner = construct(e, &[BLOCK], |e, id, c| {
        let pool = construct(e, &[STRINGS], |e, id, c| {
            assign(e, id, c, "mOpen", "Z", Value::Boolean(true))?;
            assign(e, id, c, "mNative", "J", Value::Long(id as i64))
        })?;
        assign(e, id, c, "mStrings", STRING_T, Value::Reference(pool))?;
        assign(e, id, c, "mAssets", MANAGER, Value::Reference(manager))?;
        assign(e, id, c, "mNative", "J", Value::Long(id as i64))?;
        assign(e, id, c, "mOpen", "Z", Value::Boolean(true))?;
        assign(e, id, c, "mOpenCount", "I", Value::Int(1))
    })?;
    e.managed_identity_hash(owner)?;
    refs(e, manager, 1)?;
    e.java_methods
        .asset_tables
        .xml
        .documents
        .insert(owner, Arc::new(doc));
    Ok(owner)
}

pub(in crate::java) fn open(e: &mut Engine, wrapper: u64, res: u32) -> Result<u64, Error> {
    let path = e.static_resource_text(wrapper, res)?;
    let implementation = reference(
        e,
        wrapper,
        "android/content/res/Resources",
        "mResourcesImpl",
        "Landroid/content/res/ResourcesImpl;",
    )?;
    let manager = reference(e, implementation, IMPL, "mAssets", MANAGER)?;
    let value = reference(e, manager, ASSETS, "mValue", "Landroid/util/TypedValue;")?;
    let Value::Int(cookie) = get(e, value, "android/util/TypedValue", "assetCookie", "I")? else {
        return Err(invalid());
    };
    // xml_document restricts the manager to a platform table followed by
    // exactly one bound APK. Framework XML files need their own archive.
    if cookie != 2 {
        return Err(Error::JavaLinkingUnavailable("framework XML".into()));
    }
    let blocks = reference(e, implementation, IMPL, "mCachedXmlBlocks", BLOCKS)?;
    monitor::synchronized(e, blocks, |e| {
        let files = reference(
            e,
            implementation,
            IMPL,
            "mCachedXmlBlockFiles",
            "[Ljava/lang/String;",
        )?;
        let cookies = reference(e, implementation, IMPL, "mCachedXmlBlockCookies", "[I")?;
        let len = i32::try_from(arrays::length(e, blocks)?).map_err(|_| invalid())?;
        for i in 0..len {
            let name = arrays::get_reference(e, files, i)?;
            if name != 0
                && arrays::element(e, cookies, i)?.1 == cookie.to_le_bytes()
                && crate::strings::contents(e, name)? == crate::strings::contents(e, path)?
            {
                return parser(e, arrays::get_reference(e, blocks, i)?);
            }
        }
        let Value::Int(last) = get(e, implementation, IMPL, "mLastCachedXmlBlockIndex", "I")?
        else {
            return Err(invalid());
        };
        if len == 0 || !(-1..len).contains(&last) {
            return Err(invalid());
        }
        let slot = (last + 1) % len;
        let owner = new_block(e, wrapper, res, manager)?;
        assign(
            e,
            implementation,
            IMPL,
            "mLastCachedXmlBlockIndex",
            "I",
            Value::Int(slot),
        )?;
        let old = arrays::get_reference(e, blocks, slot)?;
        if old != 0 {
            monitor::synchronized(e, old, |e| {
                assign(e, old, BLOCK, "mOpen", "Z", Value::Boolean(false))?;
                release(e, old)
            })?;
        }
        arrays::put_element(e, cookies, slot, "[I", &cookie.to_le_bytes())?;
        arrays::put_reference(e, files, slot, path)?;
        arrays::put_reference(e, blocks, slot, owner)?;
        parser(e, owner)
    })
}
