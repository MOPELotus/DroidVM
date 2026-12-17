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
        if bootstrap::owns(owner) && owner != "java/lang/Object" {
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
