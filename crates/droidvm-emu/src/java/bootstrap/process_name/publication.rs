//! Android 16 LoadedApk.java:1474–1495, ContextImpl.java:3708–3709,
//! ActivityThread.java:7790–7799,9159–9160. Primary application only.
mod receiver;
use super::{
    fields, member, thread, Engine, Error, Operand, DATA, DATA_T, PKG, STRING, THREAD, THREAD_T,
};
use crate::java::{
    array_list,
    bootstrap::{array_map, instrumentation},
    instances::Construction,
    monitor,
};

const PACKAGE: &str = "android/app/LoadedApk";
const CONTEXT: &str = "android/app/ContextImpl";
const WRAPPER: &str = "android/content/ContextWrapper";
const BASE: &str = "Landroid/content/Context;";
const APPLICATION: &str = "android/app/Application";
const APP: &str = "Landroid/app/Application;";
const MAP: &str = "Landroid/util/ArrayMap;";
const LIST: &str = "Ljava/util/ArrayList;";

fn read(e: &mut Engine, obj: u64, owner: &str, key: &str, ty: &str) -> Result<u64, Error> {
    match fields::read_instance(e, owner, &member(owner, key, ty), 2, obj)? {
        Operand::Reference(value) => Ok(value),
        _ => Err(Error::InvalidJavaField(key.into())),
    }
}

fn cache(e: &mut Engine) -> Result<u64, Error> {
    match fields::read(e, PACKAGE, &member(PACKAGE, "sApplications", MAP), 2)? {
        Operand::Reference(id) if id != 0 => Ok(id),
        _ => Err(Error::InvalidJavaField("sApplications".into())),
    }
}

impl Engine {
    fn check_primary_context(&mut self, at: u64, pkg: u64, context: u64) -> Result<u64, Error> {
        let main = self.main_looper()?;
        if main == 0
            || self.my_looper()? != main
            || thread(self)? != at
            || ![at, pkg, context].iter().all(|id| {
                self.java_instances
                    .values
                    .get(id)
                    .is_some_and(|o| o.construction == Construction::Complete)
            })
        {
            return Err(Error::InvalidJavaObject(
                "expected complete objects on the attached main thread".into(),
            ));
        }
        let data = read(self, at, THREAD, "mBoundApplication", DATA_T)?;
        if data == 0 {
            return Err(Error::InvalidJavaObject("unbound ActivityThread".into()));
        }
        for (obj, owner, key, ty, expected) in [
            (at, THREAD, "mLooper", "Landroid/os/Looper;", main),
            (data, DATA, "info", PKG, pkg),
            (pkg, PACKAGE, "mActivityThread", THREAD_T, at),
            (context, CONTEXT, "mMainThread", THREAD_T, at),
            (context, CONTEXT, "mPackageInfo", PKG, pkg),
            (context, CONTEXT, "mOuterContext", BASE, context),
            (pkg, PACKAGE, "mApplication", APP, 0),
            (at, THREAD, "mInitialApplication", APP, 0),
        ] {
            if read(self, obj, owner, key, ty)? != expected {
                return Err(Error::InvalidJavaObject(format!(
                    "unexpected {owner}.{key} before publication"
                )));
            }
        }
        Ok(data)
    }

    /// Android 16 ActivityThread.java:7700–7707,7752–7758,7790.
    /// Install default instrumentation before constructing the application.
    pub fn initialize_default_instrumentation(
        &mut self,
        at: u64,
        pkg: u64,
        context: u64,
    ) -> Result<u64, Error> {
        let data = self.check_primary_context(at, pkg, context)?;
        if read(
            self,
            data,
            DATA,
            "instrumentationName",
            "Landroid/content/ComponentName;",
        )? != 0
        {
            return Err(Error::JavaLinkingUnavailable(
                "custom instrumentation".into(),
            ));
        }
        let ty = instrumentation::TYPE;
        if read(self, at, THREAD, "mInstrumentation", ty)? != 0 {
            return Err(Error::InvalidJavaObject(
                "instrumentation already installed".into(),
            ));
        }
        let id = instrumentation::create(self)?;
        fields::write_instance(
            self,
            THREAD,
            "handleBindApplication",
            &member(THREAD, "mInstrumentation", ty),
            2,
            at,
            Operand::Reference(id),
        )?;
        instrumentation::basic_init(self, id, at)?;
        Ok(id)
    }

