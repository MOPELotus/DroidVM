//! Android 16 `KeyStore.java`:897,1051,1308–1378,1502. The engine supplies
//! alias metadata for one guest namespace. There is no host keystore access.
use crate::{
    java::{
        bytecode::{Register, Returned},
        constructors::{assign, class_value::construct, throwable},
        instances::Construction,
        values::Value,
    },
    Engine, Error,
};
use droidvm_apk::dex::Method;

const OWNER: &str = "java/security/KeyStore";
const FACTORY: &str = "(Ljava/lang/String;)Ljava/security/KeyStore;";
const QUERY: &str = "(Ljava/lang/String;)Z";
const LOAD: &str = "(Ljava/io/InputStream;[C)V";
const SDK: &[(&str, &str, u32)] = &[
    ("getInstance", FACTORY, 9),
    ("getType", "()Ljava/lang/String;", 17),
    ("load", LOAD, 17),
    ("size", "()I", 17),
    ("containsAlias", QUERY, 17),
    ("isKeyEntry", QUERY, 17),
    ("isCertificateEntry", QUERY, 17),
];

impl Engine {
    /// Bind the guest's read-only `AndroidKeyStore` inventory once. Every
    /// alias represents a key entry or a standalone trusted certificate.
    pub fn configure_android_key_store(
        &mut self,
        key_aliases: &[&str],
        certificate_aliases: &[&str],
    ) -> Result<(), Error> {
        if self.security.key_store_aliases.is_some() {
            return Err(Error::DeviceProfile(
                "guest keystore already configured".into(),
            ));
        }
        let mut aliases = std::collections::HashMap::<Vec<u16>, bool>::new();
        for (names, is_key) in [(key_aliases, true), (certificate_aliases, false)] {
            for name in names {
                if aliases
                    .insert(name.encode_utf16().collect(), is_key)
                    .is_some()
                {
                    return Err(Error::DeviceProfile(
                        "duplicate guest keystore alias".into(),
                    ));
                }
            }
        }
        i32::try_from(aliases.len())
            .map_err(|_| Error::DeviceProfile("too many guest keystore aliases".into()))?;
        self.security.key_store_aliases = Some(aliases);
        Ok(())
    }
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == OWNER { SDK } else { &[] })
        .iter()
        .map(|&(n, d, f)| Method {
            name: n.into(),
            descriptor: d.into(),
            access_flags: f,
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("invalid KeyStore declaration or invocation".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
    is_static: bool,
) -> Result<bool, Error> {
    let flags = if is_static { 9 } else { 17 };
    if owner != OWNER || !SDK.contains(&(name, desc, flags)) {
        return Ok(false);
    }
    let c = e.java_methods.classes.get(owner).ok_or_else(invalid)?;
    if c.source.is_some()
        || c.bootstrap_shape.is_none()
        || !c.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == desc && m.access_flags == flags && m.code.is_none()
        })
    {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    receiver: Option<u64>,
    name: &str,
    desc: &str,
    args: &[Register],
) -> Result<Returned, Error> {
    use Register::Reference;
    if !declared(e, OWNER, name, desc, receiver.is_none())? {
        return Err(invalid());
    }
    let aliases =
        e.security.key_store_aliases.as_ref().ok_or_else(|| {
            Error::DeviceProfile("missing guest AndroidKeyStore inventory".into())
        })?;
    let Some(id) = receiver else {
        let [Reference(kind)] = *args else {
            return Err(invalid());
        };
        if kind == 0 {
            return Err(Error::UncaughtJavaException {
                object: throwable::throw_null(e)?,
            });
        }
        let units = crate::strings::contents(e, kind)?;
        if !String::from_utf16_lossy(&units).eq_ignore_ascii_case("AndroidKeyStore") {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported guest keystore type".into(),
            ));
        }
        return construct(e, &[OWNER], |e, id, _| {
            assign(
                e,
                id,
                OWNER,
                "type",
                "Ljava/lang/String;",
                Value::Reference(kind),
            )?;
            assign(e, id, OWNER, "initialized", "Z", Value::Boolean(false))
        })
        .map(Returned::Reference);
    };
    let instance = e
        .java_instances
        .values
        .get(&id)
        .filter(|v| v.class == OWNER && v.construction == Construction::Complete)
        .ok_or_else(invalid)?;
    let fields = &instance.fields;
    if name == "getType" && args.is_empty() {
        let Some(Value::Reference(kind)) =
            fields.get(&(OWNER.into(), "type".into(), "Ljava/lang/String;".into()))
        else {
            return Err(invalid());
        };
        return Ok(Returned::Reference(*kind));
    }
    if name == "load" {
        if !matches!(
            args,
            [
                Reference(0) | Register::Word(0),
                Reference(0) | Register::Word(0)
            ]
        ) {
            return Err(Error::JavaLinkingUnavailable(
                "only AndroidKeyStore.load(null, null) supported".into(),
            ));
        }
        assign(e, id, OWNER, "initialized", "Z", Value::Boolean(true))?;
        return Ok(Returned::Void);
    }
    if !matches!(
        fields.get(&(OWNER.into(), "initialized".into(), "Z".into())),
        Some(Value::Boolean(true))
    ) {
        return Err(Error::JavaLinkingUnavailable(
            "Uninitialized keystore".into(),
        ));
    }
    if name == "size" && args.is_empty() {
        return Ok(Returned::Word(aliases.len() as u32));
    }
    let [Reference(alias)] = *args else {
        return Err(invalid());
    };
    if alias == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let units = crate::strings::contents(e, alias)?;
    let entry = aliases.get(units.as_ref());
    let found = match name {
        "containsAlias" => entry.is_some(),
        "isKeyEntry" => entry == Some(&true),
        "isCertificateEntry" => entry == Some(&false),
        _ => return Err(invalid()),
    };
    Ok(Returned::Word(u32::from(found)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use Register::Reference;

    fn store(e: &mut Engine, kind: u64) -> Result<u64, Error> {
        let Returned::Reference(id) = invoke(e, None, "getInstance", FACTORY, &[Reference(kind)])?
        else {
            panic!()
        };
        Ok(id)
    }

    #[test]
    fn unbound_and_empty_are_distinct_and_loading_is_per_instance() {
        let mut e = Engine::new().unwrap();
        let kind = e.new_string("AndroidKeyStore").unwrap();
        assert!(matches!(store(&mut e, kind), Err(Error::DeviceProfile(_))));
        assert!(e.configure_android_key_store(&["a"], &["a"]).is_err());
        e.configure_android_key_store(&[], &[]).unwrap();
        assert!(e.configure_android_key_store(&["b"], &[]).is_err());
        let first = Some(store(&mut e, kind).unwrap());
        let second = Some(store(&mut e, kind).unwrap());
        assert_eq!(
            invoke(&mut e, first, "getType", "()Ljava/lang/String;", &[]).unwrap(),
            Returned::Reference(kind)
        );
        assert!(invoke(
            &mut e,
            first,
            "load",
            LOAD,
            &[Reference(kind), Reference(0)]
        )
        .is_err());
        assert!(invoke(&mut e, first, "size", "()I", &[]).is_err());
        invoke(&mut e, first, "load", LOAD, &[Reference(0); 2]).unwrap();
        assert_eq!(
            invoke(&mut e, first, "size", "()I", &[]).unwrap(),
            Returned::Word(0)
        );
        assert!(invoke(&mut e, second, "size", "()I", &[]).is_err());
    }

    #[test]
    fn alias_kind_is_exact_and_case_sensitive() {
        let mut e = Engine::new().unwrap();
        e.configure_android_key_store(&["key🔐"], &["ca"]).unwrap();
        let kind = e.new_string("androidkeystore").unwrap();
        let id = Some(store(&mut e, kind).unwrap());
        invoke(&mut e, id, "load", LOAD, &[Reference(0); 2]).unwrap();
        assert_eq!(
            invoke(&mut e, id, "size", "()I", &[]).unwrap(),
            Returned::Word(2)
        );
        for (alias, values) in [("key🔐", [1, 1, 0]), ("ca", [1, 0, 1]), ("CA", [0, 0, 0])] {
            let arg = Reference(e.new_string(alias).unwrap());
            for (name, value) in ["containsAlias", "isKeyEntry", "isCertificateEntry"]
                .into_iter()
                .zip(values)
            {
                assert_eq!(
                    invoke(&mut e, id, name, QUERY, &[arg]).unwrap(),
                    Returned::Word(value)
                );
            }
        }
        assert!(matches!(
            invoke(&mut e, id, "containsAlias", QUERY, &[Reference(0)]),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
}
