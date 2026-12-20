//! Interface resolution and implementation selection for managed DEX receivers.
use super::{invalid, Level};
use crate::java::{archive, bootstrap, classes};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
use std::collections::{HashMap, HashSet};

struct Interface {
    name: String,
    parents: Vec<usize>,
    method: Option<(usize, u32)>,
    declares_or_inherits: bool,
}

#[derive(Default)]
struct Graph {
    // Parents precede every child, including shared parents of a diamond.
    nodes: Vec<Interface>,
    indices: HashMap<String, usize>,
    active: HashSet<String>,
}

impl Graph {
    fn visit(
        &mut self,
        vm: &mut Engine,
        child: &str,
        descriptor: &str,
        target: &MemberReference,
    ) -> Result<usize, Error> {
        let name = classes::name(descriptor)?;
        archive::ensure_loaded(vm, &name)?;
        let class = vm.java_methods.classes[&name].definition.clone();
        if class.name != descriptor
            || class.access_flags & 0x200 == 0
            || class.parent.as_deref() != Some("Ljava/lang/Object;")
            || (class.access_flags & 1 == 0 && !classes::same_package(child, &name))
        {
            return Err(invalid("invalid or inaccessible interface"));
        }
        if let Some(index) = self.indices.get(&name) {
            return Ok(*index);
        }
        if self.active.len() >= 128
            || self.nodes.len() + self.active.len() >= 4096
            || !self.active.insert(name.clone())
        {
            return Err(invalid("cyclic or excessive interface call graph"));
        }
        let mut methods = class
            .methods
            .iter()
            .enumerate()
            .filter(|(_, m)| m.name == target.name && m.descriptor == target.descriptor);
        let method = methods.next().map(|(index, m)| (index, m.access_flags));
        if methods.next().is_some() {
            return Err(invalid("ambiguous interface declaration"));
        }
        let mut parents = Vec::new();
        for parent in &class.interfaces {
            parents.push(self.visit(vm, &name, parent, target)?);
        }
        let declares_or_inherits = method.is_some_and(|(_, flags)| flags & 0xb == 1)
            || parents
                .iter()
                .any(|&index| self.nodes[index].declares_or_inherits);
        self.active.remove(&name);
        let index = self.nodes.len();
        self.indices.insert(name.clone(), index);
        self.nodes.push(Interface {
            name,
            parents,
            method,
            declares_or_inherits,
        });
        Ok(index)
    }

    fn default_method(&self, callback: Option<&MemberReference>) -> Result<(String, usize), Error> {
        // An abstract redeclaration also suppresses a less specific default.
        // Propagate shadowing through intermediate nodes with no declaration.
        let mut masked = vec![false; self.nodes.len()];
        let mut selected = None;
        for (index, node) in self.nodes.iter().enumerate().rev() {
            if bootstrap::owns(&node.name) {
                return Err(Error::JavaLinkingUnavailable(
                    "incomplete bootstrap default method inventory".into(),
                ));
            }
            let candidate = node.method.filter(|(_, flags)| flags & 0xb == 1);
            if masked[index] || candidate.is_some() {
                for &parent in &node.parents {
                    masked[parent] = true;
                }
            }
            if !masked[index] {
                if let Some((slot, flags)) = candidate {
                    if flags & 0x400 == 0 && selected.replace((node.name.clone(), slot)).is_some() {
                        return Err(invalid("conflicting interface defaults"));
                    }
                }
            }
        }
        selected.ok_or_else(|| {
            callback.map_or_else(
                || Error::JavaLinkingUnavailable("abstract interface method".into()),
                super::unregistered,
            )
        })
    }
}

// A host-supplied interface handle has no implementing class. Resolve
// defaults against the interface itself, including abstract redeclarations.
pub(super) fn resolve_handle(
    vm: &mut Engine,
    class: &str,
    owner: &str,
    target: &MemberReference,
) -> Result<(String, usize), Error> {
    let mut graph = Graph::default();
    graph.visit(vm, class, &format!("L{class};"), target)?;
    let symbolic = graph
        .indices
        .get(owner)
        .map(|&index| &graph.nodes[index])
        .ok_or_else(|| invalid("receiver does not implement referenced interface"))?;
    if symbolic.method.is_none_or(|(_, flags)| flags & 0xb != 1) {
        return Err(invalid("missing or nonvirtual interface callback"));
    }
    graph.default_method(Some(target))
}

