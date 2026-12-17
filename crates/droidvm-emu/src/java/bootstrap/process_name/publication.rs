//! Android 16 LoadedApk.java:1474–1495, ContextImpl.java:3708–3709,
//! ActivityThread.java:7790–7799,9159–9160. Primary application only.
use super::{
    fields, member, thread, Engine, Error, Operand, DATA, DATA_T, PKG, STRING, THREAD, THREAD_T,
};
use crate::java::{array_list, bootstrap::array_map, instances::Construction, monitor};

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
    /// Publish a successfully attached primary application before calling `onCreate`.
    /// Only the first application in the default process is supported.
    pub fn publish_primary_application(
        &mut self,
        at: u64,
        pkg: u64,
        context: u64,
        app: u64,
    ) -> Result<(), Error> {
        let main = self.main_looper()?;
        if main == 0
            || self.my_looper()? != main
            || thread(self)? != at
            || ![at, pkg, context, app].iter().all(|id| {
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
            (app, WRAPPER, "mBase", BASE, context),
            (app, APPLICATION, "mLoadedApk", PKG, pkg),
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
mod tests {
    use super::*;
    use crate::java::{arrays, bootstrap, constructors::assign, values::Value};

    #[test]
    fn publication_requires_matching_bound_graph_and_is_single_use() {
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
