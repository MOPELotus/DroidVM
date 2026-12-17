//! Android 16 Lookup's immutable String constructor to factory mapping.
//! These are VM declarations. No reflection objects, guest pointers, active
//! class initialization or intrinsic execution are implied by this table.
mod decode;
mod encode;
mod units;
use super::Descriptor;
use crate::Error;
pub(super) use decode::decode;
pub(in crate::java) use encode::encode;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::HashMap;
pub(super) use units::{code_points, coded, high_bytes};

const PROFILE: &str = include_str!("../../../../profiles/android-36/string-factories.json");
const BASE: &str = "https://android.googlesource.com/platform/libcore/+/android-16.0.0_r1/";
const STRING: &str = "java/lang/String";
const FACTORY: &str = "java/lang/StringFactory";
const CONSTRUCTOR: &str = "java/lang/reflect/Constructor";
const SOURCES: [(&str, &str, &str); 4] = [
    (
        "java/lang/invoke/MethodHandles",
        "ojluni",
        "65aacd188b87f59ddf6b0e5bc7dee068fbf509811c0086623874d9b117fc820f",
    ),
    (
        STRING,
        "ojluni",
        "8b9fc5d6afa0037715d0a7bb390427c986accaa46eb9f12549ba81e6ce82af83",
    ),
    (
        FACTORY,
        "libart",
        "1123324da8e413fcb347a7ad04bb60733acfc3132f3457b62733547d01e7bd0c",
    ),
    (
        CONSTRUCTOR,
        "ojluni",
        "04ed9265456982c4be90185df8be755af207cdc09ee92297c8d59f87364b6739",
    ),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Factory {
    parameters: Vec<String>,
    pub(super) name: String,
    pub(super) descriptor: String,
    pub(super) access_flags: u32,
    pub(super) constructor_access_flags: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Mapping(HashMap<String, Factory>);

impl Mapping {
    /// The key belongs to the bootstrap `java/lang/String.<init>` only.
    pub(super) fn get(&self, constructor_descriptor: &str) -> Option<&Factory> {
        self.0.get(constructor_descriptor)
    }
}

#[derive(Deserialize)]
struct Profile {
    schema: u32,
    sources: Vec<Value>,
    lookup_owner: String,
    lookup_field: Value,
    lookup_builder: Value,
    constructor_owner: String,
    constructor_name: String,
    factory_owner: String,
    constructor_class: String,
    declarations: Vec<Value>,
    mappings: Vec<Row>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Row {
    parameters: Vec<String>,
    constructor_descriptor: String,
    constructor_access_flags: u32,
    factory_name: String,
    factory_descriptor: String,
    factory_access_flags: u32,
}

fn invalid(detail: &str) -> Error {
    Error::JavaLinkingUnavailable(format!("String factory mapping: {detail}"))
}

fn check_profile(profile: &Profile) -> Result<(), Error> {
    if profile.schema != 1
        || profile.lookup_owner != "java/lang/invoke/MethodHandles$Lookup"
        || profile.constructor_owner != STRING
        || profile.constructor_name != "<init>"
        || profile.factory_owner != FACTORY
        || profile.constructor_class != CONSTRUCTOR
        || profile.lookup_field
            != json!({"name":"STRING_TO_STRING_FACTORY", "descriptor":"Ljava/util/Map;", "access_flags":26})
        || profile.lookup_builder
            != json!({"name":"buildMapping", "descriptor":"()Ljava/util/Map;", "access_flags":10})
    {
        return Err(invalid("unexpected bootstrap owner or Lookup member"));
    }
    if profile.sources.len() != SOURCES.len()
        || !SOURCES.iter().all(|&(class, tree, sha)| {
            let url = format!("{BASE}{tree}/src/main/java/{class}.java");
            profile
                .sources
                .contains(&json!({"class":class, "url":url, "sha256":sha}))
        })
    {
        return Err(invalid("source identity mismatch"));
    }
    let declarations = [
        json!({"class":STRING,"parent":"java/lang/Object","access_flags":17}),
        json!({"class":FACTORY,"parent":"java/lang/Object","access_flags":17}),
        json!({
            "class": CONSTRUCTOR, "parent":"java/lang/reflect/Executable","access_flags":17,
            "fields":[
                {"name":"ORDER_BY_SIGNATURE","descriptor":"Ljava/util/Comparator;","access_flags":26,"initial_value":null},
                {"name":"serializationClass","descriptor":"Ljava/lang/Class;","access_flags":18},
                {"name":"serializationCtor","descriptor":"Ljava/lang/Class;","access_flags":18}
            ],
            "constructors":[
                {"descriptor":"()V","access_flags":2},
                {"descriptor":"(Ljava/lang/Class;Ljava/lang/Class;)V","access_flags":2}
            ]
        }),
    ];
    if profile.declarations.len() != declarations.len()
        || !declarations
            .iter()
            .all(|item| profile.declarations.contains(item))
    {
        return Err(invalid("bootstrap declaration mismatch"));
    }
    Ok(())
}

// Independent overload allowlist from the pinned declarations. Both package
// constructors participate because Lookup uses getDeclaredConstructor.
// Columns: constructor descriptor, constructor flags, factory name, factory flags.
const PUBLIC: u32 = 1;
const STATIC: u32 = 8;
const NATIVE: u32 = 256;
const FACTORY_FLAGS: u32 = PUBLIC | STATIC;
const OVERLOADS: [(&str, u32, &str, u32); 17] = [
    ("()V", PUBLIC, "newEmptyString", FACTORY_FLAGS),
    ("([B)V", PUBLIC, "newStringFromBytes", FACTORY_FLAGS),
    ("([BB)V", 0, "newStringFromBytes", FACTORY_FLAGS),
    ("([BI)V", PUBLIC, "newStringFromBytes", FACTORY_FLAGS),
    ("([BII)V", PUBLIC, "newStringFromBytes", FACTORY_FLAGS),
    (
        "([BIII)V",
        PUBLIC,
        "newStringFromBytes",
        FACTORY_FLAGS | NATIVE,
    ),
    (
        "([BIILjava/lang/String;)V",
        PUBLIC,
        "newStringFromBytes",
        FACTORY_FLAGS,
    ),
    (
        "([BLjava/lang/String;)V",
        PUBLIC,
        "newStringFromBytes",
        FACTORY_FLAGS,
    ),
    (
        "([BIILjava/nio/charset/Charset;)V",
        PUBLIC,
        "newStringFromBytes",
        FACTORY_FLAGS,
    ),
    (
        "([BLjava/nio/charset/Charset;)V",
        PUBLIC,
        "newStringFromBytes",
        FACTORY_FLAGS,
    ),
    ("([C)V", PUBLIC, "newStringFromChars", FACTORY_FLAGS),
    ("([CII)V", PUBLIC, "newStringFromChars", FACTORY_FLAGS),
    ("(II[C)V", 0, "newStringFromChars", STATIC | NATIVE),
    (
        "(Ljava/lang/String;)V",
        PUBLIC,
        "newStringFromString",
        FACTORY_FLAGS | NATIVE,
    ),
    (
        "(Ljava/lang/StringBuffer;)V",
        PUBLIC,
        "newStringFromStringBuffer",
        FACTORY_FLAGS,
    ),
    ("([III)V", PUBLIC, "newStringFromCodePoints", FACTORY_FLAGS),
    (
        "(Ljava/lang/StringBuilder;)V",
        PUBLIC,
        "newStringFromStringBuilder",
        FACTORY_FLAGS,
    ),
];

fn check_overload(row: &Row) -> Result<(), Error> {
    let Some(&(_, flags, name, factory_flags)) = OVERLOADS
        .iter()
        .find(|entry| entry.0 == row.constructor_descriptor)
    else {
        return Err(invalid("unknown constructor overload"));
    };
    if row.constructor_access_flags != flags
        || row.factory_name != name
        || row.factory_access_flags != factory_flags
    {
        return Err(invalid("method name or access flags mismatch"));
    }
    // Check parameter boundaries as well as concatenation. For example,
    // ["[B", "II"] does not denote three distinct parameter classes.
    let constructor = Descriptor::parse(&row.constructor_descriptor)?;
    let factory = Descriptor::parse(&row.factory_descriptor)?;
    if constructor.parameters != factory.parameters
        || factory.result != Some(super::Type::Object(STRING.into()))
        || row.parameters.len() != constructor.parameters.len()
        || !row
            .parameters
            .iter()
            .zip(&constructor.parameters)
            .all(|(arg, ty)| {
                let mut cursor = 0;
                super::parse_type(arg, &mut cursor).as_ref() == Some(ty) && cursor == arg.len()
            })
    {
        return Err(invalid("incorrect parameter classes or factory result"));
    }
    Ok(())
}

fn from_profile(text: &str) -> Result<Mapping, Error> {
    let profile: Profile =
        serde_json::from_str(text).map_err(|error| invalid(&error.to_string()))?;
    check_profile(&profile)?;
    if profile.mappings.len() != OVERLOADS.len() {
        return Err(invalid("incomplete or extra mappings"));
    }
    let mut entries = HashMap::new();
    for row in profile.mappings {
        check_overload(&row)?;
        let factory = Factory {
            parameters: row.parameters,
            name: row.factory_name,
            descriptor: row.factory_descriptor,
            access_flags: row.factory_access_flags,
            constructor_access_flags: row.constructor_access_flags,
        };
        if entries
            .insert(row.constructor_descriptor, factory)
            .is_some()
        {
            return Err(invalid("duplicate constructor"));
        }
    }
    Ok(Mapping(entries))
}

/// Constructor.equals compares the declaring Class and each parameter
/// Class by identity. Binding is engine-local even though declarations
/// are shared by all engines.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct ConstructorKey {
    pub(super) declaring: u64,
    pub(super) parameters: Vec<u64>,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Method {
    pub(super) declaring: u64,
    pub(super) return_type: u64,
    pub(super) factory: Factory,
}
pub(super) type BoundMapping = HashMap<ConstructorKey, Method>;

impl Mapping {
    pub(super) fn bind(&self, engine: &mut crate::Engine) -> Result<BoundMapping, Error> {
        let lookup = "java/lang/invoke/MethodHandles$Lookup";
        let mut resolve = |d: &str| super::types::resolve(engine, lookup, d);
        let string = resolve("Ljava/lang/String;")?;
        let declaring = resolve("Ljava/lang/StringFactory;")?;
        let mut bound = BoundMapping::new();
        for (descriptor, ..) in OVERLOADS {
            let factory = self
                .get(descriptor)
                .ok_or_else(|| invalid("missing constructor"))?;
            let parameters = factory
                .parameters
                .iter()
                .map(|d| resolve(d))
                .collect::<Result<_, _>>()?;
            let key = ConstructorKey {
                declaring: string,
                parameters,
            };
            let method = Method {
                declaring,
                return_type: string,
                factory: factory.clone(),
            };
            if bound.insert(key, method).is_some() {
                return Err(invalid("duplicate constructor class identity"));
            }
        }
        Ok(bound)
    }
}

/// JNI uses the same checked declarations without initializing Lookup or
/// creating the reflection table. Only immutable metadata is process-wide.
pub(super) fn constructor(descriptor: &str) -> Result<Option<&'static Factory>, Error> {
    static DECLARATIONS: std::sync::OnceLock<Result<Mapping, String>> = std::sync::OnceLock::new();
    let mapping = DECLARATIONS
        .get_or_init(|| build().map_err(|e| e.to_string()))
        .as_ref()
        .map_err(|e| invalid(e))?;
    Ok(mapping.get(descriptor))
}

pub(super) fn build() -> Result<Mapping, Error> {
    from_profile(PROFILE)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn changed(edit: impl FnOnce(&mut Value)) -> Result<Mapping, Error> {
        let mut profile: Value = serde_json::from_str(PROFILE).unwrap();
        edit(&mut profile);
        from_profile(&profile.to_string())
    }

    #[test]
    fn lookup_uses_full_constructor_descriptor_including_nonpublic_overloads() {
        let mapping = build().unwrap();
        assert_eq!(mapping.0.len(), 17);
        let coder = mapping.get("([BB)V").unwrap();
        assert_eq!(coder.constructor_access_flags, 0);
        assert_eq!(coder.descriptor, "([BB)Ljava/lang/String;");
        assert_eq!(coder.access_flags, 9);
        assert_eq!(mapping.get("([BI)V").unwrap().constructor_access_flags, 1);
        assert_eq!(mapping.get("([BIII)V").unwrap().access_flags, 265);
        assert_eq!(mapping.get("(II[C)V").unwrap().access_flags, 264);
        assert_eq!(mapping.get("([CII)V").unwrap().access_flags, 9);
        assert_eq!(
            mapping.get("([III)V").unwrap().name,
            "newStringFromCodePoints"
        );
        for descriptor in [
            "([CZ)V",
            "([B)Ljava/lang/String;",
            "(Ljava/lang/Object;)V",
            "bad",
        ] {
            assert!(mapping.get(descriptor).is_none());
        }
        assert_eq!(
            changed(|p| p["mappings"].as_array_mut().unwrap().reverse()).unwrap(),
            mapping
        );
    }

    #[test]
    fn missing_extra_duplicate_and_unknown_signatures_fail_before_publication() {
        assert!(from_profile("{").is_err());
        assert!(changed(|p| {
            let _ = p["mappings"].as_array_mut().unwrap().pop();
        })
        .is_err());
        assert!(changed(|p| {
            let rows = p["mappings"].as_array_mut().unwrap();
            rows.push(rows[0].clone());
        })
        .is_err());
        assert!(changed(|p| p["mappings"][0] = p["mappings"][1].clone()).is_err());
        assert!(changed(|p| {
            let row = &mut p["mappings"][10];
            row["parameters"] = json!(["[C", "Z"]);
            row["constructor_descriptor"] = json!("([CZ)V");
            row["factory_descriptor"] = json!("([CZ)Ljava/lang/String;");
        })
        .is_err());
    }

    #[test]
    fn invalid_owners_sources_member_flags_parameter_boundaries_and_returns_fail() {
        for (pointer, value) in [
            ("/schema", json!(2)),
            ("/constructor_owner", json!("java/lang/Object")),
            ("/constructor_name", json!("<clinit>")),
            ("/factory_owner", json!("java/lang/String")),
            ("/lookup_owner", json!("java/lang/invoke/MethodHandles")),
            ("/lookup_field/access_flags", json!(10)),
            ("/lookup_builder/descriptor", json!("()V")),
            ("/constructor_class", json!("java/lang/reflect/Method")),
            ("/declarations/2/parent", json!("java/lang/Object")),
            ("/sources/0/sha256", json!("0".repeat(64))),
            (
                "/sources/2/url",
                json!("https://example.invalid/StringFactory.java"),
            ),
            ("/mappings/4/parameters", json!(["[B", "II"])),
            ("/mappings/4/parameters", json!(["[", "BI", "I"])),
            ("/mappings/4/factory_name", json!("newStringFromUtf8Bytes")),
            (
                "/mappings/4/factory_descriptor",
                json!("([BII)Ljava/lang/Object;"),
            ),
            (
                "/mappings/4/factory_descriptor",
                json!("([BI)Ljava/lang/String;"),
            ),
            ("/mappings/4/factory_access_flags", json!(1)),
            ("/mappings/5/factory_access_flags", json!(9)),
            ("/mappings/12/factory_access_flags", json!(265)),
            ("/mappings/2/constructor_access_flags", json!(1)),
            ("/mappings/0/constructor_access_flags", json!(9)),
        ] {
            assert!(
                changed(|p| *p.pointer_mut(pointer).unwrap() = value).is_err(),
                "{pointer}"
            );
        }
    }
}
