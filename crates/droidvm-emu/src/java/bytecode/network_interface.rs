//! Android 16 `NetworkInterface` identity and enumeration from explicit device input.
use super::{cow, Register, Returned};
use crate::java::{
    arrays,
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
pub(in crate::java) const CLASS: &str = "java/net/NetworkInterface";
const SDK: &[(&str, &str, u32)] = &[
    ("getNetworkInterfaces", "()Ljava/util/Enumeration;", 9),
    ("getName", "()Ljava/lang/String;", 1),
    ("getIndex", "()I", 1),
    ("getDisplayName", "()Ljava/lang/String;", 1),
];
pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    (if owner == CLASS { SDK } else { &[] })
        .iter()
        .map(|&(n, d, f)| Method {
            name: n.into(),
            descriptor: d.into(),
            access_flags: f,
            code: None,
        })
}
pub(super) fn declared(e: &Engine, owner: &str, name: &str, desc: &str) -> Result<bool, Error> {
    let Some(m) = definitions(owner).find(|m| m.name == name && m.descriptor == desc) else {
        return Ok(false);
    };
    if !e.java_methods.classes.get(owner).is_some_and(|c| {
        c.source.is_none()
            && c.bootstrap_shape.is_some()
            && c.definition.methods.iter().any(|v| {
                v.name == name
                    && v.descriptor == desc
                    && v.access_flags == m.access_flags
                    && v.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "untrusted NetworkInterface method".into(),
        ));
    }
    Ok(true)
}
pub(super) fn enumerate(e: &mut Engine) -> Result<Returned, Error> {
    let rows = e.properties.inet6_interfaces().ok_or_else(|| {
        Error::DeviceProfile("NetworkInterface: missing explicit IPv6 interface input".into())
    })?;
    // Simulation policy: preserve first input occurrence. Android uses HashMap.values(),
    // whose iteration order is unspecified.
    let mut interfaces: Vec<(String, i32)> = Vec::new();
    for row in rows {
        let index = i32::try_from(row.index)
            .map_err(|_| Error::DeviceProfile("NetworkInterface index exceeds Java int".into()))?;
        for (name, previous) in &interfaces {
            if (name == &row.name) != (*previous == index) {
                return Err(Error::DeviceProfile(
                    "NetworkInterface conflicting name/index mapping".into(),
                ));
            }
        }
        if !interfaces.iter().any(|(name, _)| name == &row.name) {
            interfaces.push((row.name.clone(), index));
        }
    }
    if interfaces.is_empty() {
        return Ok(Returned::Reference(0));
    }
    let array = arrays::allocate(
        e,
        CLASS,
        "[Ljava/net/NetworkInterface;",
        interfaces.len() as i32,
    )?;
    for (position, (name, index)) in interfaces.into_iter().enumerate() {
        let name = e.new_string(&name)?;
        let id = construct(e, &[CLASS], |e, id, _| {
            assign(
                e,
                id,
                CLASS,
                "name",
                "Ljava/lang/String;",
                Value::Reference(name),
            )?;
            assign(
                e,
                id,
                CLASS,
                "displayName",
                "Ljava/lang/String;",
                Value::Reference(name),
            )?;
            assign(e, id, CLASS, "index", "I", Value::Int(index))
        })?;
        arrays::put_reference(e, array, position as i32, id)?;
    }
    let list = construct(
        e,
        &[
            "java/util/AbstractCollection",
            "java/util/AbstractList",
            cow::AS_LIST,
        ],
        |e, id, owner| {
            if owner == cow::AS_LIST {
                assign(
                    e,
                    id,
                    owner,
                    "a",
                    "[Ljava/lang/Object;",
                    Value::Reference(array),
                )?;
            }
            Ok(())
        },
    )?;
    cow::enumeration(e, &[Register::Reference(list)])
}
pub(super) fn invoke(
    e: &mut Engine,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if target.owner != format!("L{CLASS};") {
        return Ok(None);
    }
    if !args.is_empty()
        || !declared(e, CLASS, &target.name, &target.descriptor)?
        || target.name == "getNetworkInterfaces"
    {
        return Err(Error::InvalidJavaMethod(format!(
            "NetworkInterface method not implemented: {}{}",
            target.name, target.descriptor
        )));
    }
    let (name, desc) = match target.name.as_str() {
        "getName" => ("name", "Ljava/lang/String;"),
        "getDisplayName" => ("displayName", "Ljava/lang/String;"),
        "getIndex" => ("index", "I"),
        _ => unreachable!(),
    };
    let field = MemberReference {
        owner: format!("L{CLASS};"),
        name: name.into(),
        descriptor: desc.into(),
    };
    Ok(Some(
        match fields::read_instance(e, CLASS, &field, if desc == "I" { 0 } else { 2 }, receiver)? {
            Operand::Reference(id) => Returned::Reference(id),
            Operand::Word(v) => Returned::Word(v),
            Operand::Wide(_) => {
                return Err(Error::InvalidJavaObject(
                    "invalid NetworkInterface field".into(),
                ))
            }
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::properties::Inet6Interface;
    fn row(name: &str, index: u32) -> Inet6Interface {
        Inet6Interface {
            name: name.into(),
            index,
            address: [0; 16],
            prefix_len: 64,
            scope: 0,
            flags: 0,
        }
    }
    fn engine(rows: Vec<Inet6Interface>) -> Engine {
        let mut e = Engine::new().unwrap();
        e.configure_ipv6_interfaces(rows).unwrap();
        e
    }
    fn reference(r: Returned) -> u64 {
        let Returned::Reference(id) = r else {
            panic!("expected reference")
        };
        id
    }
    fn step(e: &mut Engine, id: u64, name: &str) -> Result<Returned, Error> {
        cow::invoke(
            e,
            cow::ENUM,
            &MemberReference {
                owner: format!("L{};", cow::ENUM),
                name: name.into(),
                descriptor: if name == "hasMoreElements" {
                    "()Z"
                } else {
                    "()Ljava/lang/Object;"
                }
                .into(),
            },
            id,
            true,
        )
        .map(|r| r.unwrap())
    }
    fn getter(e: &mut Engine, id: u64, name: &str, desc: &str) -> Returned {
        invoke(
            e,
            &MemberReference {
                owner: format!("L{CLASS};"),
                name: name.into(),
                descriptor: desc.into(),
            },
            id,
            &[],
        )
        .unwrap()
        .unwrap()
    }
    #[test]
    fn missing_input_fails() {
        assert!(
            matches!(enumerate(&mut Engine::new().unwrap()),Err(Error::DeviceProfile(s)) if s.contains("missing explicit"))
        );
    }
    #[test]
    fn explicit_empty_is_null_and_binding_is_final() {
        let mut e = engine(vec![]);
        assert_eq!(enumerate(&mut e).unwrap(), Returned::Reference(0));
        assert!(e.configure_ipv6_interfaces(vec![]).is_err());
        assert_eq!(e.properties.if_inet6(), Some(vec![]));
    }
    #[test]
    fn single_interface_identity_and_exhaustion() {
        let mut e = engine(vec![row("wlan0", 2)]);
        let en = reference(enumerate(&mut e).unwrap());
        assert_eq!(
            step(&mut e, en, "hasMoreElements").unwrap(),
            Returned::Word(1)
        );
        let id = reference(step(&mut e, en, "nextElement").unwrap());
        assert_eq!(e.java_instances.values[&id].class, CLASS);
        assert!(
            crate::java::assignability::reference(&mut e, id, "Ljava/net/NetworkInterface;")
                .unwrap()
        );
        let name = reference(getter(&mut e, id, "getName", "()Ljava/lang/String;"));
        assert_eq!(
            crate::strings::contents(&e, name).unwrap(),
            "wlan0".encode_utf16().collect::<Vec<_>>().into()
        );
        assert_eq!(getter(&mut e, id, "getIndex", "()I"), Returned::Word(2));
        assert_eq!(
            getter(&mut e, id, "getDisplayName", "()Ljava/lang/String;"),
            Returned::Reference(name)
        );
        assert_eq!(
            step(&mut e, en, "hasMoreElements").unwrap(),
            Returned::Word(0)
        );
        assert!(matches!(
            step(&mut e, en, "nextElement"),
            Err(Error::UncaughtJavaException { .. })
        ));
    }
    #[test]
    fn multiple_addresses_deduplicate_and_calls_have_independent_cursors() {
        let mut e = engine(vec![row("wlan0", 2), row("wlan0", 2)]);
        let a = reference(enumerate(&mut e).unwrap());
        let b = reference(enumerate(&mut e).unwrap());
        assert_ne!(a, b);
        step(&mut e, a, "nextElement").unwrap();
        assert_eq!(
            step(&mut e, a, "hasMoreElements").unwrap(),
            Returned::Word(0)
        );
        assert_eq!(
            step(&mut e, b, "hasMoreElements").unwrap(),
            Returned::Word(1)
        );
    }
    #[test]
    fn first_occurrence_order() {
        let mut e = engine(vec![row("wlan0", 2), row("lo", 1), row("wlan0", 2)]);
        let en = reference(enumerate(&mut e).unwrap());
        for expected in [2, 1] {
            let id = reference(step(&mut e, en, "nextElement").unwrap());
            assert_eq!(
                getter(&mut e, id, "getIndex", "()I"),
                Returned::Word(expected)
            );
        }
        assert_eq!(
            step(&mut e, en, "hasMoreElements").unwrap(),
            Returned::Word(0)
        );
    }
    #[test]
    fn conflicting_name_fails() {
        assert!(matches!(
            enumerate(&mut engine(vec![row("wlan0", 2), row("wlan0", 1)])),
            Err(Error::DeviceProfile(_))
        ));
    }
    #[test]
    fn conflicting_index_fails() {
        assert!(matches!(
            enumerate(&mut engine(vec![row("wlan0", 2), row("lo", 2)])),
            Err(Error::DeviceProfile(_))
        ));
    }
    #[test]
    fn overflowing_index_fails() {
        assert!(matches!(
            enumerate(&mut engine(vec![row("wlan0", u32::MAX)])),
            Err(Error::DeviceProfile(_))
        ));
    }
    #[test]
    fn unsupported_methods_and_hidden_constructor_not_declared() {
        let mut e = engine(vec![row("lo", 1)]);
        e.intern_class(CLASS).unwrap();
        assert_eq!(definitions(CLASS).count(), 4);
        assert!(!declared(&e, CLASS, "<init>", "()V").unwrap());
        assert!(
            matches!(invoke(&mut e,&MemberReference{owner:format!("L{CLASS};"),name:"isUp".into(),descriptor:"()Z".into()},0,&[]),Err(Error::InvalidJavaMethod(s)) if s.contains("not implemented"))
        );
    }
}
