//! Class-level runtime annotations from the defining DEX. The proxy exposes
//! the actual annotation interface but only executes boolean element reads.
use crate::java::{archive, classes, constructors::throwable, instances};
use crate::{Engine, Error};
use droidvm_apk::dex::{Annotation, AnnotationValue, MemberReference, Visibility};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

#[derive(Debug, Default)]
pub(in crate::java) struct Store {
    ids: HashMap<(String, String), u64>,
    proxies: HashMap<u64, Arc<Annotation>>,
    runtime: HashMap<String, Vec<Arc<Annotation>>>,
    system: HashMap<String, Vec<Arc<Annotation>>>,
}

// Class definitions are immutable. Repeated queries (including misses)
// must not rescan the defining DEX for every isAnnotationPresent/getAnnotation pair.
fn metadata<'a>(
    e: &'a mut Engine,
    owner: &str,
    visibility: Visibility,
) -> Result<&'a [Arc<Annotation>], Error> {
    let store = &mut e.java_instances.annotations;
    let cache = match visibility {
        Visibility::Runtime => &mut store.runtime,
        Visibility::System => &mut store.system,
        Visibility::Build => {
            return Err(Error::InvalidJavaMethod(
                "build annotation requested at runtime".into(),
            ))
        }
    };
    if !cache.contains_key(owner) {
        let class = &e.java_methods.classes[owner];
        let source = class.source.as_ref().ok_or_else(|| {
            Error::JavaLinkingUnavailable(format!("annotation metadata unavailable for {owner}"))
        })?;
        let items = source
            .dex()?
            .class_annotations(&class.definition.name, visibility)
            .map_err(|err| Error::InvalidJavaMethod(format!("annotations for {owner}: {err}")))?;
        cache.insert(owner.into(), items.into_iter().map(Arc::new).collect());
    }
    Ok(&cache[owner])
}

pub(in crate::java) fn find(
    e: &mut Engine,
    receiver: u64,
    ty: u64,
) -> Result<Option<(String, Arc<Annotation>)>, Error> {
    if ty == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::throw_null(e)?,
        });
    }
    let requested = super::descriptor(e, ty)?;
    let target = super::descriptor(e, receiver)?;
    if !requested.starts_with('L') || !target.starts_with('L') {
        return Ok(None);
    }
    let interface = classes::name(&requested)?;
    let definition = &e.java_methods.classes[&interface].definition;
    if definition.access_flags & 0x2000 == 0 {
        return Ok(None);
    }
    if definition.access_flags & 0x600 != 0x600
        || !definition
            .interfaces
            .iter()
            .any(|x| x == "Ljava/lang/annotation/Annotation;")
    {
        return Err(Error::InvalidJavaMethod(format!(
            "invalid annotation interface {interface}"
        )));
    }
    // A boot class cannot reference an annotation defined by the APK loader.
    if e.java_methods.classes[&interface].source.is_none() {
        return Err(Error::JavaLinkingUnavailable(format!(
            "bootstrap annotation metadata for {interface}"
        )));
    }
    let mut owner = classes::name(&target)?;
    let mut seen = HashSet::new();
    loop {
        if seen.len() >= 128 || !seen.insert(owner.clone()) {
            return Err(Error::InvalidJavaMethod(
                "invalid annotation superclass chain".into(),
            ));
        }
        archive::ensure_loaded(e, &owner)?;
        let class = &e.java_methods.classes[&owner];
        if class.source.is_none() && crate::java::bootstrap::owns(&owner) {
            return Ok(None);
        }
        if let Some(annotation) = metadata(e, &owner, Visibility::Runtime)?
            .iter()
            .find(|item| item.descriptor == requested)
        {
            return Ok(Some((owner, Arc::clone(annotation))));
        }
        if e.java_methods.classes[&owner].definition.access_flags & 0x200 != 0 {
            return Ok(None);
        }
        if seen.len() == 1
            && !metadata(e, &interface, Visibility::Runtime)?
                .iter()
                .any(|a| a.descriptor == "Ljava/lang/annotation/Inherited;")
        {
            return Ok(None);
        }
        let Some(parent) = &e.java_methods.classes[&owner].definition.parent else {
            return Ok(None);
        };
        owner = classes::name(parent)?;
    }
}

pub(in crate::java) fn proxy(
    e: &mut Engine,
    owner: String,
    annotation: Arc<Annotation>,
) -> Result<u64, Error> {
    let key = (owner, annotation.descriptor.clone());
    if let Some(&id) = e.java_instances.annotations.ids.get(&key) {
        return Ok(id);
    }
    let id = instances::annotation_proxy(e, &annotation.descriptor)?;
    let store = &mut e.java_instances.annotations;
    store.ids.insert(key, id);
    store.proxies.insert(id, annotation);
    Ok(id)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    id: u64,
    target: &MemberReference,
    argc: usize,
) -> Result<Option<bool>, Error> {
    let Some(proxy) = e.java_instances.annotations.proxies.get(&id).cloned() else {
        return Ok(None);
    };
    let owner = classes::name(&proxy.descriptor)?;
    let unsupported = || {
        Error::JavaLinkingUnavailable(format!(
            "annotation member {}->{}{}",
            target.owner, target.name, target.descriptor
        ))
    };
    if argc != 1
        || target.owner != proxy.descriptor
        || target.descriptor != "()Z"
        || !e.java_methods.classes[&owner]
            .definition
            .methods
            .iter()
            .any(|m| {
                m.name == target.name
                    && m.descriptor == target.descriptor
                    && m.access_flags & 0x40f == 0x401
                    && m.code.is_none()
            })
    {
        return Err(unsupported());
    }
    if let Some(value) = proxy.elements.get(&target.name) {
        return match value {
            AnnotationValue::Boolean(v) => Ok(Some(*v)),
            _ => Err(unsupported()),
        };
    }
    // DEX stores element defaults as a nested annotation on the interface.
    let defaults = metadata(e, &owner, Visibility::System)?;
    let Some(AnnotationValue::Nested(values)) = defaults
        .iter()
        .find(|a| a.descriptor == "Ldalvik/annotation/AnnotationDefault;")
        .and_then(|a| a.elements.get("value"))
    else {
        return Err(unsupported());
    };
    if values.descriptor != proxy.descriptor {
        return Err(unsupported());
    }
    match values.elements.get(&target.name) {
        Some(AnnotationValue::Boolean(v)) => Ok(Some(*v)),
        _ => Err(unsupported()),
    }
}