pub(super) fn resolve(
    vm: &mut Engine,
    caller: &str,
    owner: &str,
    target: &MemberReference,
    chain: &[Level],
    nonvirtual: Option<u64>,
    native_entry: bool,
) -> Result<(String, usize), Error> {
    let mut graph = Graph::default();
    for level in chain {
        let class = vm.java_methods.classes[&level.class].definition.clone();
        for interface in &class.interfaces {
            graph.visit(vm, &level.class, interface, target)?;
        }
    }
    let index = graph
        .indices
        .get(owner)
        .ok_or_else(|| invalid("receiver does not implement referenced interface"))?;
    let symbolic = &graph.nodes[*index];
    if vm.java_methods.classes[owner].definition.access_flags & 1 == 0
        && !classes::same_package(caller, owner)
    {
        return Err(invalid("inaccessible symbolic interface"));
    }
    if !symbolic.declares_or_inherits || symbolic.method.is_some_and(|(_, flags)| flags & 0xb != 1)
    {
        return Err(Error::InvalidJavaMethod(format!(
            "missing or nonvirtual interface method {owner}->{}{} on {}",
            target.name, target.descriptor, chain[0].class
        )));
    }
    // JNI CallNonvirtual invokes the body identified by the method ID,
    // even if the receiver overrides that default.
    if let Some(mirror) = nonvirtual {
        if vm.classes.get(owner) != Some(&mirror) {
            return Err(invalid(
                "nonvirtual interface mirror and method ID disagree",
            ));
        }
        return symbolic
            .method
            .filter(|(_, flags)| flags & (0x400 | 0x10000) == 0)
            .map(|(slot, _)| (owner.to_owned(), slot))
            .ok_or_else(|| invalid("nonvirtual interface call requires a declared default"));
    }
    for level in chain {
        if let Some((slot, flags)) = level.declaration {
            if flags & 2 != 0 {
                continue;
            }
            if native_entry && flags & (1 | 8 | 0x400 | 0x10000) == (1 | 0x400) {
                return Err(super::unregistered(target));
            }
            if flags & (1 | 8 | 0x400 | 0x10000) != 1 {
                return Err(invalid(
                    "interface implementation must be public and concrete",
                ));
            }
            return Ok((level.class.clone(), slot));
        }
    }
    graph.default_method(native_entry.then_some(target))
}

// ART Class::FindVirtualMethodForInterfaceSuper searches the referenced
// interface, independent of overrides in the receiver or sibling interfaces.
pub(super) fn resolve_super(
    vm: &mut Engine,
    caller: &str,
    target: &MemberReference,
    receiver: &str,
) -> Result<(String, usize), Error> {
    archive::ensure_loaded(vm, caller)?;
    let definition = &vm.java_methods.classes[caller].definition;
    if !definition.interfaces.contains(&target.owner)
        || !crate::java::assignability::subtype(vm, receiver, caller)?
    {
        return Err(invalid(
            "invoke-super requires a direct interface of the caller",
        ));
    }
    let mut graph = Graph::default();
    let index = graph.visit(vm, caller, &target.owner, target)?;
    if graph.nodes[index]
        .method
        .is_some_and(|(_, flags)| flags & 0xb != 1)
    {
        return Err(invalid(
            "invoke-super requires an interface instance method",
        ));
    }
    graph.default_method(None)
}

// ART FindInterfaceMethodWithSignature first checks the queried interface,
// then virtual methods in parent-before-child interface table order.
pub(in crate::java) fn lookup(
    vm: &mut Engine,
    key: &crate::java::Key,
) -> Result<Option<(String, u32)>, Error> {
    let target = MemberReference {
        owner: format!("L{};", key.class),
        name: key.name.clone(),
        descriptor: key.descriptor.clone(),
    };
    let mut graph = Graph::default();
    let queried = graph.visit(vm, &key.class, &target.owner, &target)?;
    if let Some((_, flags)) = graph.nodes[queried].method {
        return Ok(Some((key.class.clone(), flags)));
    }
    for node in &graph.nodes[..queried] {
        if bootstrap::owns(&node.name) || vm.java_methods.classes[&node.name].source.is_none() {
            return Err(Error::JavaLinkingUnavailable(
                "incomplete parent interface inventory".into(),
            ));
        }
        if let Some((_, flags)) = node.method {
            if flags & (2 | 8) == 0 {
                return Ok(Some((node.name.clone(), flags)));
            }
        }
    }
    if crate::java::method_ids::object_declares(&key.name, &key.descriptor) {
        return Err(Error::JavaLinkingUnavailable(
            "interface lookup needs Object declaration".into(),
        ));
    }
    Ok(None)
}
