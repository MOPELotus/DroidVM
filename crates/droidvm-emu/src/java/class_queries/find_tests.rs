//! ART Android 16, `runtime/jni/jni_internal.cc`, lines 354–371 and 673–686.
use crate::java::{
    classes::{RuntimeClass, State},
    constructors::throwable::no_such_method,
    types,
};
use crate::{jni, Engine, Error, RegisterARM64};
use droidvm_apk::dex::Class;

fn declare_nonpublic(e: &mut Engine, name: &str) {
    declare(e, name, "java/lang/Object", &[], 0);
}

fn declare(e: &mut Engine, name: &str, parent: &str, interfaces: &[&str], flags: u32) {
    let class = RuntimeClass::new(Class {
        name: format!("L{name};"),
        parent: Some(format!("L{parent};")),
        interfaces: interfaces.iter().map(|name| format!("L{name};")).collect(),
        access_flags: flags,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![],
    })
    .unwrap();
    assert!(e.java_methods.classes.insert(name.into(), class).is_none());
}

fn invoke(e: &mut Engine, slot: u32, a: u64, b: u64) -> Result<u64, Error> {
    e.uc.reg_write(RegisterARM64::X1, a)?;
    e.uc.reg_write(RegisterARM64::X2, b)?;
    jni::call(e, slot)?;
    e.reg(0)
}

fn find(e: &mut Engine, name: &[u8]) -> Result<u64, Error> {
    let mut bytes = name.to_vec();
    bytes.push(0);
    let ptr = e.alloc_data(bytes.len() as u64, 8)?;
    e.write(ptr, &bytes)?;
    invoke(e, 6, ptr, 0)
}

// ART class_linker.cc:3654–3684, 6665–6733. Resolution visits the
// superclass and interfaces without running their class initializers.
fn assert_uninitialized(e: &Engine) {
    for (name, class) in &e.java_methods.classes {
        if name.starts_with("fixture/") || name == "java/lang/Object" {
            assert_eq!(class.state, State::Uninitialized, "{name}");
            assert!(!class.static_values_applied, "{name}");
        }
    }
}

fn reject_hierarchy(e: &mut Engine, name: &str) {
    let mirrors = e.classes.clone();
    assert!(find(e, name.as_bytes()).is_err(), "{name}");
    assert_eq!(e.classes, mirrors, "{name}");
    assert_uninitialized(e);
}

#[test]
fn missing_ancestor_or_interface_prevents_publication_of_a_declared_child() {
    for (parent, interfaces) in [
        ("fixture/Missing", &[][..]),
        ("java/lang/Object", &["fixture/Missing"][..]),
    ] {
        let mut e = Engine::new().unwrap();
        declare(&mut e, "fixture/Base", parent, interfaces, 1);
        declare(&mut e, "fixture/Child", "fixture/Base", &[], 1);
        reject_hierarchy(&mut e, "fixture/Child");
    }
}

// ART class_linker.cc:6736–6775, 7321–7332. Acyclic graphs can
// still violate the root, class kind, finality or visibility rules.
#[test]
fn object_must_be_the_only_class_without_a_superclass() {
    let mut e = Engine::new().unwrap();
    declare(&mut e, "fixture/Root", "java/lang/Object", &[], 1);
    let root = e.java_methods.classes.get_mut("fixture/Root").unwrap();
    std::sync::Arc::get_mut(&mut root.definition)
        .unwrap()
        .parent = None;
    reject_hierarchy(&mut e, "fixture/Root");

    // Invert the root edge instead of introducing a cycle.
    let object = e.java_methods.classes.get_mut("java/lang/Object").unwrap();
    std::sync::Arc::get_mut(&mut object.definition)
        .unwrap()
        .parent = Some("Lfixture/Root;".into());
    reject_hierarchy(&mut e, "java/lang/Object");
}

#[test]
fn final_superclasses_and_non_object_interface_parents_are_invalid() {
    for (base_flags, child_flags) in [(0x11, 1), (1, 0x601)] {
        let mut e = Engine::new().unwrap();
        declare(&mut e, "fixture/Base", "java/lang/Object", &[], base_flags);
        declare(&mut e, "fixture/Child", "fixture/Base", &[], child_flags);
        reject_hierarchy(&mut e, "fixture/Child");
    }
}

