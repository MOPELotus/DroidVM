//! File.<clinit>, DefaultFileSystem.getFileSystem and UnixFileSystem.initIDs.
use crate::{
    java::{
        classes, constructors, field_ids,
        fields::{self, Operand},
    },
    Engine, Error,
};
use droidvm_apk::dex::MemberReference;

const FILE: &str = "java/io/File";

pub(super) fn init_ids(e: &mut Engine) -> Result<(), Error> {
    super::file_offsets::offsets(e)?;
    field_ids::init_file_path(e)
}

fn store(
    e: &mut Engine,
    name: &str,
    descriptor: &str,
    kind: u8,
    value: Operand,
) -> Result<(), Error> {
    let target = MemberReference {
        owner: "Ljava/io/File;".into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    fields::write(e, FILE, "<clinit>", &target, kind, value)
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let (home, dir) = e
        .java_file_directories()
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(FILE.into()))?;
    let (home, dir) = (home.to_owned(), dir.to_owned());
    classes::initialize_engine(e, "java/io/DefaultFileSystem", e.current_tid)?;
    let home = e.new_string(&home)?;
    let dir = e.new_string(&dir)?;
    let fs = constructors::file::unix(e, home, dir)?;
    store(e, "fs", "Ljava/io/FileSystem;", 2, Operand::Reference(fs))?;
    for (name, separator) in [("separator", '/'), ("pathSeparator", ':')] {
        store(
            e,
            &format!("{name}Char"),
            "C",
            5,
            Operand::Word(separator as u32),
        )?;
        let text = e.new_string(&separator.to_string())?;
        store(e, name, "Ljava/lang/String;", 2, Operand::Reference(text))?;
    }
    let singleton = super::unsafe_singleton::get(e, FILE)?;
    let (path, prefix) = super::file_offsets::offsets(e)?;
    store(e, "PATH_OFFSET", "J", 1, Operand::Wide(path))?;
    store(e, "PREFIX_LENGTH_OFFSET", "J", 1, Operand::Wide(prefix))?;
    store(
        e,
        "UNSAFE",
        "Ljdk/internal/misc/Unsafe;",
        2,
        Operand::Reference(singleton),
    )
}
