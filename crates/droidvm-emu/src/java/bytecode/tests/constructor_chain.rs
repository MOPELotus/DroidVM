//! The same method index resolves independently in each constructor's DEX.
use super::*;
use crate::java::{
    classes::{RuntimeClass, State},
    instances::Construction,
    method_ids, Key,
};
use crate::{jni, Engine, RegisterARM64};
use droidvm_apk::dex::Class;

const CHILD: &str = "test/Child";
const PARENT: &str = "base/Parent";
const OBJECT: &str = "java/lang/Object";

fn install(e: &mut Engine, child_target: &str, parent_access: u32) {
    for (owner, parent, target, access, entry, invoke) in [
        (PARENT, OBJECT, OBJECT, parent_access, "classes.dex", 0x0176),
        (CHILD, PARENT, child_target, 1, "classes2.dex", 0x1070),
    ] {
        // v0 is this. Each method@0 references its own super constructor.
        let mut ctor = ordinary("()V", 1, 1, &[invoke, 0, 0, 0x000e]);
        ctor.name = "<init>".into();
        ctor.access_flags = 0x1_0000 | access;
        ctor.code.as_mut().unwrap().outgoing = 1;
        let mut class = RuntimeClass::new(Class {
            name: format!("L{owner};"),
            parent: Some(format!("L{parent};")),
            interfaces: vec![],
            access_flags: 1,
            static_values_offset: 0,
            fields: vec![],
            methods: vec![ctor],
        })
        .unwrap();
        let mut source = bootstrap_method_source(&format!("L{target};"), "<init>", "V", "V");
        source.entry = entry.into();
        class.source = Some(Arc::new(source));
        e.java_methods.classes.insert(owner.into(), class);
    }
}

fn new_child(e: &mut Engine) -> Result<u64, Error> {
    let class = e.intern_class(CHILD)?;
    let key = Key {
        class: CHILD.into(),
        name: "<init>".into(),
        descriptor: "()V".into(),
        is_static: false,
    };
    let id = method_ids::intern(e, &key)?;
    e.uc.reg_write(RegisterARM64::X1, class)?;
    e.uc.reg_write(RegisterARM64::X2, id)?;
    e.set_ret(0)?;
    jni::call(e, 28)?;
    e.reg(0)
}