fn assert_incompatible(e: &mut Engine, name: &str, expected: &str) {
    assert_eq!(find(e, name.as_bytes()).unwrap(), 0);
    assert!(!e.classes.contains_key(name));
    assert!(!e.classes.contains_key("fixture/Child"));
    let thrown = jni::pending(e).unwrap();
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/IncompatibleClassChangeError")
    );
    assert_eq!(detail(e, thrown), expected);
    assert!(find(e, b"java/lang/Object").is_err());
    assert_eq!(jni::pending(e), Some(thrown));
    assert_eq!(e.pending_registration_failure(), None);
    jni::call(e, 17).unwrap();
    assert_eq!(jni::pending(e), None);
    assert_ne!(find(e, b"java/lang/Object").unwrap(), 0);
    assert_eq!(
        e.java_methods.classes["fixture/Child"].state,
        State::Uninitialized
    );
}

#[test]
fn superclass_interface_conflict_propagates_from_an_array_component() {
    let mut e = Engine::new().unwrap();
    declare(&mut e, "fixture/Base", "java/lang/Object", &[], 0x601);
    declare(&mut e, "fixture/Child", "fixture/Base", &[], 1);
    assert_incompatible(
        &mut e,
        "[[Lfixture/Child;",
        "Superclass fixture.Base of fixture.Child is an interface",
    );
}

#[test]
fn implemented_type_must_be_an_interface_even_if_already_resolved_as_a_parent() {
    let mut e = Engine::new().unwrap();
    declare(&mut e, "fixture/Base", "java/lang/Object", &[], 1);
    declare(
        &mut e,
        "fixture/Child",
        "fixture/Base",
        &["fixture/Base"],
        1,
    );
    assert_incompatible(
        &mut e,
        "fixture/Child",
        "Class fixture.Child implements non-interface class fixture.Base",
    );
}

#[test]
fn package_private_superclass_and_interface_are_inaccessible_across_packages() {
    for (parent, interfaces) in [
        ("fixture/hidden/Base", &[][..]),
        ("java/lang/Object", &["fixture/hidden/Contract"][..]),
    ] {
        let mut e = Engine::new().unwrap();
        declare_nonpublic(&mut e, "fixture/hidden/Base");
        declare(
            &mut e,
            "fixture/hidden/Contract",
            "java/lang/Object",
            &[],
            0x600,
        );
        declare(&mut e, "fixture/Child", parent, interfaces, 1);
        reject_hierarchy(&mut e, "fixture/Child");
    }
}

#[test]
fn package_access_is_checked_from_the_direct_subclass_on_each_edge() {
    let mut e = Engine::new().unwrap();
    declare_nonpublic(&mut e, "fixture/hidden/Base");
    declare(
        &mut e,
        "fixture/hidden/Contract",
        "java/lang/Object",
        &[],
        0x600,
    );
    declare(
        &mut e,
        "fixture/hidden/Bridge",
        "fixture/hidden/Base",
        &["fixture/hidden/Contract"],
        1,
    );
    declare(&mut e, "fixture/Child", "fixture/hidden/Bridge", &[], 1);
    for name in ["fixture/Child", "fixture/hidden/Bridge"] {
        let mirror = find(&mut e, name.as_bytes()).unwrap();
        assert_eq!(e.class_name(mirror).unwrap(), name);
        assert_uninitialized(&e);
    }
}

#[test]
fn nested_array_lookup_resolves_the_leaf_hierarchy_before_publishing_a_mirror() {
    let mut e = Engine::new().unwrap();
    declare(
        &mut e,
        "fixture/Leaf",
        "java/lang/Object",
        &["fixture/Contract"],
        1,
    );
    declare(
        &mut e,
        "fixture/Contract",
        "java/lang/Object",
        &["fixture/Missing"],
        0x601,
    );
    reject_hierarchy(&mut e, "[[Lfixture.Leaf;");
}

