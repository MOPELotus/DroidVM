//! Android 16 libcore initialization of `File`, `UnixFileSystem` and `ExpiringCache`.
use crate::java::{
    classes::{self, State},
    instances::{Construction, Instance},
    values::Value,
};
use crate::{strings, Engine};

const FILE: &str = "java/io/File";
const UNIX: &str = "java/io/UnixFileSystem";
const CACHE: &str = "java/io/ExpiringCache";
const CACHE_TYPE: &str = "Ljava/io/ExpiringCache;";
const CACHE_MAP: &str = "java/io/ExpiringCache$1";
const HASH_MAP: &str = "java/util/HashMap";
const LINKED: &str = "java/util/LinkedHashMap";
const UNSAFE: &str = "jdk/internal/misc/Unsafe";
const UNSAFE_TYPE: &str = "Ljdk/internal/misc/Unsafe;";
const STRING: &str = "Ljava/lang/String;";

fn reference(value: &Value) -> u64 {
    let Value::Reference(id) = value else {
        panic!("expected reference");
    };
    assert_ne!(*id, 0);
    *id
}

fn text(e: &Engine, value: &Value) -> String {
    String::from_utf16(&strings::contents(e, reference(value)).unwrap()).unwrap()
}

fn completed<'a>(e: &'a Engine, id: u64, class: &str) -> &'a Instance {
    let instance = &e.java_instances.values[&id];
    assert_eq!(instance.class, class);
    assert_eq!(instance.construction, Construction::Complete);
    assert!(instance.constructed_owners.contains(class));
    assert!(instance.constructed_owners.contains("java/lang/Object"));
    instance
}

fn check_cache(e: &Engine, id: u64) -> u64 {
    let cache = completed(e, id, CACHE);
    let get = |name: &str, ty: &str| &cache.fields[&(CACHE.into(), name.into(), ty.into())];
    assert_eq!(get("millisUntilExpiration", "J"), &Value::Long(30_000));
    assert_eq!(get("queryCount", "I"), &Value::Int(0));
    assert_eq!(get("queryOverflow", "I"), &Value::Int(300));
    assert_eq!(get("MAX_ENTRIES", "I"), &Value::Int(200));

    let map_id = reference(get("map", "Ljava/util/Map;"));
    let map = completed(e, map_id, CACHE_MAP);
    let field =
        |owner: &str, name: &str, ty: &str| &map.fields[&(owner.into(), name.into(), ty.into())];
    assert_eq!(
        field(CACHE_MAP, "this$0", CACHE_TYPE),
        &Value::Reference(id)
    );
    assert_eq!(
        field(HASH_MAP, "loadFactor", "F"),
        &Value::FloatBits(0.75_f32.to_bits())
    );
    assert_eq!(
        field(HASH_MAP, "table", "[Ljava/util/HashMap$Node;"),
        &Value::Reference(0)
    );
    assert_eq!(field(HASH_MAP, "threshold", "I"), &Value::Int(0));
    assert_eq!(field(HASH_MAP, "size", "I"), &Value::Int(0));
    assert_eq!(field(LINKED, "accessOrder", "Z"), &Value::Boolean(false));
    assert_eq!(field(LINKED, "putMode", "I"), &Value::Int(0));
    map_id
}

fn check_graph(e: &Engine) -> [u64; 5] {
    assert_eq!(e.java_methods.initialization_depth, 0);
    for owner in [
        FILE,
        "java/io/DefaultFileSystem",
        "java/io/FileSystem",
        UNIX,
        UNSAFE,
        CACHE,
        CACHE_MAP,
        LINKED,
        HASH_MAP,
    ] {
        assert_eq!(
            e.java_methods.classes[owner].state,
            State::Initialized,
            "{owner}"
        );
    }
    let file = &e.java_methods.classes[FILE].fields;
    let get = |name: &str, ty: &str| &file[&(name.into(), ty.into())];
    assert_eq!(get("separatorChar", "C"), &Value::Char(u16::from(b'/')));
    assert_eq!(get("pathSeparatorChar", "C"), &Value::Char(u16::from(b':')));
    assert_eq!(text(e, get("separator", STRING)), "/");
    assert_eq!(text(e, get("pathSeparator", STRING)), ":");
    assert_eq!(get("PATH_OFFSET", "J"), &Value::Long(12));
    assert_eq!(get("PREFIX_LENGTH_OFFSET", "J"), &Value::Long(20));
    let singleton = get("UNSAFE", UNSAFE_TYPE);
    completed(e, reference(singleton), UNSAFE);
    for name in ["THE_ONE", "theUnsafe"] {
        assert_eq!(
            singleton,
            &e.java_methods.classes[UNSAFE].fields[&(name.into(), UNSAFE_TYPE.into())]
        );
    }

    let fs = reference(get("fs", "Ljava/io/FileSystem;"));
    let unix = completed(e, fs, UNIX);
    let field = |name: &str, ty: &str| &unix.fields[&(UNIX.into(), name.into(), ty.into())];
    assert_eq!(field("slash", "C"), get("separatorChar", "C"));
    assert_eq!(field("colon", "C"), get("pathSeparatorChar", "C"));
    assert_eq!(text(e, field("javaHome", STRING)), "/runtime");
    assert_eq!(text(e, field("userDir", STRING)), "/guest");

    // Construction is unconditional, even with both canonical caches disabled.
    let cache = reference(field("cache", CACHE_TYPE));
    let prefix = reference(field("javaHomePrefixCache", CACHE_TYPE));
    assert_ne!(cache, prefix);
    let map = check_cache(e, cache);
    let prefix_map = check_cache(e, prefix);
    assert_ne!(map, prefix_map);
    [fs, cache, prefix, map, prefix_map]
}

fn check_initialization(first: &str) {
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties("/guest", Some("/runtime"), None, None)
        .unwrap();
    classes::initialize_engine(&mut e, first, 1).unwrap();
    let initial = check_graph(&e);
    let cursor = e.objects.next;
    let statics = e.java_methods.classes[FILE].fields.clone();
    for name in [FILE, UNIX] {
        classes::initialize_engine(&mut e, name, 1).unwrap();
    }
    assert_eq!(e.objects.next, cursor);
    assert_eq!(e.java_methods.classes[FILE].fields, statics);
    assert_eq!(check_graph(&e), initial);
}

#[test]
fn file_initializes_its_unix_provider_and_two_independent_caches_once() {
    check_initialization(FILE);
}

#[test]
fn unix_init_ids_initializes_file_while_the_provider_is_initializing() {
    // UnixFileSystem.initIDs resolves File.path, which triggers File.<clinit>.
    // The nested request for the same provider must finish on this thread.
    check_initialization(UNIX);
}
