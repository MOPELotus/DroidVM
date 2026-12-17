//! Android 16 Charset.java:333–351,486–517,732–740. Standard canonical names and UTF-8 aliases.
use super::{table, CHARSET, MAP};
use crate::java::{
    arrays,
    constructors::charset,
    fields::{self, Operand},
    monitor,
    values::Value,
};
use crate::{strings, Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

const DESC: &str = "(Ljava/lang/String;)Ljava/nio/charset/Charset;";
const ENTRY: &str = "Ljava/util/Map$Entry;";
const ICU: &str = "com/android/icu/charset/CharsetICU";
const ALIASES: [&str; 5] = ["UTF-8", "UTF-8", "UTF-8", "windows-65001", "UTF-8"];
const STANDARD: [&str; 5] = ["US-ASCII", "ISO-8859-1", "UTF-16BE", "UTF-16LE", "UTF-16"];

const METHODS: [(&str, &str); 2] = [
    ("forName", DESC),
    ("defaultCharset", "()Ljava/nio/charset/Charset;"),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == CHARSET)
        .map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 9,
            code: None,
        })
}

// Android 16 Charset.defaultCharset lazily caches StandardCharsets.UTF_8.
pub(in crate::java) fn default_charset(e: &mut Engine) -> Result<u64, Error> {
    const TY: &str = "Ljava/nio/charset/Charset;";
    let cached = reference(e, CHARSET, "defaultCharset", TY)?;
    if cached != 0 {
        return checked(e, cached);
    }
    let mirror = e.intern_class(CHARSET)?;
    monitor::check_synchronized(e, mirror)?;
    let utf8 = reference(e, "java/nio/charset/StandardCharsets", "UTF_8", TY)?;
    checked(e, utf8)?;
    fields::write(
        e,
        CHARSET,
        "defaultCharset",
        &field(CHARSET, "defaultCharset", TY),
        2,
        Operand::Reference(utf8),
    )?;
    Ok(utf8)
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != CHARSET || !METHODS.contains(&(name, desc)) {
        return Ok(false);
    }
    let class = &e.java_methods.classes[CHARSET];
    if class.source.is_some()
        || !matches!(
            class.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(super::super::shapes::Initializer::Charset)
        )
        || !class.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected Charset declaration".into(),
        ));
    }
    Ok(true)
}

fn field(owner: &str, name: &str, ty: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: ty.into(),
    }
}
fn reference(e: &mut Engine, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let Operand::Reference(id) = fields::read(e, owner, &field(owner, name, ty), 2)? else {
        return Err(invalid());
    };
    Ok(id)
}
fn invalid() -> Error {
    Error::InvalidJavaObject("invalid Charset cache".into())
}
fn member(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    let Some(Value::Reference(value)) = e
        .java_instances
        .values
        .get(&id)
        .and_then(|v| v.fields.get(&(owner.into(), name.into(), ty.into())))
    else {
        return Err(invalid());
    };
    Ok(*value)
}
fn create_utf8(e: &mut Engine, map: u64) -> Result<u64, Error> {
    let array = arrays::allocate(e, CHARSET, "[Ljava/lang/String;", ALIASES.len() as i32)?;
    for (i, text) in (0..).zip(ALIASES) {
        let id = e.new_string(text)?;
        arrays::put_reference(e, array, i, id)?;
    }
    let cs = charset::named(e, "UTF-8", array)?;
    let (set, backing) = charset::aliases(e)?;
    let present = reference(e, "java/util/HashSet", "PRESENT", "Ljava/lang/Object;")?;
    let first = arrays::get_reference(e, array, 0)?;
    let windows = arrays::get_reference(e, array, 3)?;
    table::populate(e, backing, &[(first, present), (windows, present)])?;
    let view = charset::immutable(e, set)?;
    fields::write_instance(
        e,
        CHARSET,
        "aliases",
        &field(CHARSET, "aliasSet", "Ljava/util/Set;"),
        2,
        cs,
        Operand::Reference(view),
    )?;
    let canonical = member(e, cs, CHARSET, "name", "Ljava/lang/String;")?;
    table::mutation::access(e, map, canonical, Some(cs))?;
    table::mutation::access(e, map, windows, Some(cs))?;
    Ok(cs)
}