#[test]
fn direct_and_indirect_hierarchy_cycles_never_publish_a_mirror() {
    for parent in ["fixture/Child", "fixture/Base"] {
        let mut e = Engine::new().unwrap();
        declare(&mut e, "fixture/Child", parent, &[], 1);
        declare(&mut e, "fixture/Base", "fixture/Child", &[], 1);
        reject_hierarchy(&mut e, "fixture/Child");
    }

    let mut e = Engine::new().unwrap();
    declare(
        &mut e,
        "fixture/Child",
        "java/lang/Object",
        &["fixture/Left"],
        1,
    );
    for (name, parent) in [
        ("fixture/Left", "fixture/Right"),
        ("fixture/Right", "fixture/Left"),
    ] {
        declare(&mut e, name, "java/lang/Object", &[parent], 0x601);
    }
    reject_hierarchy(&mut e, "fixture/Child");
}

#[test]
fn interface_diamond_and_its_array_resolve_without_initialization() {
    let mut e = Engine::new().unwrap();
    declare(&mut e, "fixture/Root", "java/lang/Object", &[], 0x601);
    for name in ["fixture/Left", "fixture/Right"] {
        declare(&mut e, name, "java/lang/Object", &["fixture/Root"], 0x601);
    }
    declare(&mut e, "fixture/Base", "java/lang/Object", &[], 1);
    declare(
        &mut e,
        "fixture/Child",
        "fixture/Base",
        &["fixture/Left", "fixture/Right"],
        1,
    );

    for name in ["[[Lfixture/Child;", "fixture/Child"] {
        let mirror = find(&mut e, name.as_bytes()).unwrap();
        assert_eq!(e.class_name(mirror).unwrap(), name);
        assert_uninitialized(&e);
    }
}

#[test]
fn slashes_and_dots_share_a_mirror_but_not_a_frame_local_handle() {
    let mut e = Engine::new().unwrap();
    let raw = find(&mut e, b"java.lang.String").unwrap();
    assert_eq!(e.class_name(raw).unwrap(), "java/lang/String");
    assert_eq!(find(&mut e, b"java/lang/String").unwrap(), raw);
    assert_eq!(invoke(&mut e, 19, 2, 0).unwrap(), 0);
    let first = find(&mut e, b"java/lang/String").unwrap();
    let second = find(&mut e, b"java.lang.String").unwrap();
    assert_ne!(first, second);
    for local in [first, second] {
        assert_ne!(local, raw);
        assert_eq!(invoke(&mut e, 232, local, 0).unwrap(), 1);
        assert_eq!(invoke(&mut e, 24, local, raw).unwrap(), 1);
    }
    assert_eq!(invoke(&mut e, 20, 0, 0).unwrap(), 0);
    assert!(invoke(&mut e, 24, first, second).is_err());
    assert_eq!(find(&mut e, b"java.lang.String").unwrap(), raw);
    assert_eq!(e.classes.len(), 1);
    let class = &e.java_methods.classes["java/lang/String"];
    assert_eq!(class.state, State::Uninitialized);
    assert!(!class.static_values_applied);
}

#[test]
fn nonpublic_classes_and_reference_arrays_accept_modified_utf8_only() {
    let mut e = Engine::new().unwrap();
    let name = "fixture/数😀";
    declare_nonpublic(&mut e, name);
    // A supplementary code point must use two encoded UTF-16 surrogate units.
    assert!(find(&mut e, name.as_bytes()).is_err());
    assert!(e.classes.is_empty());
    let class = find(&mut e, b"fixture/\xe6\x95\xb0\xed\xa0\xbd\xed\xb8\x80").unwrap();
    assert_eq!(e.class_name(class).unwrap(), name);
    let array = find(&mut e, b"[[Lfixture.\xe6\x95\xb0\xed\xa0\xbd\xed\xb8\x80;").unwrap();
    assert_eq!(e.class_name(array).unwrap(), "[[Lfixture/数😀;");
    assert_ne!(class, array);
    assert_eq!(e.java_methods.classes[name].state, State::Uninitialized);
    assert!(!e.java_methods.classes[name].static_values_applied);
}