    /// Publish a successfully attached primary application before calling `onCreate`.
    /// Only the first application in the default process is supported.
    pub fn publish_primary_application(
        &mut self,
        at: u64,
        pkg: u64,
        context: u64,
        app: u64,
    ) -> Result<(), Error> {
        self.check_primary_context(at, pkg, context)?;
        if !self
            .java_instances
            .values
            .get(&app)
            .is_some_and(|v| v.construction == Construction::Complete)
            || read(self, app, WRAPPER, "mBase", BASE)? != context
            || read(self, app, APPLICATION, "mLoadedApk", PKG)? != pkg
        {
            return Err(Error::InvalidJavaObject(
                "expected attached primary application".into(),
            ));
        }
        let apps = read(self, at, THREAD, "mAllApplications", LIST)?;
        let name = read(self, pkg, PACKAGE, "mPackageName", STRING)?;
        let map = cache(self)?;
        if !array_list::contents(self, apps)?.is_empty() || name == 0 {
            return Err(Error::InvalidJavaObject(
                "expected named first application".into(),
            ));
        }
        let write = |vm: &mut Engine, obj, owner, method, key, ty| {
            fields::write_instance(
                vm,
                owner,
                method,
                &member(owner, key, ty),
                2,
                obj,
                Operand::Reference(app),
            )
        };
        write(
            self,
            context,
            CONTEXT,
            "setOuterContext",
            "mOuterContext",
            BASE,
        )?;
        array_list::append(self, apps, app)?;
        write(
            self,
            pkg,
            PACKAGE,
            "makeApplicationInner",
            "mApplication",
            APP,
        )?;
        monitor::synchronized(self, map, |e| {
            array_map::first_string_entry(e, map, name, app)
        })?;
        write(
            self,
            at,
            THREAD,
            "handleBindApplication",
            "mInitialApplication",
            APP,
        )
    }
}

