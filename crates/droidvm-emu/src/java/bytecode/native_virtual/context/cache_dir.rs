//! Android 16 ContextImpl.java:370–372,812–846,920–927,3335–3355.
//! Only existing guest cache directories are supported. Creating one also
//! needs ownership, mode and cache-inode xattr operations.
use super::{fields, read_ref, Engine, Error, MemberReference, Operand, FILE, IMPL, PKG};
use crate::java::{classes, file, instances, monitor};
use crate::syscall::{newfstatat, stat::Node};

fn slot(name: &str, ty: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{IMPL};"),
        name: name.into(),
        descriptor: ty.into(),
    }
}

pub(super) fn data_dir(e: &mut Engine, ctx: u64, pkg: u64) -> Result<u64, Error> {
    let Operand::Word(flags) = fields::read_instance(e, IMPL, &slot("mFlags", "I"), 0, ctx)? else {
        return Err(Error::InvalidJavaField("mFlags".into()));
    };
    let key = if flags & 0x10 != 0 {
        "mCredentialProtectedDataDirFile"
    } else if flags & 8 != 0 {
        "mDeviceProtectedDataDirFile"
    } else {
        "mDataDirFile"
    };
    read_ref(e, pkg, PKG, key, FILE)
}

fn create(e: &mut Engine, ctx: u64, pkg: u64) -> Result<u64, Error> {
    let data = data_dir(e, ctx, pkg)?;
    if data == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "missing cache data directory".into(),
        ));
    }
    let child = instances::allocate(e, IMPL, FILE)?;
    let name = e.new_string("cache")?;
    file::initialize_child(e, child, data, name)?;
    fields::write_instance(
        e,
        IMPL,
        "getCacheDir",
        &slot("mCacheDir", FILE),
        2,
        ctx,
        Operand::Reference(child),
    )?;
    Ok(child)
}

pub(super) fn get(e: &mut Engine, ctx: u64, pkg: u64) -> Result<u64, Error> {
    let lock = read_ref(e, ctx, IMPL, "mCacheDirLock", "Ljava/lang/Object;")?;
    monitor::synchronized(e, lock, |e| {
        let id = match read_ref(e, ctx, IMPL, "mCacheDir", FILE)? {
            0 => create(e, ctx, pkg)?,
            cached => cached,
        };
        // getCacheAppGid(myUid()) precedes the existence check. The gid is
        // only used by chown on the unsupported directory creation branch.
        classes::initialize_engine(e, "android/os/Process", e.current_tid)?;
        crate::java::bootstrap::process::invoke(e, "myUid", &[])?;
        classes::initialize_engine(e, "android/os/UserHandle", e.current_tid)?;
        let path = crate::strings::contents(e, file::path(e, id)?)?;
        if file::access::is_invalid(e, id, &path)? || !path.starts_with(&[u16::from(b'/')]) {
            return Err(Error::InvalidJavaObject("invalid cache path".into()));
        }
        if !matches!(
            newfstatat::node(e, &crate::strings::encode_art_utf8(&path))?,
            Some(Node::Directory { .. })
        ) {
            return Err(Error::JavaLinkingUnavailable(
                "expected existing guest cache directory".into(),
            ));
        }
        Ok(id)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{application, constructors::assign, values::Value};

    #[test]
    fn selection_requires_existing_directory_and_caches_per_context() {
        for (flags, key) in [
            (0, "mDataDirFile"),
            (8, "mDeviceProtectedDataDirFile"),
            (16, "mCredentialProtectedDataDirFile"),
        ] {
            let (mut e, _, pkg, _, _, ctx) = application::context_fixture();
            let data = e.new_string("/data/app").unwrap();
            let dir = instances::allocate(&mut e, PKG, FILE).unwrap();
            file::initialize(&mut e, dir, data).unwrap();
            assign(&mut e, pkg, PKG, key, FILE, Value::Reference(dir)).unwrap();
            assign(&mut e, ctx, IMPL, "mFlags", "I", Value::Int(flags)).unwrap();
            assert!(get(&mut e, ctx, pkg).is_err());
            let cached = read_ref(&mut e, ctx, IMPL, "mCacheDir", FILE).unwrap();
            assert_ne!(cached, 0);
            e.mount_writable(b"/data/app/cache").unwrap();
            assert_eq!(get(&mut e, ctx, pkg).unwrap(), cached);
            assert_eq!(get(&mut e, ctx, pkg).unwrap(), cached);
        }
    }
}
