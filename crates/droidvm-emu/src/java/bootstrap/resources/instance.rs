//! Resources.java:342 and ResourcesManager.java:2056. Pre-GC registration.
#[cfg(test)]
mod style_tests;
mod theme;
use super::{
    assign, construct, new_default, Engine, Error, Value, BACKING, COLLECTION, OBJ, OWNER, SET,
};
use crate::java::{
    array_list,
    bootstrap::{boolean, weak_map},
    monitor,
};

const POOL: &str = "Landroid/util/Pools$SynchronizedPool;";
const LIST: &str = "Ljava/util/ArrayList;";
const LOADER: &str = "Ljava/lang/ClassLoader;";
const QUEUE: &str = "Ljava/lang/ref/ReferenceQueue;";
const REF: &str = "java/lang/ref/Reference";

fn reference(e: &Engine, id: u64, owner: &str, name: &str, ty: &str) -> Result<u64, Error> {
    match e
        .java_instances
        .values
        .get(&id)
        .and_then(|o| o.fields.get(&(owner.into(), name.into(), ty.into())))
    {
        Some(&Value::Reference(v)) if v != 0 => Ok(v),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

fn add_history(e: &mut Engine, id: u64) -> Result<(), Error> {
    let Value::Reference(set) =
        e.java_methods.classes[OWNER].fields[&("sResourcesHistory".into(), SET.into())]
    else {
        return Err(weak_map::invalid());
    };
    let lock = reference(e, set, COLLECTION, "mutex", OBJ)?;
    monitor::synchronized(e, lock, |e| {
        let backing = reference(e, set, COLLECTION, "c", "Ljava/util/Collection;")?;
        let map = reference(e, backing, BACKING, "m", "Ljava/util/Map;")?;
        let yes = boolean::value_of(e, true)?;
        weak_map::insert_fresh(e, map, id, yes)
    })
}

fn register(e: &mut Engine, manager: u64, id: u64) -> Result<(), Error> {
    let field = |name, ty| reference(e, manager, "android/app/ResourcesManager", name, ty);
    let lock = field("mLock", OBJ)?;
    let list = field("mAllResourceReferences", LIST)?;
    let queue = field("mAllResourceReferencesQueue", QUEUE)?;
    monitor::synchronized(e, lock, |e| {
        if weak_map::get(e, queue, "head", "Ljava/lang/ref/Reference;")? != Value::Reference(0) {
            return Err(Error::JavaLinkingUnavailable(
                "resources reference cleanup".into(),
            ));
        }
        append_reference(e, id, list, queue)
    })
}

fn append_reference(e: &mut Engine, id: u64, list: u64, queue: u64) -> Result<(), Error> {
    let weak = construct(e, &[REF, "java/lang/ref/WeakReference"], |e, weak, c| {
        if c == REF {
            assign(e, weak, c, "referent", OBJ, Value::Reference(id))?;
            assign(e, weak, c, "queue", QUEUE, Value::Reference(queue))?;
        }
        Ok(())
    })?;
    array_list::append(e, list, weak)
}

// Resources.java:374–401. The initial wrapper has no themes to rebase.
fn bind(
    e: &mut Engine,
    id: u64,
    implementation: u64,
    count: i32,
    callbacks: u64,
) -> Result<(), Error> {
    let ty = "Landroid/content/res/ResourcesImpl;";
    let cb = "Landroid/content/res/Resources$UpdateCallbacks;";
    if weak_map::get(e, id, "mCallbacks", cb)? != Value::Reference(0)
        || weak_map::get(e, id, "mResourcesImpl", ty)? != Value::Reference(0)
    {
        return Err(Error::InvalidJavaObject("resources already bound".into()));
    }
    let themes = reference(e, id, OWNER, "mThemeRefs", LIST)?;
    monitor::synchronized(e, themes, |e| {
        if !array_list::contents(e, themes)?.is_empty() {
            return Err(Error::JavaLinkingUnavailable(
                "resource theme rebase".into(),
            ));
        }
        assign(e, id, OWNER, "mBaseApkAssetsSize", "I", Value::Int(count))?;
        assign(
            e,
            id,
            OWNER,
            "mResourcesImpl",
            ty,
            Value::Reference(implementation),
        )?;
        assign(e, id, OWNER, "mCallbacks", cb, Value::Reference(callbacks))
    })
}

fn create(e: &mut Engine, loader: u64, register_paths: bool) -> Result<u64, Error> {
    construct(e, &[OWNER], |e, id, c| {
        for (name, ty) in [
            ("mUpdateLock", OBJ),
            ("mTypedArrayPool", POOL),
            ("mTmpValueLock", OBJ),
            ("mTmpValue", "Landroid/util/TypedValue;"),
            ("mThemeRefs", LIST),
        ] {
            let value = if ty == POOL {
                e.new_synchronized_pool(5)?
            } else {
                new_default(e, c, ty)?
            };
            assign(e, id, c, name, ty, Value::Reference(value))?;
        }
        assign(e, id, c, "mThemeRefsNextFlushSize", "I", Value::Int(32))?;
        assign(e, id, c, "mClassLoader", LOADER, Value::Reference(loader))?;
        add_history(e, id)?;
        let manager = e.resources_manager()?;
        if register_paths {
            register(e, manager, id)?;
        }
        Ok(())
    })
}

impl Engine {
    /// ResourcesManager.java:965–973. Non-activity, no compatibility override,
    /// before the first GC. The caller supplies an isolated static implementation.
    pub fn new_static_application_resources(
        &mut self,
        loader: u64,
        implementation: u64,
        register_paths: bool,
    ) -> Result<u64, Error> {
        let assets = reference(
            self,
            implementation,
            "android/content/res/ResourcesImpl",
            "mAssets",
            "Landroid/content/res/AssetManager;",
        )?;
        let count = self.application_asset_count(assets, loader)?;
        let manager = self.resources_manager()?;
        let field = |key, ty| reference(self, manager, "android/app/ResourcesManager", key, ty);
        let lock = field("mLock", OBJ)?;
        let list = field("mResourceReferences", LIST)?;
        let queue = field("mResourcesReferencesQueue", QUEUE)?;
        let callbacks = field(
            "mUpdateCallbacks",
            "Landroid/app/ResourcesManager$UpdateHandler;",
        )?;
        monitor::synchronized(self, lock, |e| {
            if weak_map::get(e, queue, "head", "Ljava/lang/ref/Reference;")? != Value::Reference(0)
            {
                return Err(Error::JavaLinkingUnavailable(
                    "resources reference cleanup".into(),
                ));
            }
            let id = create(e, loader, register_paths)?;
            bind(e, id, implementation, count, callbacks)?;
            append_reference(e, id, list, queue)?;
            Ok(id)
        })
    }

    /// Construct the application resources wrapper before setting its implementation.
    /// The caller supplies the build flag for registering all resource paths.
    pub fn new_detached_resources(
        &mut self,
        loader: u64,
        register_paths: bool,
    ) -> Result<u64, Error> {
        self.installed_apk_paths(loader)?;
        create(self, loader, register_paths)
    }
}

#[test]
fn resource_history_and_optional_manager_list_are_distinct() {
    use crate::java::arrays;
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let loader = e.boot_class_loader().unwrap();
    let a = create(&mut e, loader, false).unwrap();
    let manager = e.resources_manager().unwrap();
    let get = |e: &Engine, id, name, ty| weak_map::get(e, id, name, ty).unwrap();
    let Value::Reference(list) = get(&e, manager, "mAllResourceReferences", LIST) else {
        panic!()
    };
    assert_eq!(array_list::contents(&e, list).unwrap(), Vec::<u64>::new());
    let b = create(&mut e, loader, true).unwrap();
    let refs = array_list::contents(&e, list).unwrap();
    assert_eq!(refs.len(), 1);
    assert_eq!(reference(&e, refs[0], REF, "referent", OBJ).unwrap(), b);
    assert_eq!(
        Value::Reference(reference(&e, refs[0], REF, "queue", QUEUE).unwrap()),
        get(&e, manager, "mAllResourceReferencesQueue", QUEUE)
    );
    assert_eq!(get(&e, b, "mClassLoader", LOADER), Value::Reference(loader));
    assert_eq!(
        get(
            &e,
            b,
            "mResourcesImpl",
            "Landroid/content/res/ResourcesImpl;"
        ),
        Value::Reference(0)
    );
    assert_eq!(get(&e, b, "mThemeRefsNextFlushSize", "I"), Value::Int(32));
    for (name, ty) in [
        ("mUpdateLock", OBJ),
        ("mTmpValueLock", OBJ),
        ("mTypedArrayPool", POOL),
        ("mThemeRefs", LIST),
    ] {
        assert_ne!(get(&e, a, name, ty), get(&e, b, name, ty));
    }
    let Value::Reference(pool) = get(&e, b, "mTypedArrayPool", POOL) else {
        panic!()
    };
    let array = reference(
        &e,
        pool,
        "android/util/Pools$SimplePool",
        "mPool",
        "[Ljava/lang/Object;",
    )
    .unwrap();
    assert_eq!(arrays::length(&e, array).unwrap(), 5);
    let Value::Reference(wrapper) =
        e.java_methods.classes[OWNER].fields[&("sResourcesHistory".into(), SET.into())]
    else {
        panic!()
    };
    let backing = reference(&e, wrapper, COLLECTION, "c", "Ljava/util/Collection;").unwrap();
    let map = reference(&e, backing, BACKING, "m", "Ljava/util/Map;").unwrap();
    assert_eq!(get(&e, map, "size", "I"), Value::Int(2));
    let Value::Reference(table) = get(&e, map, "table", "[Ljava/util/WeakHashMap$Entry;") else {
        panic!()
    };
    let yes = boolean::value_of(&mut e, true).unwrap();
    let mut seen = Vec::new();
    for bucket in 0..16 {
        let mut entry = arrays::get_reference(&e, table, bucket).unwrap();
        while entry != 0 {
            assert_eq!(get(&e, entry, "value", OBJ), Value::Reference(yes));
            seen.push(reference(&e, entry, REF, "referent", OBJ).unwrap());
            let Value::Reference(next) = get(&e, entry, "next", "Ljava/util/WeakHashMap$Entry;")
            else {
                panic!()
            };
            entry = next;
        }
    }
    assert!(seen.contains(&a) && seen.contains(&b));
}