#[cfg(test)]
pub(in crate::java) use tests::bound_context;
#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{arrays, bootstrap, constructors::assign, values::Value};

    fn bound() -> (Engine, u64, u64, u64, u64, u64, u64) {
        let (mut e, at, other_pkg, name, _, other_context) =
            crate::java::application::context_fixture();
        e.attach_activity_thread(at).unwrap();
        let info = read(
            &mut e,
            other_pkg,
            PACKAGE,
            "mApplicationInfo",
            super::super::INFO,
        )
        .unwrap();
        assign(
            &mut e,
            info,
            "android/content/pm/ApplicationInfo",
            "processName",
            STRING,
            Value::Reference(name),
        )
        .unwrap();
        let pkg = super::super::bind_package(&mut e, at, info).unwrap();
        let context = e.new_detached_context(at, pkg, 0).unwrap();
        (e, at, pkg, context, name, other_pkg, other_context)
    }

    pub(in crate::java) fn bound_context() -> (Engine, u64, u64, u64, u64, u64) {
        let (mut e, at, pkg, context, _, _, other) = bound();
        e.properties = crate::properties::Store::device_fixture();
        e.configure_build_debuggable(false).unwrap();
        e.initialize_default_instrumentation(at, pkg, context)
            .unwrap();
        let app = bootstrap::new_default(&mut e, CONTEXT, APP).unwrap();
        (e, at, other, pkg, context, app)
    }

    fn installed(e: &mut Engine, at: u64) -> u64 {
        read(e, at, THREAD, "mInstrumentation", instrumentation::TYPE).unwrap()
    }

    #[test]
    fn basic_init_binds_only_the_thread_after_constructing_the_lock_and_bundle() {
        let (mut e, at, pkg, context, _, other_pkg, other_context) = bound();
        e.properties = crate::properties::Store::device_fixture();
        e.configure_build_debuggable(false).unwrap();
        assert!(e
            .initialize_default_instrumentation(at, other_pkg, context)
            .is_err());
        assert!(e
            .initialize_default_instrumentation(at, pkg, other_context)
            .is_err());
        e.current_tid += 1;
        assert!(e
            .initialize_default_instrumentation(at, pkg, context)
            .is_err());
        e.current_tid -= 1;
        assert_eq!(installed(&mut e, at), 0);
        let id = e
            .initialize_default_instrumentation(at, pkg, context)
            .unwrap();
        assert_eq!(installed(&mut e, at), id);
        assert!(e
            .initialize_default_instrumentation(at, pkg, context)
            .is_err());
        assert_eq!(installed(&mut e, at), id);
        let owner = "android/app/Instrumentation";
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Complete
        );
        assert_eq!(read(&mut e, id, owner, "mThread", THREAD_T).unwrap(), at);
        for (name, ty) in [
            ("mMessageQueue", "Landroid/os/MessageQueue;"),
            ("mInstrContext", BASE),
            ("mAppContext", BASE),
            ("mComponent", "Landroid/content/ComponentName;"),
        ] {
            assert_eq!(read(&mut e, id, owner, name, ty).unwrap(), 0);
        }
        let lock = read(&mut e, id, owner, "mSync", "Ljava/lang/Object;").unwrap();
        let metrics = read(&mut e, id, owner, "mPerfMetrics", "Landroid/os/Bundle;").unwrap();
        for (obj, class) in [(lock, "java/lang/Object"), (metrics, "android/os/Bundle")] {
            let v = &e.java_instances.values[&obj];
            assert_eq!(v.class, class);
            assert_eq!(v.construction, Construction::Complete);
        }
        assert_ne!(
            e.java_methods.classes["android/os/Bundle"].fields
                [&("EMPTY".into(), "Landroid/os/Bundle;".into())],
            Value::Reference(metrics)
        );
        for field in ["VERBOSE", "DEBUG_START_ACTIVITY", "DEBUG_FINISH_ACTIVITY"] {
            assert_eq!(
                e.java_methods.classes[owner].fields[&(field.into(), "Z".into())],
                Value::Boolean(false)
            );
        }
    }

    #[test]
    fn missing_or_debug_build_inputs_never_publish_an_instrumentation() {
        for debug in [None, Some(true)] {
            let (mut e, at, pkg, context, ..) = bound();
            e.properties = crate::properties::Store::device_fixture();
            if let Some(value) = debug {
                e.configure_build_debuggable(value).unwrap();
            }
            let error = e
                .initialize_default_instrumentation(at, pkg, context)
                .unwrap_err();
            match debug {
                None => assert!(matches!(error, Error::DeviceProfile(_))),
                Some(_) => assert!(matches!(error, Error::JavaLinkingUnavailable(_))),
            }
            assert_eq!(installed(&mut e, at), 0);
        }
    }

    #[test]
    fn log_threshold_is_sampled_once_when_the_class_initializes() {
        let (mut e, at, pkg, context, ..) = bound();
        e.properties = crate::properties::Store::device_fixture();
        e.configure_build_debuggable(false).unwrap();
        e.configure_android_log("guest", Some(2)).unwrap();
        e.initialize_default_instrumentation(at, pkg, context)
            .unwrap();
        e.configure_android_log("guest", Some(4)).unwrap();
        assert_eq!(
            e.java_methods.classes["android/app/Instrumentation"].fields
                [&("VERBOSE".into(), "Z".into())],
            Value::Boolean(true)
        );
    }

    #[test]
    fn publication_requires_matching_bound_graph_and_is_single_use() {
        let (mut e, at, pkg, context, name, other_pkg, other_context) = bound();
        let app = bootstrap::new_default(&mut e, CONTEXT, APP).unwrap();
        assert!(e
            .publish_primary_application(at, pkg, context, app)
            .is_err());
        e.attach_application_context(app, context).unwrap();
        assert!(e
            .publish_primary_application(at, other_pkg, context, app)
            .is_err());
        assert!(e
            .publish_primary_application(at, pkg, other_context, app)
            .is_err());
        e.current_tid += 1;
        assert!(e
            .publish_primary_application(at, pkg, context, app)
            .is_err());
        e.current_tid -= 1;
        assert_eq!(
            read(&mut e, context, CONTEXT, "mOuterContext", BASE).unwrap(),
            context
        );
        let apps = read(&mut e, at, THREAD, "mAllApplications", LIST).unwrap();
        assert_eq!(array_list::contents(&e, apps).unwrap(), Vec::<u64>::new());
        e.publish_primary_application(at, pkg, context, app)
            .unwrap();
        assert!(e
            .publish_primary_application(at, pkg, context, app)
            .is_err());
        assert_eq!(
            read(&mut e, context, CONTEXT, "mOuterContext", BASE).unwrap(),
            app
        );
        assert_eq!(
            read(&mut e, pkg, PACKAGE, "mApplication", APP).unwrap(),
            app
        );
        assert_eq!(
            read(&mut e, at, THREAD, "mInitialApplication", APP).unwrap(),
            app
        );
        assert_eq!(array_list::contents(&e, apps).unwrap(), vec![app]);
        let map = cache(&mut e).unwrap();
        let entries = read(
            &mut e,
            map,
            "android/util/ArrayMap",
            "mArray",
            "[Ljava/lang/Object;",
        )
        .unwrap();
        assert_eq!(arrays::get_reference(&e, entries, 0).unwrap(), name);
        assert_eq!(arrays::get_reference(&e, entries, 1).unwrap(), app);
    }
}