#[test]
fn bare_letter_is_a_reference_name_even_if_a_primitive_mirror_exists() {
    let mut e = Engine::new().unwrap();
    let primitive = types::resolve(&mut e, "Caller", "I").unwrap();
    assert!(find(&mut e, b"I").is_err());
    assert!(e.classes.is_empty());
    declare_nonpublic(&mut e, "I");
    let class = find(&mut e, b"I").unwrap();
    assert_ne!(primitive, class);
    assert_eq!(e.class_name(class).unwrap(), "I");
    let ints = find(&mut e, b"[I").unwrap();
    let references = find(&mut e, b"[LI;").unwrap();
    assert_ne!(ints, references);
    assert_eq!(e.class_name(ints).unwrap(), "[I");
    assert_eq!(e.class_name(references).unwrap(), "[LI;");
    assert_eq!(e.java_methods.classes["I"].state, State::Uninitialized);
    assert_eq!(types::resolve(&mut e, "Caller", "I").unwrap(), primitive);
}

#[test]
fn malformed_or_missing_classes_cannot_publish_mirrors() {
    let mut e = Engine::new().unwrap();
    let existing = find(&mut e, b"java/lang/Object").unwrap();
    let cursor = e.objects.next;
    let count = e.java_methods.classes.len();
    assert!(invoke(&mut e, 6, 0, 0).is_err());
    for name in [
        b"".as_slice(),
        b"unknown/Type",
        b"[[Lunknown/Type;",
        b"java//lang/String",
        b"Ljava/lang/String;",
        b"[java/lang/String",
        b"[Ljava/lang/String",
        b"[[L;",
        b"[[I;",
        b"[V",
        b"[",
        b"java/lang/Str\xc0\x80ing",
        b"java/lang/\xed\xa0\x80",
        b"java/lang/\xc1\x93tring",
    ] {
        assert!(find(&mut e, name).is_err(), "{name:?}");
    }
    assert!(find(&mut e, format!("{}I", "[".repeat(256)).as_bytes()).is_err());
    assert_eq!(e.classes.len(), 1);
    assert_eq!(e.classes["java/lang/Object"], existing);
    assert_eq!(e.java_methods.classes.len(), count);
    assert!(e.java_methods.primitive_classes.is_empty());
    assert_eq!(e.objects.next, cursor);
    assert_eq!(jni::pending(&e), None);
}

#[test]
fn pending_exception_blocks_find_without_replacing_the_exception_or_interning() {
    let mut e = Engine::new().unwrap();
    declare_nonpublic(&mut e, "fixture/Hidden");
    let original = no_such_method(&mut e, "missing").unwrap();
    jni::raise(&mut e, original).unwrap();
    let count = e.classes.len();
    assert!(find(&mut e, b"fixture/Hidden").is_err());
    assert_eq!(jni::pending(&e), Some(original));
    assert_eq!(e.classes.len(), count);
    assert!(!e.classes.contains_key("fixture/Hidden"));
    jni::call(&mut e, 17).unwrap();
    let mirror = find(&mut e, b"fixture/Hidden").unwrap();
    assert_eq!(e.class_name(mirror).unwrap(), "fixture/Hidden");
}

#[test]
fn class_names_use_registered_mirrors_and_never_guest_controlled_lengths() {
    let mut e = Engine::new().unwrap();
    let name = "java/lang/String";
    let class = find(&mut e, name.as_bytes()).unwrap();
    let global = invoke(&mut e, 21, class, 0).unwrap();
    e.write_u64(class, u64::MAX).unwrap();
    assert_eq!(e.class_name(global).unwrap(), name);
    let text = e.new_string(name).unwrap();
    assert!(e.class_name(text).is_err());
    let raw = e.new_object(16).unwrap();
    e.write(raw + jni::OBJ_HEADER, name.as_bytes()).unwrap();
    assert!(e.class_name(raw).is_err());
    invoke(&mut e, 22, global, 0).unwrap();
    assert!(e.class_name(global).is_err());
}

