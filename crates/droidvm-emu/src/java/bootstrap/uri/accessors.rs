//! Android 16 Uri.java:228,270,619–621,1115–1119,1282–1284.
use super::{
    authority,
    components::{host, RAW},
    Engine, Error, ABSTRACT, HIER, URI,
};
use droidvm_apk::dex::{MemberReference, Method};
const METHODS: &[(&str, &str)] = &[
    ("getAuthority", "()Ljava/lang/String;"),
    ("getEncodedAuthority", "()Ljava/lang/String;"),
    ("getPath", "()Ljava/lang/String;"),
    ("getEncodedPath", "()Ljava/lang/String;"),
    ("toString", "()Ljava/lang/String;"),
    ("getPathSegments", "()Ljava/util/List;"),
    ("getHost", "()Ljava/lang/String;"),
];
pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS.iter().filter_map(move |&(name, descriptor)| {
        let body = if name == "getHost" {
            owner == ABSTRACT
        } else {
            matches!(owner, RAW | HIER)
        };
        (body || owner == URI).then(|| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: if body { 1 } else { 1025 },
            code: None,
        })
    })
}
pub(in crate::java) fn matches(target: &MemberReference) -> bool {
    target.owner == "Landroid/net/Uri;"
        && METHODS.contains(&(target.name.as_str(), target.descriptor.as_str()))
}
pub(in crate::java) fn read(
    e: &mut Engine,
    id: u64,
    owner: &str,
    index: usize,
) -> Result<u64, Error> {
    let class = &e.java_methods.classes[owner];
    let method = &class.definition.methods[index];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.code.is_some()
        || method.access_flags != 1
    {
        return Err(Error::InvalidJavaMethod("invalid Uri accessor".into()));
    }
    match (owner, method.name.as_str()) {
        (RAW | HIER, "getAuthority") => authority(e, id),
        (RAW | HIER, "getEncodedAuthority") => super::render::encoded(e, id, false),
        (RAW | HIER, "getEncodedPath") => super::render::encoded(e, id, true),
        (RAW | HIER, "getPath") => super::components::decoded(e, id, true),
        (RAW | HIER, "toString") => super::text(e, id),
        (RAW | HIER, "getPathSegments") => super::path_segments(e, id),
        (ABSTRACT, "getHost") => host(e, id),
        _ => Err(Error::InvalidJavaMethod("unexpected Uri accessor".into())),
    }
}

// JNI looks up Uri's public declarations. An accessor is abstract here:
// CallObjectMethod must select the implementation on the concrete receiver.
pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
    is_static: bool,
) -> Result<bool, Error> {
    if owner != URI {
        return Ok(false);
    }
    let expected = if is_static {
        super::definition(owner)
    } else {
        definitions(owner).find(|m| m.name == name)
    };
    let Some(method) = expected.filter(|m| m.name == name && m.descriptor == descriptor) else {
        return Ok(false);
    };
    let class = e
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(owner.into()))?;
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || !class.definition.methods.iter().any(|m| {
            m.name == name
                && m.descriptor == descriptor
                && m.access_flags == method.access_flags
                && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod("invalid Uri declaration".into()));
    }
    Ok(true)
}