#[test]
fn new_object_completes_both_dex_constructors_and_object_on_the_same_receiver() {
    for access in [1, 4] {
        // public or protected parent constructor
        let mut e = Engine::new().unwrap();
        install(&mut e, PARENT, access);
        let id = new_child(&mut e).unwrap();
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.class, CHILD);
        assert_eq!(instance.construction, Construction::Complete);
        assert_eq!(instance.constructed_owners.len(), 3);
        for owner in [OBJECT, PARENT, CHILD] {
            assert!(instance.constructed_owners.contains(owner));
            assert_eq!(e.java_methods.classes[owner].state, State::Initialized);
        }
        assert_eq!(e.java_methods.execution_steps, 4);
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn map_identity_keys_require_unmodified_object_methods_through_both_dex_files() {
    use crate::java::bootstrap::{hash_map, new_default};
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    install(&mut e, PARENT, 1);
    let first = new_child(&mut e).unwrap();
    let other = new_child(&mut e).unwrap();
    let map = new_default(&mut e, "java/util/HashMap", "Ljava/util/HashMap;").unwrap();
    assert_eq!(
        hash_map::access(&mut e, map, first, Some(other)).unwrap(),
        0
    );
    assert_eq!(hash_map::access(&mut e, map, first, None).unwrap(), other);
    assert!(!hash_map::contains_key(&mut e, map, other).unwrap());
    assert_eq!(hash_map::remove(&mut e, map, first).unwrap(), other);
    assert!(!hash_map::contains_key(&mut e, map, first).unwrap());
}

#[test]
fn map_key_overrides_on_the_parent_or_leaf_stop_before_hashing() {
    use crate::java::bootstrap::{hash_map, new_default};
    for owner in [CHILD, PARENT] {
        for (name, sig, inputs) in [
            ("equals", "(Ljava/lang/Object;)Z", 2),
            ("hashCode", "()I", 1),
        ] {
            let mut e = Engine::new().unwrap();
            install(&mut e, PARENT, 1);
            let class = e.java_methods.classes.get_mut(owner).unwrap();
            let mut method = ordinary(sig, inputs, inputs, &[0x0012, 0x000f]);
            method.name = name.into();
            method.access_flags = 1;
            Arc::make_mut(&mut class.definition).methods.push(method);
            let key = new_child(&mut e).unwrap();
            let map = new_default(&mut e, "java/util/HashMap", "Ljava/util/HashMap;").unwrap();
            assert!(matches!(
                hash_map::access(&mut e, map, key, Some(key)),
                Err(Error::JavaLinkingUnavailable(_))
            ));
            assert!(e.java_instances.values[&key].identity_hash.is_none());
            assert_eq!(
                hash_map::integer(&e, map, "java/util/HashMap", "size").unwrap(),
                0
            );
        }
    }
}

#[test]
fn skipping_a_parent_without_dex_or_calling_a_private_constructor_fails_before_super() {
    for (target, access) in [(OBJECT, 1), (PARENT, 2)] {
        let mut e = Engine::new().unwrap();
        install(&mut e, target, access);
        if target == OBJECT {
            e.java_methods.classes.get_mut(PARENT).unwrap().source = None;
        }
        assert!(matches!(
            new_child(&mut e),
            Err(Error::InvalidJavaMethod(_))
        ));
        assert_eq!(e.reg(0).unwrap(), 0);
        let failed = e
            .java_instances
            .values
            .values()
            .find(|v| v.class == CHILD)
            .unwrap();
        assert_eq!(failed.construction, Construction::Failed);
        assert!(failed.constructed_owners.is_empty());
        assert_eq!(e.java_methods.execution_steps, 1);
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
        assert_eq!(jni::pending(&e), None);
    }
}

fn install_boot_parent(e: &mut Engine, parent: &str, shorty: &str, argument: u16) {
    let descriptor = format!("L{parent};");
    let source = bootstrap_method_source(&descriptor, "<init>", "V", shorty);
    let mut ctor = if shorty == "V" {
        ordinary("()V", 1, 1, &[0x0176, 0, 0, 0x000e])
    } else {
        // const/4 v0, argument; invoke-direct {v1 (this), v0}, method@0
        ordinary(
            "()V",
            2,
            1,
            &[0x0012 | argument << 12, 0x2070, 0, 1, 0x000e],
        )
    };
    ctor.name = "<init>".into();
    ctor.access_flags = 0x1_0001;
    ctor.code.as_mut().unwrap().outgoing = shorty.len() as u16;
    let mut class = RuntimeClass::new(Class {
        name: format!("L{CHILD};"),
        parent: Some(descriptor),
        interfaces: vec![],
        access_flags: 1,
        static_values_offset: 0,
        fields: vec![],
        methods: vec![ctor],
    })
    .unwrap();
    class.source = Some(Arc::new(source));
    e.java_methods.classes.insert(CHILD.into(), class);
}

#[test]
fn list_super_constructors_write_the_original_child_and_share_default_storage() {
    use crate::java::values::Value;
    const LIST: &str = "java/util/ArrayList";
    const ABSTRACT: &str = "java/util/AbstractList";
    const ELEMENTS: &str = "[Ljava/lang/Object;";
    for parent in [LIST, ABSTRACT] {
        let mut e = Engine::new().unwrap();
        install_boot_parent(&mut e, parent, "V", 0);
        let first = new_child(&mut e).unwrap();

        // Seed a second receiver to distinguish AbstractList's explicit
        // modCount assignment from the default zero of fresh storage.
        let mirror = e.intern_class(CHILD).unwrap();
        let key = Key {
            class: CHILD.into(),
            name: "<init>".into(),
            descriptor: "()V".into(),
            is_static: false,
        };
        let ctor = e.java_methods.ids[&key];
        e.uc.reg_write(RegisterARM64::X1, mirror).unwrap();
        jni::call(&mut e, 27).unwrap();
        let second = e.reg(0).unwrap();
        assert_ne!(first, second);
        let count = (ABSTRACT.into(), "modCount".into(), "I".into());
        let fields = &mut e.java_instances.values.get_mut(&second).unwrap().fields;
        *fields.get_mut(&count).unwrap() = Value::Int(7);
        e.uc.reg_write(RegisterARM64::X1, second).unwrap();
        e.uc.reg_write(RegisterARM64::X2, mirror).unwrap();
        e.uc.reg_write(RegisterARM64::X3, ctor).unwrap();
        let next = e.objects.next;
        jni::call(&mut e, 91).unwrap();
        assert_eq!(e.objects.next, next);
        for id in [first, second] {
            let instance = &e.java_instances.values[&id];
            assert_eq!(instance.class, CHILD);
            assert_eq!(instance.construction, Construction::Complete);
            assert_eq!(instance.fields[&count], Value::Int(0));
            assert_eq!(
                instance.constructed_owners.len(),
                4 + usize::from(parent == LIST)
            );
            for owner in [OBJECT, "java/util/AbstractCollection", ABSTRACT, CHILD] {
                assert!(instance.constructed_owners.contains(owner));
            }
            if parent == LIST {
                assert!(instance.constructed_owners.contains(LIST));
                let shared = &e.java_methods.classes[LIST].fields
                    [&("DEFAULTCAPACITY_EMPTY_ELEMENTDATA".into(), ELEMENTS.into())];
                assert_ne!(shared, &Value::Reference(0));
                assert_eq!(
                    &instance.fields[&(LIST.into(), "elementData".into(), ELEMENTS.into())],
                    shared
                );
            }
        }
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn boolean_super_constructor_applies_both_values_to_the_child_instance() {
    use crate::java::values::Value;
    const ATOMIC: &str = "java/util/concurrent/atomic/AtomicBoolean";
    for value in [0, 1] {
        let mut e = Engine::new().unwrap();
        install_boot_parent(&mut e, ATOMIC, "VZ", value);
        let id = new_child(&mut e).unwrap();
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.class, CHILD);
        assert_eq!(instance.construction, Construction::Complete);
        assert_eq!(instance.constructed_owners.len(), 3);
        for owner in [OBJECT, ATOMIC, CHILD] {
            assert!(instance.constructed_owners.contains(owner));
        }
        assert_eq!(
            instance.fields[&(ATOMIC.into(), "value".into(), "I".into())],
            Value::Int(i32::from(value))
        );
        assert_eq!(jni::pending(&e), None);
    }
}

#[test]
fn unsupported_list_capacity_constructor_cannot_fall_back_to_the_no_arg_body() {
    let mut e = Engine::new().unwrap();
    // ArrayList.<init>(I)V is declared and modelled now. SparseArray still
    // declares only its no-arg constructor, so it stays the probe for "an
    // undeclared bootstrap constructor must never fall back to that body".
    install_boot_parent(&mut e, "android/util/SparseArray", "VI", 1);
    assert!(new_child(&mut e).is_err());
    assert_eq!(e.reg(0).unwrap(), 0);
    let failed = e
        .java_instances
        .values
        .values()
        .find(|v| v.class == CHILD)
        .unwrap();
    assert_eq!(failed.construction, Construction::Failed);
    assert!(failed.constructed_owners.is_empty());
    assert_eq!(e.java_methods.execution_depth, 0);
    assert_eq!(e.java_methods.frames, Vec::new());
}

fn class_loader_call(
    caller: &'static str,
) -> impl Fn(&mut Engine, u64, u16) -> Result<Returned, Error> {
    let source = bootstrap_method_source(
        "Ljava/lang/Class;",
        "getClassLoader",
        "Ljava/lang/ClassLoader;",
        "L",
    );
    move |e, mirror, opcode| {
        let mut m = ordinary(
            "(Ljava/lang/Class;)Ljava/lang/ClassLoader;",
            1,
            1,
            &[opcode, 0, 0, 0x0c, 0x11],
        );
        m.code.as_mut().unwrap().outgoing = 1;
        execute_static(
            caller,
            &m,
            Some(&source),
            &[Register::Reference(mirror)],
            Some(e),
        )
    }
}

#[test]
fn dex_get_class_loader_distinguishes_boot_primitive_and_application_mirrors() {
    let mut e = Engine::new().unwrap();
    install(&mut e, PARENT, 1);
    let run = class_loader_call(CHILD);
    for ty in ["I", "V"] {
        let mirror = crate::java::types::resolve(&mut e, CHILD, ty).unwrap();
        assert_eq!(run(&mut e, mirror, 0x106e).unwrap(), Returned::Reference(0));
    }
    assert_eq!(
        e.java_methods.classes["java/lang/BootClassLoader"].state,
        State::Uninitialized
    );
    for ty in ["java/lang/Object", "[I", "[[Ljava/lang/String;"] {
        let mirror = e.intern_class(ty).unwrap();
        let value = run(&mut e, mirror, 0x0174).unwrap();
        assert_eq!(value, Returned::Reference(e.boot_class_loader().unwrap()));
    }
    for ty in [CHILD, "[Ltest/Child;"] {
        let mirror = e.intern_class(ty).unwrap();
        assert!(matches!(
            run(&mut e, mirror, 0x106e),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
    assert_eq!(e.java_methods.classes[CHILD].state, State::Uninitialized);
}

#[test]
fn dex_get_class_loader_returns_the_bound_loader_for_apk_classes_and_arrays() {
    const APP: &str = "test/Class";
    let mut e = crate::java::dex_file::loader_fixture();
    let (loader, dex) = e
        .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
        .unwrap();
    e.bind_apk_class_loader(loader, dex).unwrap();
    let boot = e.boot_class_loader().unwrap();
    assert_ne!(loader, boot);
    let run = class_loader_call(APP);
    for (ty, expected) in [
        ("[[Ltest/Class;", loader),
        ("[Ltest/Class;", loader),
        ("Ltest/Class;", loader),
        ("[[Ljava/lang/String;", boot),
        ("[I", boot),
    ] {
        let mirror = crate::java::types::resolve(&mut e, APP, ty).unwrap();
        for opcode in [0x106e, 0x0174] {
            assert_eq!(
                run(&mut e, mirror, opcode).unwrap(),
                Returned::Reference(expected),
                "{ty} with opcode {opcode:#x}"
            );
        }
    }
    assert_eq!(e.java_methods.classes[APP].state, State::Uninitialized);
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(jni::pending(&e), None);
    e.close_apk_dex(dex).unwrap();
}

#[test]
fn application_super_attachment_preserves_first_non_null_context() {
    const WRAPPER: &str = "Landroid/content/ContextWrapper;";
    const APP: &str = "Landroid/app/Application;";
    let mut e = Engine::new().unwrap();
    install(&mut e, PARENT, 1);
    let parent = e.java_methods.classes.get_mut(PARENT).unwrap();
    Arc::get_mut(&mut parent.definition).unwrap().parent = Some(APP.into());
    parent.source = Some(Arc::new(bootstrap_method_source(APP, "<init>", "V", "V")));
    let app = new_child(&mut e).unwrap();
    let base = new_child(&mut e).unwrap();
    let run = |e: &mut Engine, value: Option<u64>, owner: &str, virtual_call: bool| {
        let (mut m, source, args) = if let Some(id) = value {
            (
                ordinary(
                    "(Landroid/content/Context;)V",
                    2,
                    2,
                    &[if virtual_call { 0x206e } else { 0x206f }, 0, 0x10, 0x0e],
                ),
                bootstrap_method_source(owner, "attachBaseContext", "V", "VL"),
                vec![Register::Reference(app), Register::Reference(id)],
            )
        } else {
            (
                ordinary(
                    "()Landroid/content/Context;",
                    1,
                    1,
                    &[if virtual_call { 0x0174 } else { 0x0175 }, 0, 0, 0x0c, 0x11],
                ),
                bootstrap_method_source(owner, "getBaseContext", "Landroid/content/Context;", "L"),
                vec![Register::Reference(app)],
            )
        };
        m.access_flags = 1;
        m.code.as_mut().unwrap().outgoing = args.len() as u16;
        let frame = prepare_frame(
            Cow::Borrowed(PARENT),
            MethodRef::Borrowed(&m),
            Some(SourceRef::Borrowed(&source)),
            &args,
            Some(e),
            false,
        )?;
        execute_entry(frame, Some(e))
    };
    assert_eq!(
        run(&mut e, None, APP, false).unwrap(),
        Returned::Reference(0)
    );
    assert_eq!(
        run(&mut e, Some(0), WRAPPER, false).unwrap(),
        Returned::Void
    );
    assert_eq!(
        run(&mut e, Some(base), WRAPPER, true).unwrap(),
        Returned::Void
    );
    assert_eq!(
        run(&mut e, None, WRAPPER, true).unwrap(),
        Returned::Reference(base)
    );
    let Err(Error::UncaughtJavaException { object }) = run(&mut e, Some(0), APP, false) else {
        panic!("duplicate attach must throw")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/IllegalStateException"
    );
    assert_eq!(
        run(&mut e, None, WRAPPER, false).unwrap(),
        Returned::Reference(base)
    );
    assert!(jni::pending(&e).is_none());
}

#[test]
fn context_super_call_selects_intervening_override_and_checks_protected_access() {
    const APP: &str = "Landroid/app/Application;";
    let mut e = Engine::new().unwrap();
    install(&mut e, PARENT, 1);
    let parent = e.java_methods.classes.get_mut(PARENT).unwrap();
    let definition = Arc::get_mut(&mut parent.definition).unwrap();
    definition.parent = Some(APP.into());
    let mut method = ordinary("(Landroid/content/Context;)V", 2, 2, &[0x0e]);
    method.access_flags = 4;
    method.name = "attachBaseContext".into();
    definition.methods.push(method);
    parent.source = Some(Arc::new(bootstrap_method_source(APP, "<init>", "V", "V")));
    let app = new_child(&mut e).unwrap();
    let source = bootstrap_method_source(
        "Landroid/content/ContextWrapper;",
        "attachBaseContext",
        "V",
        "VL",
    );
    let run = |e: &mut Engine, caller: &'static str, opcode| {
        let mut m = ordinary(
            "(Landroid/content/Context;)V",
            2,
            2,
            &[opcode, 0, 0x10, 0x0e],
        );
        m.access_flags = 1;
        m.code.as_mut().unwrap().outgoing = 2;
        let frame = prepare_frame(
            Cow::Borrowed(caller),
            MethodRef::Borrowed(&m),
            Some(SourceRef::Borrowed(&source)),
            &[Register::Reference(app), Register::Reference(app)],
            Some(e),
            false,
        )?;
        execute_entry(frame, Some(e))
    };
    assert!(matches!(
        run(&mut e, OBJECT, 0x206e),
        Err(Error::InvalidJavaMethod(_))
    ));
    assert_eq!(run(&mut e, CHILD, 0x206f).unwrap(), Returned::Void);
    // The intervening implementation is empty, so the wrapper must remain unbound.
    let field = (
        "android/content/ContextWrapper".into(),
        "mBase".into(),
        "Landroid/content/Context;".into(),
    );
    assert_eq!(
        e.java_instances.values[&app].fields[&field],
        crate::java::values::Value::Reference(0)
    );
}

#[test]
fn application_attach_dispatches_override_before_storing_package() {
    const APP: &str = "Landroid/app/Application;";
    for fail in [false, true] {
        let (mut e, _, pkg, _, _, ctx) = crate::java::application::context_fixture();
        install(&mut e, PARENT, 1);
        let parent = e.java_methods.classes.get_mut(PARENT).unwrap();
        Arc::get_mut(&mut parent.definition).unwrap().parent = Some(APP.into());
        parent.source = Some(Arc::new(bootstrap_method_source(APP, "<init>", "V", "V")));
        let mut units = vec![0x206f, 0, 0x10];
        if fail {
            // A second super call throws IllegalStateException.
            units.extend_from_slice(&[0x206f, 0, 0x10]);
        }
        units.push(0x000e);
        let mut method = ordinary("(Landroid/content/Context;)V", 2, 2, &units);
        method.access_flags = 4;
        method.name = "attachBaseContext".into();
        method.code.as_mut().unwrap().outgoing = 2;
        Arc::get_mut(&mut parent.definition)
            .unwrap()
            .methods
            .push(method);
        let app = new_child(&mut e).unwrap();
        // Swap the synthetic one-method DEX fixture after construction so
        // method@0 now references Application.attachBaseContext.
        let parent = e.java_methods.classes.get_mut(PARENT).unwrap();
        parent.source = Some(Arc::new(bootstrap_method_source(
            APP,
            "attachBaseContext",
            "V",
            "VL",
        )));
        let result = e.attach_application_context(app, ctx);
        if fail {
            assert!(
                result
                    .as_ref()
                    .unwrap_err()
                    .uncaught_java_object()
                    .is_some(),
                "{result:?}"
            );
        } else {
            result.unwrap();
        }
        let fields = &e.java_instances.values[&app].fields;
        assert_eq!(
            fields[&(
                "android/content/ContextWrapper".into(),
                "mBase".into(),
                "Landroid/content/Context;".into()
            )],
            crate::java::values::Value::Reference(ctx)
        );
        assert_eq!(
            fields[&(
                "android/app/Application".into(),
                "mLoadedApk".into(),
                "Landroid/app/LoadedApk;".into()
            )],
            crate::java::values::Value::Reference(if fail { 0 } else { pkg })
        );
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
    }
}

#[test]
fn subclass_and_plain_thread_local_share_one_hash_sequence() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    install_boot_parent(&mut e, "java/lang/ThreadLocal", "V", 0);
    let first = e.new_thread_local().unwrap();
    let child = new_child(&mut e).unwrap();
    let last = e.new_thread_local().unwrap();
    let hash = |id| {
        let obj = &e.java_instances.values[&id];
        assert!(obj.constructed_owners.contains("java/lang/ThreadLocal"));
        let crate::java::values::Value::Int(h) = obj.fields[&(
            "java/lang/ThreadLocal".into(),
            "threadLocalHashCode".into(),
            "I".into(),
        )] else {
            panic!()
        };
        h
    };
    assert_eq!(hash(first).wrapping_add(0x61c8_8647), hash(child));
    assert_eq!(hash(child).wrapping_add(0x61c8_8647), hash(last));
}

#[test]
fn declared_constructor_uses_local_dex_slot_without_active_initialization() {
    use crate::java::class_queries::reflection;
    use crate::java::{arrays, class_queries::declared_constructor, values::Value};
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    install(&mut e, PARENT, 1);
    let child = e.java_methods.classes.get_mut(CHILD).unwrap();
    child.source = Some(Arc::new(bootstrap_method_source(
        "Ltest/Child;",
        "<init>",
        "V",
        "V",
    )));
    let mirror = e.intern_class(CHILD).unwrap();
    let empty = arrays::allocate(&mut e, CHILD, "[Ljava/lang/Class;", 0).unwrap();
    let a = declared_constructor(&mut e, mirror, 0).unwrap();
    let b = declared_constructor(&mut e, mirror, empty).unwrap();
    assert_ne!(a, b);
    let get = |id, key: &str, ty: &str| {
        e.java_instances.values[&id].fields
            [&("java/lang/reflect/Executable".into(), key.into(), ty.into())]
            .clone()
    };
    assert_eq!(get(a, "artMethod", "J"), get(b, "artMethod", "J"));
    assert_ne!(get(a, "artMethod", "J"), Value::Long(0));
    assert_eq!(
        get(a, "declaringClass", "Ljava/lang/Class;"),
        Value::Reference(mirror)
    );
    assert_eq!(get(a, "accessFlags", "I"), Value::Int(0x10001));
    assert_eq!(get(a, "dexMethodIndex", "I"), Value::Int(0));
    assert!(!reflection::access(&e, a).unwrap());
    reflection::set_access(&mut e, a, true).unwrap();
    assert!(reflection::access(&e, a).unwrap());
    assert!(!reflection::access(&e, b).unwrap());
    reflection::set_access(&mut e, a, false).unwrap();
    assert!(!reflection::access(&e, a).unwrap());
    assert!(reflection::set_access(&mut e, mirror, true).is_err());
    let params = arrays::allocate(&mut e, CHILD, "[Ljava/lang/Class;", 1).unwrap();
    for value in [0, mirror] {
        arrays::put_reference(&mut e, params, 0, value).unwrap();
        let Err(Error::UncaughtJavaException { object }) =
            declared_constructor(&mut e, mirror, params)
        else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NoSuchMethodException"
        );
    }
    assert_eq!(e.java_methods.classes[CHILD].state, State::Uninitialized);
}

#[test]
fn append_object_executes_the_receivers_dex_override() {
    let mut e = Engine::new().unwrap();
    install(&mut e, PARENT, 1);
    let id = new_child(&mut e).unwrap();
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    let mut text = ordinary("()Ljava/lang/String;", 2, 1, &[0x001a, 4, 0x0011]);
    text.name = "toString".into();
    text.access_flags = 1;
    Arc::get_mut(&mut class.definition)
        .unwrap()
        .methods
        .push(text);
    class.source = Some(Arc::new(string_literal_source(
        "classes2.dex",
        4,
        b"override",
        8,
    )));
    let builder = crate::java::bootstrap::new_default(
        &mut e,
        "java/lang/StringBuilder",
        "Ljava/lang/StringBuilder;",
    )
    .unwrap();
    crate::java::builder::append_object(&mut e, builder, id).unwrap();
    let result = crate::java::builder::to_string(&mut e, builder).unwrap();
    assert_eq!(
        String::from_utf16(&crate::strings::contents(&e, result).unwrap()).unwrap(),
        "override"
    );
    assert_eq!(e.java_methods.frames, Vec::new());
    assert_eq!(e.java_methods.execution_depth, 0);
}

#[test]
fn declared_method_uses_exact_dex_parameters_without_initializing_owner() {
    use crate::java::{arrays, class_queries::reflection::declared_method, values::Value};
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    install(&mut e, PARENT, 1);
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    let mut m = ordinary("()I", 1, 0, &[0x1012, 0x000f]);
    m.name = "example".into();
    m.access_flags = 9;
    Arc::get_mut(&mut class.definition).unwrap().methods.push(m);
    class.source = Some(Arc::new(bootstrap_method_source(
        "Ltest/Child;",
        "example",
        "I",
        "I",
    )));
    let mirror = e.intern_class(CHILD).unwrap();
    let name = e.new_string("example").unwrap();
    let first = declared_method(&mut e, mirror, name, 0).unwrap();
    let empty = arrays::allocate(&mut e, CHILD, "[Ljava/lang/Class;", 0).unwrap();
    let second = declared_method(&mut e, mirror, name, empty).unwrap();
    assert_ne!(first, second);
    let field = |id, n: &str, d: &str| {
        e.java_instances.values[&id].fields
            [&("java/lang/reflect/Executable".into(), n.into(), d.into())]
            .clone()
    };
    assert_eq!(
        e.java_instances.values[&first].class,
        "java/lang/reflect/Method"
    );
    assert_eq!(field(first, "accessFlags", "I"), Value::Int(9));
    assert_eq!(field(first, "dexMethodIndex", "I"), Value::Int(0));
    assert_eq!(
        field(first, "artMethod", "J"),
        field(second, "artMethod", "J")
    );
    let params = arrays::allocate(&mut e, CHILD, "[Ljava/lang/Class;", 1).unwrap();
    arrays::put_reference(&mut e, params, 0, mirror).unwrap();
    let ctor = e.new_string("<init>").unwrap();
    for (n, p, expected) in [
        (name, params, "java/lang/NoSuchMethodException"),
        (ctor, 0, "java/lang/NoSuchMethodException"),
        (0, 0, "java/lang/NullPointerException"),
    ] {
        let Err(Error::UncaughtJavaException { object }) = declared_method(&mut e, mirror, n, p)
        else {
            panic!()
        };
        assert_eq!(e.java_instances.values[&object].class, expected);
    }
    assert_eq!(e.java_methods.classes[CHILD].state, State::Uninitialized);
}

#[test]
fn public_method_search_and_invoke() {
    use crate::java::{
        arrays, bootstrap, boxed,
        class_queries::reflection::{declared_method, invoke, public_method, set_access},
    };
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    install(&mut e, PARENT, 1);
    let class = e.java_methods.classes.get_mut(PARENT).unwrap();
    let mut m = ordinary("()I", 1, 0, &[0x1012, 0x000f]);
    m.name = "example".into();
    m.access_flags = 9;
    Arc::get_mut(&mut class.definition).unwrap().methods.push(m);
    class.source = Some(Arc::new(bootstrap_method_source(
        "Lbase/Parent;",
        "example",
        "I",
        "I",
    )));
    let parent = e.intern_class(PARENT).unwrap();
    let child = e.intern_class(CHILD).unwrap();
    let name = e.new_string("example").unwrap();
    public_method(&mut e, parent, name, 0).unwrap();
    let inherited = public_method(&mut e, child, name, 0).unwrap();
    set_access(&mut e, inherited, true).unwrap();
    let result = invoke(&mut e, inherited, 0, 0).unwrap();
    assert_eq!(boxed::int_value(&mut e, result).unwrap(), 1);
    let params = arrays::allocate(&mut e, CHILD, "[Ljava/lang/Class;", 1).unwrap();
    arrays::put_reference(&mut e, params, 0, parent).unwrap();
    let absent = e.new_string("absent").unwrap();
    let missing = |e: &Engine, r: Result<u64, Error>| {
        let Err(Error::UncaughtJavaException { object }) = r else {
            panic!("{r:?}")
        };
        assert_eq!(
            e.java_instances.values[&object].class,
            "java/lang/NoSuchMethodException"
        );
    };
    for r in [
        declared_method(&mut e, child, name, 0),
        public_method(&mut e, parent, name, params),
        public_method(&mut e, child, absent, 0),
    ] {
        missing(&e, r);
    }
    Arc::make_mut(&mut e.java_methods.classes.get_mut(PARENT).unwrap().definition).methods[1]
        .access_flags = 10;
    declared_method(&mut e, parent, name, 0).unwrap();
    let r = public_method(&mut e, parent, name, 0);
    missing(&e, r);
    assert!(!bootstrap::class_query_declared(
        &e,
        "java/lang/Class",
        "getMethod",
        "(Ljava/lang/String;[Ljava/lang/Class;Z)Ljava/lang/reflect/Method;"
    )
    .unwrap());
}

#[test]
fn application_on_create_allows_empty_framework_body_only_for_valid_receivers() {
    let mut e = Engine::new().unwrap();
    install_boot_parent(&mut e, "android/app/Application", "V", 0);
    let app = new_child(&mut e).unwrap();
    e.call_application_on_create(app).unwrap();
    let unrelated =
        crate::java::bootstrap::new_default(&mut e, OBJECT, "Ljava/lang/Object;").unwrap();
    for id in [0, unrelated, u64::MAX] {
        assert!(e.call_application_on_create(id).is_err());
    }
    for state in [
        Construction::Allocated,
        Construction::Running(e.current_tid),
        Construction::Failed,
    ] {
        e.java_instances.values.get_mut(&app).unwrap().construction = state;
        assert!(matches!(
            e.call_application_on_create(app),
            Err(Error::InvalidJavaObject(_))
        ));
    }
}

#[test]
fn application_on_create_dispatches_inherited_dex_override_and_preserves_throw() {
    const APP: &str = "Landroid/app/Application;";
    for fail in [false, true] {
        let mut e = Engine::new().unwrap();
        install(&mut e, PARENT, 1);
        let parent = e.java_methods.classes.get_mut(PARENT).unwrap();
        Arc::get_mut(&mut parent.definition).unwrap().parent = Some(APP.into());
        parent.source = Some(Arc::new(bootstrap_method_source(APP, "<init>", "V", "V")));
        // invoke-super {v0}, Application.onCreate; throw null or return-void.
        let mut units = vec![0x106f, 0, 0];
        if fail {
            units.extend_from_slice(&[0x0012, 0x0027]);
        } else {
            units.push(0x000e);
        }
        let mut method = ordinary("()V", 1, 1, &units);
        method.access_flags = 1;
        method.name = "onCreate".into();
        method.code.as_mut().unwrap().outgoing = 1;
        Arc::get_mut(&mut parent.definition)
            .unwrap()
            .methods
            .push(method);
        let app = new_child(&mut e).unwrap();
        e.java_methods.classes.get_mut(PARENT).unwrap().source =
            Some(Arc::new(bootstrap_method_source(APP, "onCreate", "V", "V")));
        let result = e.call_application_on_create(app);
        if fail {
            let err = result.unwrap_err();
            let object = err.uncaught_java_object().unwrap();
            assert!(err.to_string().contains("java/lang/NullPointerException"));
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/NullPointerException"
            );
            assert_eq!(jni::pending(&e), Some(object));
            assert!(matches!(
                e.call_application_on_create(app),
                Err(Error::JniContext(_))
            ));
            assert_eq!(jni::pending(&e), Some(object));
        } else {
            result.unwrap();
            assert_eq!(e.java_methods.execution_steps, 2);
            assert_eq!(jni::pending(&e), None);
        }
        assert_eq!(e.java_methods.execution_depth, 0);
        assert_eq!(e.java_methods.frames, Vec::new());
    }
}

#[test]
fn factory_loader_override_may_delegate_but_cannot_replace_the_bound_loader() {
    const FACTORY: &str = "android/app/AppComponentFactory";
    const INFO: &str = "android/content/pm/ApplicationInfo";
    for (body, outcome) in [
        // invoke-super {this, loader, info}, move-result-object, return-object
        (&[0x306f, 0, 0x210, 0x000c, 0x0011][..], "delegate"),
        (&[0x0012, 0x0011], "null"),
        (&[0x0012, 0x0027], "throw"),
        (&[], "inherit"),
    ] {
        let mut e = crate::java::dex_file::loader_fixture();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        let (loader, dex) = e
            .open_installed_path_class_loader_without_oat("/guest/base.apk", None, "/guest/data")
            .unwrap();
        e.bind_apk_class_loader(loader, dex).unwrap();
        let info = crate::java::bootstrap::new_default(&mut e, INFO, &format!("L{INFO};")).unwrap();
        install_boot_parent(&mut e, FACTORY, "V", 0);
        let child = e.java_methods.classes.get_mut(CHILD).unwrap();
        if !body.is_empty() {
            let base = factory::definitions(FACTORY)
                .find(|m| m.name == "instantiateClassLoader")
                .unwrap();
            let mut method = ordinary(&base.descriptor, 3, 3, body);
            method.access_flags = 1;
            method.name = base.name;
            method.code.as_mut().unwrap().outgoing = 3;
            Arc::get_mut(&mut child.definition)
                .unwrap()
                .methods
                .push(method);
        }
        let instance = new_child(&mut e).unwrap();
        e.java_methods.classes.get_mut(CHILD).unwrap().source =
            Some(Arc::new(bootstrap_method_source(
                "Landroid/app/AppComponentFactory;",
                "instantiateClassLoader",
                "Ljava/lang/ClassLoader;",
                "LLL",
            )));
        let result = factory::select_loader(&mut e, instance, loader, info);
        match outcome {
            "delegate" => {
                assert_eq!(result.unwrap(), loader);
                assert_eq!(e.java_methods.execution_steps, 3);
            }
            "null" => assert!(
                matches!(result, Err(Error::InvalidJavaObject(reason)) if reason == "unbound application loader")
            ),
            "throw" => assert!(
                matches!(result, Err(Error::UncaughtJavaException { .. })),
                "{result:?}"
            ),
            "inherit" => assert_eq!(result.unwrap(), loader),
            _ => unreachable!(),
        }
        let other = e.boot_class_loader().unwrap();
        assert!(factory::select_loader(&mut e, instance, other, info).is_err());
        crate::java::dex_file::check_bound_loader(&e, loader).unwrap();
        e.close_apk_dex(dex).unwrap();
    }
}

#[test]
fn launcher_callback_subclass_runs_the_implicit_public_constructor() {
    const CALLBACK: &str = "android/content/pm/LauncherApps$Callback";
    let mut e = Engine::new().unwrap();
    install_boot_parent(&mut e, CALLBACK, "V", 0);
    assert_ne!(
        e.java_methods.classes[CALLBACK].definition.access_flags & 0x400,
        0
    );
    let id = new_child(&mut e).unwrap();
    let instance = &e.java_instances.values[&id];
    assert_eq!(instance.construction, Construction::Complete);
    for owner in [OBJECT, CALLBACK, CHILD] {
        assert!(instance.constructed_owners.contains(owner));
    }
}

#[test]
fn broadcast_receiver_subclass_runs_the_base_constructor_with_explicit_debug_flag() {
    use crate::java::values::Value;
    const RECEIVER: &str = "android/content/BroadcastReceiver";
    for enabled in [false, true] {
        let mut e = Engine::new().unwrap();
        e.configure_debug_store_enabled(enabled).unwrap();
        install_boot_parent(&mut e, RECEIVER, "V", 0);
        let id = new_child(&mut e).unwrap();
        let instance = &e.java_instances.values[&id];
        assert_eq!(instance.construction, Construction::Complete);
        for owner in [OBJECT, RECEIVER, CHILD] {
            assert!(instance.constructed_owners.contains(owner));
        }
        assert_eq!(
            instance.fields[&(
                RECEIVER.into(),
                "mPendingResult".into(),
                "Landroid/content/BroadcastReceiver$PendingResult;".into()
            )],
            Value::Reference(0)
        );
        assert_eq!(
            instance.fields[&(RECEIVER.into(), "mDebugUnregister".into(), "Z".into())],
            Value::Boolean(false)
        );
        assert_eq!(
            e.java_methods.classes[RECEIVER].fields[&("DEBUG_STORE_ENABLED".into(), "Z".into())],
            Value::Boolean(enabled)
        );
        assert_eq!(
            e.java_methods.classes["android/app/LoadedApk"].state,
            State::Uninitialized
        );
        assert!(
            crate::java::bootstrap::new_default(&mut e, RECEIVER, &format!("L{RECEIVER};"))
                .is_err()
        );
    }
    let mut e = Engine::new().unwrap();
    install_boot_parent(&mut e, RECEIVER, "V", 0);
    assert!(
        matches!(new_child(&mut e), Err(Error::JavaClassInitializationUnavailable(name)) if name == RECEIVER)
    );
    assert_eq!(e.java_methods.classes[RECEIVER].state, State::Uninitialized);
    e.configure_debug_store_enabled(false).unwrap();
    new_child(&mut e).unwrap();
    assert!(e.configure_debug_store_enabled(true).is_err());
}

mod provider;
mod reflected_throw;

#[test]
fn context_get_string_dispatches_overridden_resources_and_dereferences_the_result() {
    use crate::java::bytecode::native_virtual::context;
    const OWNER: &str = "android/content/Context";
    let (mut e, _, _, _, _, ctx) = crate::java::application::context_fixture();
    install_boot_parent(&mut e, "android/app/Application", "V", 0);
    let class = e.java_methods.classes.get_mut(CHILD).unwrap();
    // Return null from a real DEX getResources override, bypassing the wrapper.
    let mut method = ordinary("()Landroid/content/res/Resources;", 1, 1, &[0x0012, 0x0011]);
    method.name = "getResources".into();
    method.access_flags = 1;
    Arc::get_mut(&mut class.definition)
        .unwrap()
        .methods
        .push(method);
    let app = new_child(&mut e).unwrap();
    e.attach_application_context(app, ctx).unwrap();
    let target = droidvm_apk::dex::MemberReference {
        owner: format!("L{OWNER};"),
        name: "getString".into(),
        descriptor: "(I)Ljava/lang/String;".into(),
    };
    assert!(context::is_query(&target));
    let result = context::jni_query(&mut e, &target, app, &[Register::Word(1)]);
    let Err(Error::UncaughtJavaException { object }) = result else {
        panic!("{result:?}")
    };
    assert_eq!(
        e.java_instances.values[&object].class,
        "java/lang/NullPointerException"
    );
    assert!(matches!(
        context::jni_query(&mut e, &target, app, &[]),
        Err(Error::InvalidJavaMethod(_))
    ));
}

mod activity_service;
mod ipc_cache;
mod receiver;

#[test]
fn launcher_registration_adds_one_async_handler_before_requesting_the_transaction() {
    use crate::java::{
        array_list,
        bytecode::{jni_virtual, Register, Returned},
        monitor,
        values::Value,
    };
    use droidvm_apk::dex::MemberReference;
    let (mut e, ctx, key) = launcher_fixture();
    let target = MemberReference {
        owner: "Landroid/content/Context;".into(),
        name: "getSystemService".into(),
        descriptor: "(Ljava/lang/String;)Ljava/lang/Object;".into(),
    };
    let lookup = |e: &mut Engine| {
        let Returned::Reference(id) = crate::java::bytecode::native_virtual::context::jni_query(
            e,
            &target,
            ctx,
            &[Register::Reference(key)],
        )
        .unwrap() else {
            panic!()
        };
        id
    };
    let launcher = lookup(&mut e);
    assert_eq!(launcher, lookup(&mut e));
    install_boot_parent(&mut e, "android/content/pm/LauncherApps$Callback", "V", 0);
    let callback = new_child(&mut e).unwrap();
    let target = MemberReference {
        owner: "Landroid/content/pm/LauncherApps;".into(),
        name: "registerCallback".into(),
        descriptor: "(Landroid/content/pm/LauncherApps$Callback;)V".into(),
    };
    let register =
        |e: &mut Engine, id| jni_virtual::invoke(e, &target, launcher, &[Register::Reference(id)]);
    assert!(matches!(register(&mut e, 0), Ok(Some(Returned::Void))));
    let result = register(&mut e, callback);
    assert!(
        matches!(&result,Err(Error::JavaLinkingUnavailable(msg)) if msg.contains("addOnAppsChangedListener")),
        "{result:?}"
    );
    assert!(monitor::unlocked(&e, launcher).unwrap());
    assert!(matches!(
        register(&mut e, callback),
        Ok(Some(Returned::Void))
    ));
    let Value::Reference(list) = e.java_instances.values[&launcher].fields[&(
        "android/content/pm/LauncherApps".into(),
        "mCallbacks".into(),
        "Ljava/util/List;".into(),
    )] else {
        panic!()
    };
    let items = array_list::contents(&e, list).unwrap();
    assert_eq!(items.len(), 1);
    let looper = e.my_looper().unwrap();
    let obj = &e.java_instances.values[&items[0]];
    for (owner, name, ty, value) in [
        (
            "android/os/Handler",
            "mAsynchronous",
            "Z",
            Value::Boolean(true),
        ),
        (
            "android/os/Handler",
            "mLooper",
            "Landroid/os/Looper;",
            Value::Reference(looper),
        ),
        (
            "android/content/pm/LauncherApps$CallbackMessageHandler",
            "mCallback",
            "Landroid/content/pm/LauncherApps$Callback;",
            Value::Reference(callback),
        ),
    ] {
        assert_eq!(obj.fields[&(owner.into(), name.into(), ty.into())], value);
    }
}

fn launcher_fixture() -> (Engine, u64, u64) {
    let (mut e, _, _, _, _, ctx) = crate::java::application::context_fixture();
    std::mem::swap(
        &mut e.properties,
        &mut crate::java::bootstrap::concurrent_map::tests::fixture().properties,
    );
    e.configure_ipc_cache_flags(crate::IpcCacheFlags {
        application_shared_memory_enabled: Some(true),
        pic_uses_shared_memory: Some(true),
        pic_isolate_cache_by_uid: Some(true),
        pic_isolated_cache_statistics: Some(true),
    })
    .unwrap();
    e.bind_launcher_apps_service(0).unwrap();
    e.bind_user_manager_service(2).unwrap();
    let mut entries = vec![];
    for (name, desc) in [
        ("launcherapps", "android.content.pm.ILauncherApps"),
        ("user", "android.os.IUserManager"),
    ] {
        let key = e.new_string(name).unwrap();
        let desc = e.new_string(desc).unwrap();
        entries.push((key, e.new_local_binder(desc).unwrap()));
    }
    e.init_binder_service_cache(&entries).unwrap();
    (e, ctx, entries[0].0)
}

#[test]
fn public_method_prefers_the_subinterface_and_rejects_null_parameters() {
    use crate::java::{arrays, class_queries::reflection::public_method, values::Value};

    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    install(&mut e, PARENT, 1);
    for (owner, parents) in [
        ("test/Root", vec![]),
        ("test/Specific", vec!["Ltest/Root;".into()]),
        ("test/Leaf", vec!["Ltest/Specific;".into()]),
    ] {
        let mut declaration = ordinary("()I", 1, 1, &[0x1012, 0x000f]);
        declaration.name = "example".into();
        declaration.access_flags = 0x401;
        declaration.code = None;
        let mut class = RuntimeClass::new(Class {
            name: format!("L{owner};"),
            parent: Some("Ljava/lang/Object;".into()),
            interfaces: parents,
            access_flags: 0x601,
            static_values_offset: 0,
            fields: vec![],
            methods: if owner == "test/Leaf" {
                vec![]
            } else {
                vec![declaration]
            },
        })
        .unwrap();
        class.source = Some(Arc::new(bootstrap_method_source(
            &format!("L{owner};"),
            "example",
            "I",
            "I",
        )));
        e.java_methods.classes.insert(owner.into(), class);
    }
    for (owner, interface) in [(PARENT, "Ltest/Root;"), (CHILD, "Ltest/Leaf;")] {
        Arc::make_mut(&mut e.java_methods.classes.get_mut(owner).unwrap().definition)
            .interfaces
            .push(interface.into());
    }
    let child = e.intern_class(CHILD).unwrap();
    let name = e.new_string("example").unwrap();
    let method = public_method(&mut e, child, name, 0).unwrap();
    let specific = e.intern_class("test/Specific").unwrap();
    assert_eq!(
        e.java_instances.values[&method].fields[&(
            "java/lang/reflect/Executable".into(),
            "declaringClass".into(),
            "Ljava/lang/Class;".into()
        )],
        Value::Reference(specific)
    );

    let params = arrays::allocate(&mut e, CHILD, "[Ljava/lang/Class;", 1).unwrap();
    for (key, types, exception) in [
        (name, params, "java/lang/NoSuchMethodException"),
        (0, 0, "java/lang/NullPointerException"),
    ] {
        let Err(Error::UncaughtJavaException { object }) = public_method(&mut e, child, key, types)
        else {
            panic!("expected {exception}");
        };
        assert_eq!(e.java_instances.values[&object].class, exception);
    }
}