fn app_archive(dex: Vec<u8>) -> Engine {
    use crate::java::archive::{tests::apk, Archive};
    let (_dir, path, hash) = apk(&[("classes.dex", dex)]);
    let mut e = Engine::new().unwrap();
    e.java_methods.archive = Some(std::sync::Arc::new(Archive::open(&path, &hash).unwrap()));
    e.java_methods.source_apk = Some(hash);
    e.java_methods.app_prefix = Some("test/".into());
    e
}

fn detail(e: &Engine, object: u64) -> String {
    use crate::java::values::Value;
    let key = (
        "java/lang/Throwable".into(),
        "detailMessage".into(),
        "Ljava/lang/String;".into(),
    );
    let Value::Reference(message) = e.java_instances.values[&object].fields[&key] else {
        panic!("expected a Throwable detail message");
    };
    String::from_utf16(&crate::strings::contents(e, message).unwrap()).unwrap()
}

#[test]
fn missing_declared_application_class_raises_until_cleared_without_interning_a_mirror() {
    let mut e = app_archive(crate::java::tests::minimal_dex());
    assert_eq!(find(&mut e, b"test/Missing").unwrap(), 0);
    let thrown = jni::pending(&e).unwrap();
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/ClassNotFoundException")
    );
    assert_eq!(detail(&e, thrown), "test.Missing");
    assert!(!e.classes.contains_key("test/Missing"));
    assert!(!e.java_methods.classes.contains_key("test/Missing"));
    assert!(find(&mut e, b"test/Class").is_err());
    assert_eq!(jni::pending(&e), Some(thrown));
    jni::call(&mut e, 17).unwrap();
    assert_eq!(jni::pending(&e), None);
    let class = find(&mut e, b"test/Class").unwrap();
    assert_eq!(e.class_name(class).unwrap(), "test/Class");
    assert_eq!(
        e.java_methods.classes["test/Class"].state,
        State::Uninitialized
    );
}

#[test]
fn unresolved_application_ancestors_preserve_the_lookup_cause() {
    use crate::java::values::Value;
    for (parent, interfaces) in [
        ("test/Absent", &[][..]),
        ("java/lang/Object", &["test/Absent"][..]),
    ] {
        let mut e = app_archive(crate::java::tests::minimal_dex());
        declare(&mut e, "test/Base", parent, interfaces, 1);
        declare(&mut e, "test/Child", "test/Base", &[], 1);
        assert_eq!(find(&mut e, b"test/Child").unwrap(), 0);
        let error = jni::pending(&e).unwrap();
        assert_eq!(
            e.pending_exception_class(),
            Some("java/lang/NoClassDefFoundError")
        );
        assert_eq!(detail(&e, error), "Failed resolution of: Ltest/Absent;");
        let key = (
            "java/lang/Throwable".into(),
            "cause".into(),
            "Ljava/lang/Throwable;".into(),
        );
        let Value::Reference(cause) = e.java_instances.values[&error].fields[&key] else {
            panic!("missing lookup cause");
        };
        assert_eq!(
            e.java_instances.values[&cause].class,
            "java/lang/ClassNotFoundException"
        );
        assert_eq!(detail(&e, cause), "test.Absent");
        assert_eq!(e.pending_registration_failure(), None);
        for owner in ["test/Child", "test/Base"] {
            assert!(!e.classes.contains_key(owner));
            assert_eq!(e.java_methods.classes[owner].state, State::Uninitialized);
        }
        jni::call(&mut e, 17).unwrap();
        assert_ne!(find(&mut e, b"test/Class").unwrap(), 0);
    }
}

#[test]
fn unmodeled_ancestor_or_corrupt_archive_is_not_a_linkage_exception() {
    for (dex, parent) in [
        (crate::java::tests::minimal_dex(), "android/unknown/Parent"),
        (vec![0; 112], "test/Parent"),
    ] {
        let mut e = app_archive(dex);
        declare(&mut e, "test/Child", parent, &[], 1);
        assert!(find(&mut e, b"test/Child").is_err());
        assert_eq!(jni::pending(&e), None);
        assert!(!e.classes.contains_key("test/Child"));
    }
}

