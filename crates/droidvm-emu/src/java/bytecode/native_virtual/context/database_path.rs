//! Android 16 ContextImpl.java:349–351,525–531,808–845,1041–1079,
//! 3335–3355,3764–3773. All path operations stay in the guest VFS.
use super::{
    cache_dir, fields, read_ref, throwable, Engine, Error, MemberReference, Operand, Register,
    FILE, IMPL, PKG,
};
use crate::java::{bootstrap::log, classes, file, instances, monitor};
use crate::strings;
const STRING: &str = "Ljava/lang/String;";
const SLASH: u16 = b'/' as u16;

fn child(e: &mut Engine, dir: u64, name: u64) -> Result<u64, Error> {
    let id = instances::allocate(e, IMPL, FILE)?;
    file::initialize_child(e, id, dir, name)?;
    Ok(id)
}

// Android 16 ErrnoException.java:59–65, SHA-256
// 05ca762b6dd861965d98a55e1a994049e617ecf5656353cc8b405e2bbf25dfac.
// Bionic libc/private/bionic_errdefs.h:40,58,68,74, SHA-256
// 20adad662c5df1b785d28396b96b7509e1179a45d4c8957c5211682fb077e050.
fn warn(e: &mut Engine, path: &[u16], errno: u32) -> Result<(), Error> {
    let error = match errno {
        2 => "ENOENT (No such file or directory)",
        20 => "ENOTDIR (Not a directory)",
        30 => "EROFS (Read-only file system)",
        36 => "ENAMETOOLONG (File name too long)",
        _ => {
            return Err(Error::JavaLinkingUnavailable(format!(
                "unmodeled mkdir errno {errno}"
            )))
        }
    };
    classes::initialize_engine(e, "android/util/Log", e.current_tid)?;
    let tag = e.new_string("ContextImpl")?;
    let mut text: Vec<_> = "Failed to ensure ".encode_utf16().collect();
    text.extend_from_slice(path);
    text.extend(format!(": mkdir failed: {error}").encode_utf16());
    let message = e.new_utf16_string(&text)?;
    log::invoke(e, "w", tag, message, None)?;
    Ok(())
}

fn ensure(e: &mut Engine, dir: u64, absolute: bool) -> Result<(), Error> {
    let method = if absolute { "isDirectory" } else { "exists" };
    if file::access::check(e, dir, method)? {
        return Ok(());
    }
    let path = strings::contents(e, file::path(e, dir)?)?;
    // File.mkdir returns false for invalid or empty paths. In particular,
    // "/name" constructs an empty parent and resolves the child against "/".
    if absolute && (path.is_empty() || path.contains(&0)) {
        return Ok(());
    }
    let bytes = strings::encode_art_utf8(&path);
    // Both creation paths set permissions to 0771 only on a new directory.
    if let Err(errno) = crate::files::mkdir_path(e, &bytes, 0o771)? {
        if !absolute && errno != 17 {
            warn(e, &path, errno)?;
        }
    }
    Ok(())
}

fn create(e: &mut Engine, ctx: u64, pkg: u64) -> Result<u64, Error> {
    let package = if pkg == 0 {
        0
    } else {
        read_ref(e, pkg, PKG, "mPackageName", STRING)?
    };
    let system = pkg == 0
        || (package != 0
            && strings::contents(e, package)?
                .iter()
                .copied()
                .eq("android".encode_utf16()));
    if system {
        let name = e.new_string("/data/system")?;
        return child(e, 0, name);
    }
    let data = cache_dir::data_dir(e, ctx, pkg)?;
    if data == 0 {
        let mut text: Vec<_> = "No data directory found for package "
            .encode_utf16()
            .collect();
        if package == 0 {
            text.extend("null".encode_utf16());
        } else {
            text.extend_from_slice(&strings::contents(e, package)?);
        }
        let message = e.new_utf16_string(&text)?;
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/lang/RuntimeException", message)?,
        });
    }
    let name = e.new_string("databases")?;
    child(e, data, name)
}

fn directory(e: &mut Engine, ctx: u64, pkg: u64) -> Result<u64, Error> {
    let lock = read_ref(e, ctx, IMPL, "mDatabasesDirLock", "Ljava/lang/Object;")?;
    monitor::synchronized(e, lock, |e| {
        let mut dir = read_ref(e, ctx, IMPL, "mDatabasesDir", FILE)?;
        if dir == 0 {
            dir = create(e, ctx, pkg)?;
            let slot = MemberReference {
                owner: format!("L{IMPL};"),
                name: "mDatabasesDir".into(),
                descriptor: FILE.into(),
            };
            fields::write_instance(
                e,
                IMPL,
                "getDatabasesDir",
                &slot,
                2,
                ctx,
                Operand::Reference(dir),
            )?;
        }
        ensure(e, dir, false)?;
        Ok(dir)
    })
}

pub(super) fn get(e: &mut Engine, ctx: u64, pkg: u64, args: &[Register]) -> Result<u64, Error> {
    let name = match *args {
        [Register::Reference(0) | Register::Word(0)] => {
            let message="Attempt to invoke virtual method 'char java.lang.String.charAt(int)' on a null object reference";
            return Err(Error::UncaughtJavaException {
                object: throwable::null_with_message(e, message)?,
            });
        }
        [Register::Reference(id)] => id,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "getDatabasePath requires a String".into(),
            ))
        }
    };
    let units = strings::contents(e, name)?;
    if units.is_empty() {
        return Err(Error::UncaughtJavaException {
            object: throwable::construct(
                e,
                "java/lang/StringIndexOutOfBoundsException",
                throwable::Message::Text("length=0; index=0"),
            )?,
        });
    }
    if units[0] == SLASH {
        let last = units.iter().rposition(|&unit| unit == SLASH).unwrap();
        let parent = e.new_utf16_string(&units[..last])?;
        let dir = child(e, 0, parent)?;
        let leaf = e.new_utf16_string(&units[last..])?;
        let result = child(e, dir, leaf)?;
        ensure(e, dir, true)?;
        return Ok(result);
    }
    let dir = directory(e, ctx, pkg)?;
    if units.contains(&SLASH) {
        let mut text: Vec<_> = "File ".encode_utf16().collect();
        text.extend_from_slice(&units);
        text.extend(" contains a path separator".encode_utf16());
        let message = e.new_utf16_string(&text)?;
        return Err(Error::UncaughtJavaException {
            object: throwable::from_reference(e, "java/lang/IllegalArgumentException", message)?,
        });
    }
    child(e, dir, name)
}