fn create_standard(e: &mut Engine, map: u64, canonical: &str) -> Result<u64, Error> {
    // Only the canonical name is modeled for these five types. ICU may know
    // additional aliases; they remain explicit lookup limitations.
    let array = arrays::allocate(e, CHARSET, "[Ljava/lang/String;", 1)?;
    let name = e.new_string(canonical)?;
    arrays::put_reference(e, array, 0, name)?;
    let cs = charset::named(e, canonical, array)?;
    table::mutation::access(e, map, name, Some(cs))?;
    Ok(cs)
}
fn checked(e: &Engine, id: u64) -> Result<u64, Error> {
    if e.java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == ICU)
    {
        Ok(id)
    } else {
        Err(invalid())
    }
}
pub(in crate::java) fn for_name(e: &mut Engine, key: u64) -> Result<u64, Error> {
    if key == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "Charset.forName requires IllegalArgumentException for null".into(),
        ));
    }
    let text = strings::contents(e, key)?;
    let last = reference(e, CHARSET, "cache1", ENTRY)?;
    if last != 0 {
        let get = |name| {
            member(
                e,
                last,
                "java/util/AbstractMap$SimpleImmutableEntry",
                name,
                "Ljava/lang/Object;",
            )
        };
        if text == strings::contents(e, get("key")?)? {
            return checked(e, get("value")?);
        }
    }
    let map = reference(e, CHARSET, "cache2", MAP)?;
    monitor::check_synchronized(e, map)?;
    let standard = STANDARD
        .iter()
        .find(|name| text.iter().copied().eq(name.encode_utf16()));
    let cs = if let Some(value) = table::lookup(e, map, key)? {
        checked(e, value)?
    } else if ALIASES
        .iter()
        .any(|alias| text.iter().copied().eq(alias.encode_utf16()))
    {
        create_utf8(e, map)?
    } else if let Some(name) = standard {
        create_standard(e, map, name)?
    } else {
        return Err(Error::JavaLinkingUnavailable(
            "unsupported ICU charset lookup".into(),
        ));
    };
    let pair = charset::entry(e, key, cs)?;
    fields::write(
        e,
        CHARSET,
        "cache",
        &field(CHARSET, "cache1", ENTRY),
        2,
        Operand::Reference(pair),
    )?;
    Ok(cs)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn utf8_preserves_aliases_and_reuses_cached_objects() {
        let mut e = Engine::new().unwrap();
        let first = e.new_string("UTF-8").unwrap();
        let cs = for_name(&mut e, first).unwrap();
        let pair = reference(&mut e, CHARSET, "cache1", ENTRY).unwrap();
        let second = e.new_string("UTF-8").unwrap();
        assert_ne!(first, second);
        assert_eq!(for_name(&mut e, second).unwrap(), cs);
        assert_eq!(reference(&mut e, CHARSET, "cache1", ENTRY).unwrap(), pair);
        let alias = e.new_string("windows-65001").unwrap();
        assert_eq!(for_name(&mut e, alias).unwrap(), cs);
        assert_ne!(reference(&mut e, CHARSET, "cache1", ENTRY).unwrap(), pair);
        let name = member(&e, cs, CHARSET, "name", "Ljava/lang/String;").unwrap();
        let icu = member(&e, cs, ICU, "icuCanonicalName", "Ljava/lang/String;").unwrap();
        assert_ne!(name, icu);
        assert_eq!(
            strings::contents(&e, name).unwrap(),
            strings::contents(&e, first).unwrap()
        );
        assert_eq!(
            strings::contents(&e, icu).unwrap(),
            strings::contents(&e, first).unwrap()
        );
        let aliases = member(&e, cs, CHARSET, "aliases", "[Ljava/lang/String;").unwrap();
        assert_eq!(arrays::length(&e, aliases).unwrap(), 5);
        let evidence: serde_json::Value = serde_json::from_str(include_str!(
            "../../../../../../profiles/android-36/charset-icu.json"
        ))
        .unwrap();
        for i in 0..5 {
            let s = arrays::get_reference(&e, aliases, i).unwrap();
            let expected = evidence["evidence"]["aliases"][i as usize]
                .as_str()
                .unwrap();
            assert!(strings::contents(&e, s)
                .unwrap()
                .iter()
                .copied()
                .eq(expected.encode_utf16()));
        }
        let view = member(&e, cs, CHARSET, "aliasSet", "Ljava/util/Set;").unwrap();
        let set = member(
            &e,
            view,
            "java/util/Collections$UnmodifiableCollection",
            "c",
            "Ljava/util/Collection;",
        )
        .unwrap();
        let map = member(&e, set, "java/util/HashSet", "map", MAP).unwrap();
        let present =
            reference(&mut e, "java/util/HashSet", "PRESENT", "Ljava/lang/Object;").unwrap();
        assert_eq!(table::lookup(&mut e, map, first).unwrap(), Some(present));
        assert_eq!(table::lookup(&mut e, map, alias).unwrap(), Some(present));
        assert_eq!(
            e.java_instances.values[&map].fields
                [&("java/util/HashMap".into(), "size".into(), "I".into())],
            Value::Int(2)
        );
        assert_eq!(
            reference(
                &mut e,
                CHARSET,
                "defaultCharset",
                "Ljava/nio/charset/Charset;"
            )
            .unwrap(),
            0
        );
    }
    #[test]
    fn unsupported_names_never_fall_back_to_utf8() {
        let mut e = Engine::new().unwrap();
        for name in ["UTF-8 ", "UTF-32", "unknown"] {
            let key = e.new_string(name).unwrap();
            assert!(matches!(
                for_name(&mut e, key),
                Err(Error::JavaLinkingUnavailable(_))
            ));
        }
        assert_eq!(reference(&mut e, CHARSET, "cache1", ENTRY).unwrap(), 0);
    }
}