#[test]
fn missing_application_array_components_keep_the_leaf_exception() {
    let mut e = app_archive(crate::java::tests::minimal_dex());
    for name in ["[Ltest/Missing;", "[[Ltest.Missing;"] {
        assert_eq!(find(&mut e, name.as_bytes()).unwrap(), 0);
        let object = jni::pending(&e).unwrap();
        assert_eq!(
            e.pending_exception_class(),
            Some("java/lang/ClassNotFoundException")
        );
        assert_eq!(detail(&e, object), "test.Missing");
        for missing in ["test/Missing", "[Ltest/Missing;", "[[Ltest/Missing;"] {
            assert!(!e.classes.contains_key(missing));
        }
        jni::call(&mut e, 17).unwrap();
    }
    assert_ne!(find(&mut e, b"[[Ltest.Class;").unwrap(), 0);
}

#[test]
fn unknown_out_of_scope_names_arrays_and_unbound_profiles_stay_vm_errors() {
    let mut e = app_archive(crate::java::tests::minimal_dex());
    for name in [
        b"test2/Missing".as_slice(),
        b"java/lang/Unknown",
        b"[Ltest2/Missing;",
        b"[[Ljava.lang.Unknown;",
    ] {
        assert!(find(&mut e, name).is_err(), "{name:?}");
        assert_eq!(jni::pending(&e), None);
        assert!(e.classes.is_empty());
    }
    e.java_methods.app_prefix = None;
    assert!(find(&mut e, b"test/Missing").is_err());
    assert_eq!(jni::pending(&e), None);
    assert!(e.classes.is_empty());
}

#[test]
fn corrupt_dex_cannot_prove_that_an_application_class_is_missing() {
    let mut e = app_archive(vec![0; 112]);
    for name in [
        b"test/Missing".as_slice(),
        b"test/Class",
        b"[Ltest/Missing;",
    ] {
        assert!(find(&mut e, name).is_err());
        assert_eq!(jni::pending(&e), None);
        assert!(e.classes.is_empty());
    }
}

#[test]
fn missing_hierarchy_reports_the_immediate_edge_even_for_indirect_dependencies() {
    for (parent, interfaces, edge) in [
        ("fixture/Missing", &[][..], "super"),
        ("java/lang/Object", &["fixture/Missing"][..], "interface"),
    ] {
        let mut e = crate::java::dex_file::sample_engine();
        declare(&mut e, "fixture/Base", parent, interfaces, 1);
        declare(&mut e, "fixture/Child", "fixture/Base", &[], 1);
        let failure = super::assignability::resolve_hierarchy(&mut e, "fixture/Child")
            .unwrap()
            .unwrap();
        assert_eq!(failure.to_string(),format!("fixture/Base --{edge}--> fixture/Missing (no framework declaration or bound DEX definition)"));
        assert_uninitialized(&e);
    }
}

#[test]
fn handler_callback_links_through_an_implementing_parent_without_initialization() {
    const CALLBACK: &str = "android/os/Handler$Callback";
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    declare(
        &mut e,
        "fixture/Base",
        "java/lang/Object",
        &[CALLBACK],
        0x401,
    );
    declare(&mut e, "fixture/Child", "fixture/Base", &[], 0x401);
    let name = e.new_string("android.os.Handler$Callback").unwrap();
    let loader = e.boot_class_loader().unwrap();
    let mirror = super::for_loader(&mut e, name, false, loader).unwrap();
    assert_eq!(
        super::class_loader(&mut e, mirror).unwrap(),
        e.boot_class_loader().unwrap()
    );
    assert_ne!(find(&mut e, b"fixture/Child").unwrap(), 0);
    assert!(super::assignability::subtype(&mut e, "fixture/Child", CALLBACK).unwrap());
    let class = &e.java_methods.classes[CALLBACK];
    assert_eq!(class.state, State::Uninitialized);
    assert_eq!(class.definition.access_flags, 0x601);
    assert!(!class.declares_defaults());
    let [method] = class.definition.methods.as_slice() else {
        panic!("expected one callback method")
    };
    assert_eq!(method.name, "handleMessage");
    assert_eq!(method.descriptor, "(Landroid/os/Message;)Z");
    assert_eq!(method.access_flags, 0x401);
}
