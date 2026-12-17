//! ART `Class::FindFieldImpl` checks declarations before direct interfaces and
//! the superclass. Without a verifier proof, use the full search even for instance opcodes.
use super::invalid;
use crate::java::{archive, bootstrap, classes};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
use std::collections::HashSet;

pub(super) fn declaration(
    vm: &mut Engine,
    owner: &str,
    target: &MemberReference,
) -> Result<(String, usize), Error> {
    let mut search = Search {
        target,
        active: HashSet::new(),
        visited: HashSet::new(),
    };
    search
        .find(vm, owner)?
        .ok_or_else(|| Error::JavaLinkingUnavailable("field declaration unavailable".into()))
}

struct Search<'a> {
    target: &'a MemberReference,
    active: HashSet<String>,
    visited: HashSet<String>,
}

// Android 16 ProviderInfo.java:31–32 and ServiceInfo.java:37–38 both
// implement Parcelable, which declares none of these fields. Allow only
// verified inherited signatures from ComponentInfo.java:41–99 and
// PackageItemInfo.java:125–170.
fn inherited_component_field(owner: &str, target: &MemberReference) -> bool {
    let leaf = matches!(
        target.owner.as_str(),
        "Landroid/content/pm/ProviderInfo;" | "Landroid/content/pm/ServiceInfo;"
    );
    let child = matches!(
        owner,
        "android/content/pm/ProviderInfo"
            | "android/content/pm/ServiceInfo"
            | "android/os/Parcelable"
    );
    match (target.name.as_str(), target.descriptor.as_str()) {
        ("applicationInfo", "Landroid/content/pm/ApplicationInfo;")
        | ("exported" | "enabled" | "directBootAware", "Z")
        | ("processName", "Ljava/lang/String;") => leaf && child,
        ("metaData", "Landroid/os/Bundle;") | ("packageName" | "name", "Ljava/lang/String;") => {
            (leaf || target.owner == "Landroid/content/pm/ComponentInfo;")
                && (child || owner == "android/content/pm/ComponentInfo")
        }
        _ => false,
    }
}

impl Search<'_> {
    fn find(&mut self, vm: &mut Engine, owner: &str) -> Result<Option<(String, usize)>, Error> {
        if self.visited.contains(owner) {
            return Ok(None);
        }
        if self.active.len() >= 128
            || self.visited.len() >= 4096
            || !self.active.insert(owner.into())
        {
            return Err(invalid("cyclic or excessive field hierarchy"));
        }
        let class = vm.java_methods.classes[owner].definition.clone();
        if class.name != format!("L{owner};")
            || class.parent.is_none() != (owner == "java/lang/Object")
        {
            return Err(invalid("inconsistent field owner hierarchy"));
        }
        let mut fields =
            class.fields.iter().enumerate().filter(|(_, f)| {
                f.name == self.target.name && f.descriptor == self.target.descriptor
            });
        if let Some((index, _)) = fields.next() {
            if fields.next().is_some() {
                return Err(invalid("duplicate field declaration"));
            }
            return Ok(Some((owner.into(), index)));
        }
        if bootstrap::owns(owner)
            && owner != "java/lang/Object"
            && !inherited_component_field(owner, self.target)
        {
            return Err(Error::JavaLinkingUnavailable(
                "incomplete bootstrap field inventory".into(),
            ));
        }
        for descriptor in &class.interfaces {
            let interface = classes::name(descriptor)?;
            archive::ensure_loaded(vm, &interface)?;
            let flags = vm.java_methods.classes[&interface].definition.access_flags;
            if flags & 0x200 == 0 || (flags & 1 == 0 && !classes::same_package(owner, &interface)) {
                return Err(invalid("invalid or inaccessible field interface"));
            }
            if let Some(found) = self.find(vm, &interface)? {
                return Ok(Some(found));
            }
        }
        if let Some(descriptor) = &class.parent {
            if class.access_flags & 0x200 == 0 {
                let parent = classes::name(descriptor)?;
                archive::ensure_loaded(vm, &parent)?;
                classes::check_superclass(
                    owner,
                    &parent,
                    vm.java_methods.classes[&parent].definition.access_flags,
                )?;
                if let Some(found) = self.find(vm, &parent)? {
                    return Ok(Some(found));
                }
            }
        }
        self.active.remove(owner);
        self.visited.insert(owner.into());
        Ok(None)
    }
}

#[test]
fn component_fields_resolve_to_their_original_declarations() {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let provider = "android/content/pm/ProviderInfo";
    let service = "android/content/pm/ServiceInfo";
    let component = "android/content/pm/ComponentInfo";
    let item = "android/content/pm/PackageItemInfo";
    archive::ensure_loaded(&mut e, provider).unwrap();
    archive::ensure_loaded(&mut e, service).unwrap();
    for (name, descriptor, expected) in [
        (
            "applicationInfo",
            "Landroid/content/pm/ApplicationInfo;",
            component,
        ),
        ("exported", "Z", component),
        ("enabled", "Z", component),
        ("directBootAware", "Z", component),
        ("processName", "Ljava/lang/String;", component),
        ("metaData", "Landroid/os/Bundle;", item),
        ("packageName", "Ljava/lang/String;", item),
        ("name", "Ljava/lang/String;", item),
    ] {
        for owner in [provider, service, component] {
            let target = MemberReference {
                owner: format!("L{owner};"),
                name: name.into(),
                descriptor: descriptor.into(),
            };
            assert_eq!(declaration(&mut e, owner, &target).unwrap().0, expected);
        }
    }
    for (name, descriptor) in [
        ("exported", "I"),
        ("metaData", "Ljava/lang/Object;"),
        ("unknown", "Z"),
    ] {
        let target = MemberReference {
            owner: format!("L{provider};"),
            name: name.into(),
            descriptor: descriptor.into(),
        };
        assert!(
            matches!(declaration(&mut e,provider,&target),Err(Error::JavaLinkingUnavailable(s)) if s=="incomplete bootstrap field inventory")
        );
    }
}
