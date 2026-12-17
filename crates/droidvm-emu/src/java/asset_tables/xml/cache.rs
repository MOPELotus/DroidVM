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

const RESOURCE: &str = "android/content/res/Resources";
const TYPED: &str = "android/util/TypedValue";
const VALUE: &str = "Landroid/util/TypedValue;";

// Resources.java:1365–1391,2563–2577. Only hold the temporary-value
// monitor while borrowing or returning the slot, including on failure.
pub(in crate::java) fn open(e: &mut Engine, wrapper: u64, res: u32) -> Result<u64, Error> {
    let lock = reference(e, wrapper, RESOURCE, "mTmpValueLock", "Ljava/lang/Object;")?;
    let tmp = monitor::synchronized(e, lock, |e| {
        let Value::Reference(id) = get(e, wrapper, RESOURCE, "mTmpValue", VALUE)? else {
            return Err(invalid());
        };
        if id != 0 {
            assign(
                e,
                wrapper,
                RESOURCE,
                "mTmpValue",
                VALUE,
                Value::Reference(0),
            )?;
        }
        Ok(id)
    })?;
    let value = if tmp == 0 {
        crate::java::bootstrap::new_default(e, RESOURCE, VALUE)?
    } else {
        tmp
    };
    let result = load(e, wrapper, res, value);
    monitor::synchronized(e, lock, |e| {
        if get(e, wrapper, RESOURCE, "mTmpValue", VALUE)? == Value::Reference(0) {
            assign(
                e,
                wrapper,
                RESOURCE,
                "mTmpValue",
                VALUE,
                Value::Reference(value),
            )?;
        }
        Ok(())
    })?;
    result
}

fn missing(e: &mut Engine, res: u32, kind: Option<i32>) -> Result<u64, Error> {
    use crate::java::constructors::throwable;
    let text = match kind {
        Some(kind) => format!("Resource ID #0x{res:x} type #0x{kind:x} is not valid"),
        None => format!("Resource ID #0x{res:x}"),
    };
    let object = throwable::construct_native(
        e,
        throwable::RESOURCE_NOT_FOUND,
        throwable::Message::Text(&text),
    )?;
    Err(Error::UncaughtJavaException { object })
}

// android_util_AssetManager.cpp:618–640 and ResourcesImpl.java:1372–1379.
// A string resource can resolve to ordinary text rather than an archive
// entry. Preserve the native lookup exception as the Java wrapper's cause.
fn missing_file(e: &mut Engine, res: u32, file: &str) -> Result<u64, Error> {
    use crate::java::constructors::throwable;
    let cause = throwable::construct_native(
        e,
        "java/io/FileNotFoundException",
        throwable::Message::Text(file),
    )?;
    let text = format!("File {file} from xml type xml resource ID #0x{res:x}");
    let object = throwable::construct_native(
        e,
        throwable::RESOURCE_NOT_FOUND,
        throwable::Message::Text(&text),
    )?;
    monitor::synchronized(e, object, |e| {
        assign(
            e,
            object,
            "java/lang/Throwable",
            "cause",
            "Ljava/lang/Throwable;",
            Value::Reference(cause),
        )
    })?;
    Err(Error::UncaughtJavaException { object })
}

// ResourcesImpl.java:280–286,1340–1375.
fn load(e: &mut Engine, wrapper: u64, res: u32, value: u64) -> Result<u64, Error> {
    if !e.xml_value(wrapper, res, value)? {
        return missing(e, res, None);
    }
    let Value::Int(kind) = get(e, value, TYPED, "type", "I")? else {
        return Err(invalid());
    };
    if kind != 3 {
        return missing(e, res, Some(kind));
    }
    let path = reference(e, value, TYPED, "string", "Ljava/lang/CharSequence;")?;
    let implementation = reference(
        e,
        wrapper,
        "android/content/res/Resources",
        "mResourcesImpl",
        "Landroid/content/res/ResourcesImpl;",
    )?;
    let manager = reference(e, implementation, IMPL, "mAssets", MANAGER)?;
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
        let file =
            String::from_utf16(&crate::strings::contents(e, path)?).map_err(|_| invalid())?;
        if !e
            .java_methods
            .archive
            .as_ref()
            .ok_or_else(invalid)?
            .has_asset(&file)
        {
            return missing_file(e, res, &file);
        }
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

#[test]
fn missing_asset_preserves_the_native_cause() {
    use crate::java::constructors::throwable;
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let Err(Error::UncaughtJavaException { object }) = missing_file(&mut e, 0x7f01_0000, "title")
    else {
        panic!()
    };
    let Value::Reference(cause) = e.java_instances.values[&object].fields[&(
        "java/lang/Throwable".into(),
        "cause".into(),
        "Ljava/lang/Throwable;".into(),
    )] else {
        panic!()
    };
    for (id, class, text) in [
        (
            object,
            throwable::RESOURCE_NOT_FOUND,
            "File title from xml type xml resource ID #0x7f010000",
        ),
        (cause, "java/io/FileNotFoundException", "title"),
    ] {
        assert_eq!(e.java_instances.values[&id].class, class);
        let message = throwable::message(&mut e, id).unwrap();
        assert_eq!(
            crate::strings::contents(&e, message).unwrap().as_ref(),
            text.encode_utf16().collect::<Vec<_>>()
        );
    }
}

#[test]
fn failed_lookup_returns_the_borrowed_typed_value() {
    use crate::java::bootstrap::new_default;
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let value = new_default(&mut e, RESOURCE, VALUE).unwrap();
    let lock = new_default(&mut e, RESOURCE, "Ljava/lang/Object;").unwrap();
    let wrapper = construct(&mut e, &[RESOURCE], |e, id, c| {
        assign(
            e,
            id,
            c,
            "mTmpValueLock",
            "Ljava/lang/Object;",
            Value::Reference(lock),
        )?;
        assign(e, id, c, "mTmpValue", VALUE, Value::Reference(value))
    })
    .unwrap();
    assert!(open(&mut e, wrapper, 0).is_err());
    assert_eq!(
        reference(&e, wrapper, RESOURCE, "mTmpValue", VALUE).unwrap(),
        value
    );
    assign(
        &mut e,
        wrapper,
        RESOURCE,
        "mTmpValue",
        VALUE,
        Value::Reference(0),
    )
    .unwrap();
    assert!(open(&mut e, wrapper, 0).is_err());
    let next = reference(&e, wrapper, RESOURCE, "mTmpValue", VALUE).unwrap();
    assert_ne!(next, value);
    assert_eq!(e.java_instances.values[&next].class, TYPED);
}
