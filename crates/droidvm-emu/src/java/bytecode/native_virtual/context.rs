//! Android 16 ContextWrapper.java lines 106–117. Application inherits both methods.
use super::super::{Register, Returned};
use crate::java::{
    assignability,
    constructors::throwable,
    fields::{self, Operand},
    instances::Construction,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;
const WRAPPER: &str = "android/content/ContextWrapper";
const BASE: &str = "Landroid/content/Context;";

pub(super) fn invoke_super(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if !matches!(
        target.owner.as_str(),
        "Landroid/app/Application;" | "Landroid/content/ContextWrapper;"
    ) {
        return Ok(None);
    }
    let attach = match (target.name.as_str(), target.descriptor.as_str()) {
        ("getBaseContext", "()Landroid/content/Context;") => false,
        ("attachBaseContext", "(Landroid/content/Context;)V") => true,
        _ => return Ok(None),
    };
    // Only dispatch from a direct subclass. Skipping a DEX override in an
    // intervening class would silently change application startup.
    let class = e
        .java_methods
        .classes
        .get(caller)
        .ok_or_else(|| Error::InvalidJavaMethod("unknown context caller".into()))?;
    if class.definition.parent.as_deref() != Some(&target.owner)
        || class.source.is_none()
        || receiver == 0
        || !assignability::reference(e, receiver, &format!("L{caller};"))?
    {
        return Err(Error::InvalidJavaMethod(
            "invalid context super call".into(),
        ));
    }
    apply(e, receiver, args, attach).map(Some)
}

fn apply(
    e: &mut Engine,
    receiver: u64,
    args: &[Register],
    attach: bool,
) -> Result<Returned, Error> {
    let field = MemberReference {
        owner: format!("L{WRAPPER};"),
        name: "mBase".into(),
        descriptor: BASE.into(),
    };
    let Operand::Reference(current) = fields::read_instance(e, WRAPPER, &field, 2, receiver)?
    else {
        return Err(Error::InvalidJavaObject(
            "invalid base context field".into(),
        ));
    };
    let base = match (attach, args) {
        (false, []) => return Ok(Returned::Reference(current)),
        (true, [Register::Word(0)]) => 0,
        (true, [Register::Reference(id)]) if assignability::reference(e, *id, BASE)? => *id,
        _ => return Err(Error::InvalidJavaMethod("invalid context arguments".into())),
    };
    if current != 0 {
        let message = e.new_string("Base context already set")?;
        let object = throwable::from_reference(e, throwable::ILLEGAL_STATE, message)?;
        return Err(Error::UncaughtJavaException { object });
    }
    fields::write_instance(
        e,
        WRAPPER,
        "attachBaseContext",
        &field,
        2,
        receiver,
        Operand::Reference(base),
    )?;
    Ok(Returned::Void)
}

// Application.java:345–349. Only the host entry converts escaping exceptions into reports.
// A DEX override may throw after mutating mBase. Its writes must survive.
impl Engine {
    pub fn attach_application_context(&mut self, app: u64, context: u64) -> Result<(), Error> {
        if self
            .java_instances
            .values
            .get(&context)
            .is_none_or(|o| o.class != IMPL)
        {
            return Err(Error::InvalidJavaObject(
                "invalid application or context".into(),
            ));
        }
        self.attach_guest_application(app, context)
            .map_err(|err| self.report_java_exception(err))
    }

    pub(in crate::java) fn attach_guest_application(
        &mut self,
        app: u64,
        context: u64,
    ) -> Result<(), Error> {
        use crate::java::linking::{virtual_method, Dispatch};
        const APP: &str = "android/app/Application";
        const PACKAGE: &str = "Landroid/app/LoadedApk;";
        let complete = |id| {
            self.java_instances
                .values
                .get(&id)
                .filter(|o| o.construction == Construction::Complete)
        };
        if complete(app).is_none() || (context != 0 && complete(context).is_none()) {
            return Err(Error::InvalidJavaObject(
                "invalid application or context".into(),
            ));
        }
        let target = MemberReference {
            owner: format!("L{APP};"),
            name: "attachBaseContext".into(),
            descriptor: format!("({BASE})V"),
        };
        let args = [Register::Reference(app), Register::Reference(context)];
        let (owner, index) = virtual_method(self, APP, &target, app, Dispatch::Virtual)?;
        let result = if owner == WRAPPER {
            apply(self, app, &args[1..], true)?
        } else {
            let frame = super::resolved_frame(self, owner, index, &args)?;
            super::super::execute_entry(frame, Some(self))?
        };
        if !matches!(result, Returned::Void) {
            return Err(Error::InvalidJavaMethod(
                "non-void attachBaseContext".into(),
            ));
        }
        let field = |owner: &str, name: &str| MemberReference {
            owner: format!("L{owner};"),
            name: name.into(),
            descriptor: PACKAGE.into(),
        };
        // ContextImpl.getImpl unwraps the supplied base only after the override returns.
        let mut base = context;
        let mut visited = std::collections::HashSet::new();
        while self
            .java_instances
            .values
            .get(&base)
            .is_none_or(|o| o.class != IMPL)
        {
            if base == 0 {
                return Err(Error::UncaughtJavaException {
                    object: throwable::throw_null(self)?,
                });
            }
            if !visited.insert(base)
                || !assignability::reference(self, base, "Landroid/content/ContextWrapper;")?
            {
                return Err(Error::InvalidJavaObject(
                    "invalid application base context chain".into(),
                ));
            }
            base = read_ref(self, base, WRAPPER, "mBase", BASE)?;
        }
        let package = fields::read_instance(self, APP, &field(IMPL, "mPackageInfo"), 2, base)?;
        fields::write_instance(
            self,
            APP,
            "attach",
            &field(APP, "mLoadedApk"),
            2,
            app,
            package,
        )
    }
}

const IMPL: &str = "android/app/ContextImpl";
const PKG: &str = "android/app/LoadedApk";
const INFO: &str = "Landroid/content/pm/ApplicationInfo;";
const FILE: &str = "Ljava/io/File;";

pub(in crate::java::bytecode) fn is_query(target: &MemberReference) -> bool {
    // D8 may name the concrete DEX subclass. query resolves its overrides
    // before entering the wrapper or ContextImpl implementation.
    if target.name == "registerReceiver" && receiver::matches(&target.descriptor) {
        return true;
    }
    if matches!(
        target.name.as_str(),
        "startService" | "startForegroundService"
    ) && target.descriptor == crate::java::native_methods::START_FOREGROUND
    {
        return true;
    }
    if theme::matches_query(target) {
        return true;
    }
    if target.owner == "Landroid/content/pm/ServiceInfo;"
        && target.name == "getForegroundServiceType"
        && target.descriptor == "()I"
    {
        return true;
    }
    if target.name == "getDatabasePath" && target.descriptor == "(Ljava/lang/String;)Ljava/io/File;"
    {
        return true;
    }
    if target.name == "getCacheDir" && target.descriptor == "()Ljava/io/File;" {
        return true;
    }
    if (target.name == "getString" && target.descriptor == "(I)Ljava/lang/String;")
        || (target.name == "loadXmlMetaData"
            && target.descriptor == crate::java::native_methods::LOAD_XML)
        || (target.name == "getContext"
            && target.descriptor == crate::java::bootstrap::provider::GET)
        || (target.name == "getApplicationContext"
            && target.descriptor == "()Landroid/content/Context;")
        || (target.name == "getPackageManager"
            && target.descriptor == "()Landroid/content/pm/PackageManager;")
        || (target.name == "getPackageName" && target.descriptor == "()Ljava/lang/String;")
        || (target.name == "getResources"
            && target.descriptor == "()Landroid/content/res/Resources;")
        || (target.name == "getClassLoader"
            && target.descriptor == "()Ljava/lang/ClassLoader;"
            && target.owner != "Ljava/lang/Class;")
        || (target.name == "getApplicationInfo"
            && target.descriptor == "()Landroid/content/pm/ApplicationInfo;")
        || (target.name == "getSharedPreferences"
            && target.descriptor == crate::java::preferences::OPEN)
    {
        return true;
    }
    if matches!(
        target.owner.as_str(),
        "Landroid/content/pm/PackageManager;" | "Landroid/app/ApplicationPackageManager;"
    ) {
        return crate::java::native_methods::PACKAGE_METHODS
            .contains(&(target.name.as_str(), target.descriptor.as_str()));
    }
    if target.owner == "Landroid/content/res/Resources;" {
        return crate::java::native_methods::RESOURCE_METHODS
            .contains(&(target.name.as_str(), target.descriptor.as_str()));
    }
    matches!(
        (target.name.as_str(), target.descriptor.as_str()),
        ("getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;")
            | ("getFilesDir", "()Ljava/io/File;")
            | ("getContentResolver", "()Landroid/content/ContentResolver;")
    ) && matches!(
        target.owner.as_str(),
        "Landroid/content/Context;"
            | "Landroid/content/ContextWrapper;"
            | "Landroid/app/Application;"
            | "Landroid/app/ContextImpl;"
    )
}

fn read_ref(
    e: &mut Engine,
    id: u64,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<u64, Error> {
    let field = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    match fields::read_instance(e, owner, &field, 2, id)? {
        Operand::Reference(value) => Ok(value),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

impl Engine {
    pub(in crate::java) fn application_content_resolver(&mut self, app: u64) -> Result<u64, Error> {
        let target = MemberReference {
            owner: BASE.into(),
            name: "getContentResolver".into(),
            descriptor: "()Landroid/content/ContentResolver;".into(),
        };
        let Returned::Reference(id) = jni_query(self, &target, app, &[])? else {
            return Err(Error::InvalidJavaMethod(
                "expected ContentResolver result".into(),
            ));
        };
        Ok(id)
    }
}

fn content_resolver(e: &mut Engine, context: u64) -> Result<Returned, Error> {
    const CLASS: &str = "android/app/ContextImpl$ApplicationContentResolver";
    let id = read_ref(
        e,
        context,
        IMPL,
        "mContentResolver",
        "Landroid/app/ContextImpl$ApplicationContentResolver;",
    )?;
    if !e.java_instances.values.get(&id).is_some_and(|object| {
        object.class == CLASS && object.construction == Construction::Complete
    }) {
        return Err(Error::JavaLinkingUnavailable(
            "ContextImpl without an initialized mContentResolver".into(),
        ));
    }
    Ok(Returned::Reference(id))
}

// ContextWrapper delegates Context queries to its base via virtual dispatch.
pub(super) fn query(
    frame: &mut super::Frame<'_>,
    e: &mut Engine,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    dispatch: super::Dispatch,
) -> Result<Option<super::Frame<'static>>, Error> {
    resolve_query(
        &frame.class,
        &mut frame.pending_result,
        e,
        target,
        id,
        args,
        dispatch,
    )
}

pub(super) fn resolve_query(
    caller: &str,
    pending: &mut Option<Returned>,
    e: &mut Engine,
    target: &MemberReference,
    mut id: u64,
    args: &[Register],
    dispatch: super::Dispatch,
) -> Result<Option<super::Frame<'static>>, Error> {
    use crate::java::linking::{virtual_method, Dispatch};
    let base = MemberReference {
        owner: BASE.into(),
        name: target.name.clone(),
        descriptor: target.descriptor.clone(),
    };
    let mut seen = std::collections::HashSet::new();
    loop {
        let (caller, method, kind) = if seen.is_empty() {
            (caller, target, dispatch)
        } else {
            (WRAPPER, &base, Dispatch::Virtual)
        };
        if id == 0 {
            super::check_null_virtual(e, method)?;
        }
        if !seen.insert(id) {
            return Err(Error::JavaLinkingUnavailable(
                "cyclic ContextWrapper".into(),
            ));
        }
        let (owner, index) = virtual_method(e, caller, method, id, kind)?;
        if owner == crate::java::native_methods::THEME {
            *pending = Some(theme::resolve(e, id, target, args)?);
            return Ok(None);
        }
        if owner == "android/content/Context" && target.name == "getString" {
            *pending = Some(text::get(e, id, args)?);
            return Ok(None);
        }
        if owner == crate::java::bootstrap::provider::OWNER && target.name == "getContext" {
            let ctx = crate::java::bootstrap::provider::context(e, id)?;
            *pending = Some(Returned::Reference(ctx));
            return Ok(None);
        }
        if owner == crate::java::native_methods::SERVICE_INFO {
            *pending = Some(packages::foreground_type(e, id, target, args)?);
            return Ok(None);
        }
        if owner == crate::java::native_methods::ITEM && target.name == "loadXmlMetaData" {
            *pending = Some(packages::xml::load(e, id, args)?);
            return Ok(None);
        }
        if owner == packages::MANAGER {
            *pending = Some(packages::query(e, id, target, args)?);
            return Ok(None);
        }
        if owner == "android/content/res/Resources" {
            *pending = Some(resources(e, id, target, args)?);
            return Ok(None);
        }
        if owner != IMPL && owner != WRAPPER {
            let mut forwarded = vec![Register::Reference(id)];
            forwarded.extend_from_slice(args);
            return super::resolved_frame(e, owner, index, &forwarded).map(Some);
        }
        let class = &e.java_methods.classes[&owner];
        let m = &class.definition.methods[index];
        if class.source.is_some()
            || class.bootstrap_shape.is_none()
            || m.access_flags != 1
            || m.code.is_some()
        {
            return Err(Error::InvalidJavaMethod(
                "unexpected Context query implementation".into(),
            ));
        }
        if owner == WRAPPER {
            id = read_ref(e, id, WRAPPER, "mBase", BASE)?;
            continue;
        }
        *pending = Some(impl_query(e, id, target, args)?);
        return Ok(None);
    }
}

// SystemServiceRegistry.CachedServiceFetcher.getService, Android 16 lines
// 2298–2312. A miss requires the fetcher initialization protocol.
fn cached_service(e: &mut Engine, id: u64, args: &[Register]) -> Result<u64, Error> {
    let key = match args {
        [Register::Reference(name)] if *name != 0 => crate::strings::contents(e, *name)?,
        [Register::Word(0) | Register::Reference(0)] => {
            return Err(Error::JavaLinkingUnavailable(
                "null system service name".into(),
            ))
        }
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid system service name".into(),
            ))
        }
    };
    let index = *e
        .cached_service_indices
        .get(key.as_ref())
        .ok_or_else(|| services::missing_binding(&key))?;
    let cache = read_ref(e, id, IMPL, "mServiceCache", "[Ljava/lang/Object;")?;
    let gates = read_ref(e, id, IMPL, "mServiceInitializationStateArray", "[I")?;
    services::resolve(e, id, index, cache, gates)
}
// Resources.java:464–470,562–564. Plain resource text is already a String.
fn resources(
    e: &mut Engine,
    id: u64,
    target: &MemberReference,
    args: &[Register],
) -> Result<Returned, Error> {
    let value = match (target.name.as_str(), target.descriptor.as_str(), args) {
        ("getXml", "(I)Landroid/content/res/XmlResourceParser;", [Register::Word(res)]) => {
            crate::java::asset_tables::xml::open(e, id, *res)?
        }
        ("getDisplayMetrics", "()Landroid/util/DisplayMetrics;", []) => e.resource_metrics(id)?,
        ("getString", "(I)Ljava/lang/String;", [Register::Word(resource)]) => {
            e.static_resource_text(id, *resource)?
        }
        _ => return Err(Error::InvalidJavaMethod("invalid Resources query".into())),
    };
    Ok(Returned::Reference(value))
}

// The JNI call path has no DEX frame, so it answers a Context query directly.
// It resolves the receiver to its `ContextImpl` the same way `query` does and
// then runs the framework query without entering managed code.
pub(in crate::java::bytecode) fn jni_query(
    e: &mut Engine,
    target: &MemberReference,
    mut id: u64,
    args: &[Register],
) -> Result<Returned, Error> {
    use crate::java::linking::{virtual_method, Dispatch};
    if target.owner == "Landroid/content/pm/ServiceInfo;"
        && target.name == "getForegroundServiceType"
    {
        let (owner, _) = virtual_method(e, WRAPPER, target, id, Dispatch::Virtual)?;
        if owner != crate::java::native_methods::SERVICE_INFO {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported ServiceInfo override".into(),
            ));
        }
        return packages::foreground_type(e, id, target, args);
    }
    if target.name == "loadXmlMetaData"
        && target.descriptor == crate::java::native_methods::LOAD_XML
    {
        let (owner, _) = virtual_method(e, WRAPPER, target, id, Dispatch::Virtual)?;
        if owner != crate::java::native_methods::ITEM {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported loadXmlMetaData override".into(),
            ));
        }
        return packages::xml::load(e, id, args);
    }
    if target.owner == "Landroid/content/res/Resources$Theme;" {
        return theme::resolve(e, id, target, args);
    }
    if target.owner == BASE
        && target.name == "getString"
        && target.descriptor == "(I)Ljava/lang/String;"
    {
        return text::get(e, id, args);
    }
    if target.owner == "Landroid/content/res/Resources;" {
        return resources(e, id, target, args);
    }
    if crate::java::native_methods::PACKAGE_METHODS
        .contains(&(target.name.as_str(), target.descriptor.as_str()))
    {
        let (owner, _) = virtual_method(e, WRAPPER, target, id, Dispatch::Virtual)?;
        if owner != packages::MANAGER {
            return Err(Error::JavaLinkingUnavailable(
                "unsupported package manager override".into(),
            ));
        }
        return packages::query(e, id, target, args);
    }
    let base = MemberReference {
        owner: BASE.into(),
        name: target.name.clone(),
        descriptor: target.descriptor.clone(),
    };
    let mut seen = std::collections::HashSet::new();
    loop {
        if id == 0 {
            return Err(Error::InvalidJavaObject("null Context receiver".into()));
        }
        if !seen.insert(id) {
            return Err(Error::JavaLinkingUnavailable(
                "cyclic ContextWrapper".into(),
            ));
        }
        let (owner, index) = virtual_method(e, WRAPPER, &base, id, Dispatch::Virtual)?;
        if owner != IMPL && owner != WRAPPER {
            return Err(Error::JavaLinkingUnavailable(
                "Context query resolved outside the framework shapes".into(),
            ));
        }
        let class = &e.java_methods.classes[&owner];
        let m = &class.definition.methods[index];
        if class.source.is_some()
            || class.bootstrap_shape.is_none()
            || m.access_flags != 1
            || m.code.is_some()
        {
            return Err(Error::InvalidJavaMethod(
                "unexpected Context query implementation".into(),
            ));
        }
        if owner == WRAPPER {
            id = read_ref(e, id, WRAPPER, "mBase", BASE)?;
            continue;
        }
        return impl_query(e, id, target, args);
    }
}
mod packages;
mod receiver;
mod text;
mod theme;
// Android 16 ContextImpl.java:520–522. The package owns the loader
// selected by its factory. An explicit context loader takes precedence.
fn context_loader(e: &mut Engine, id: u64) -> Result<u64, Error> {
    const LOADER: &str = "Ljava/lang/ClassLoader;";
    let mut loader = read_ref(e, id, IMPL, "mClassLoader", LOADER)?;
    if loader == 0 {
        let pkg = read_ref(e, id, IMPL, "mPackageInfo", "Landroid/app/LoadedApk;")?;
        if pkg == 0 {
            return Err(Error::JavaLinkingUnavailable(
                "ContextImpl without a modeled system class loader".into(),
            ));
        }
        loader = read_ref(e, pkg, PKG, "mClassLoader", LOADER)?;
    }
    if loader == 0
        || !crate::java::assignability::reference(e, loader, LOADER)?
        || !e
            .java_instances
            .values
            .get(&loader)
            .is_some_and(|v| v.construction == Construction::Complete)
    {
        return Err(Error::JavaLinkingUnavailable(
            "ContextImpl without an initialized class loader".into(),
        ));
    }
    Ok(loader)
}

fn impl_query(
    e: &mut Engine,
    id: u64,
    target: &MemberReference,
    args: &[Register],
) -> Result<Returned, Error> {
    if target.name == "registerReceiver" {
        return receiver::register(e, id, &target.descriptor, args);
    }
    if target.name == "getClassLoader" {
        return context_loader(e, id).map(Returned::Reference);
    }
    if target.name == "getPackageManager" {
        return packages::manager(e, id);
    }
    if target.name == "getSystemService" {
        return Ok(Returned::Reference(cached_service(e, id, args)?));
    }
    if target.name == "getTheme" {
        return theme::get(e, id, args).map(Returned::Reference);
    }
    if target.name == "getResources" {
        return e.context_resources(id).map(Returned::Reference);
    }
    if target.name == "getContentResolver" {
        return content_resolver(e, id);
    }
    let package = read_ref(e, id, IMPL, "mPackageInfo", "Landroid/app/LoadedApk;")?;
    if target.name == "getDatabasePath" {
        return database_path::get(e, id, package, args).map(Returned::Reference);
    }
    if target.name == "getSharedPreferences" {
        return crate::java::preferences::open(e, id, package, args).map(Returned::Reference);
    }
    if target.name == "getApplicationContext" {
        // ContextImpl.java:475–477, LoadedApk.java:176–177 and
        // ActivityThread.java:3232–3233. A package may exist before its
        // application is published. Only a missing package selects the thread.
        let app = "Landroid/app/Application;";
        if package != 0 {
            return read_ref(e, package, PKG, "mApplication", app).map(Returned::Reference);
        }
        let thread = read_ref(e, id, IMPL, "mMainThread", "Landroid/app/ActivityThread;")?;
        return read_ref(
            e,
            thread,
            "android/app/ActivityThread",
            "mInitialApplication",
            app,
        )
        .map(Returned::Reference);
    }
    if package == 0 {
        return Err(Error::JavaLinkingUnavailable(
            "ContextImpl without a package".into(),
        ));
    }
    if matches!(
        target.name.as_str(),
        "startService" | "startForegroundService"
    ) {
        return foreground::start(
            e,
            id,
            package,
            args,
            target.name == "startForegroundService",
        );
    }
    if target.name == "getPackageName" {
        return read_ref(e, package, PKG, "mPackageName", "Ljava/lang/String;")
            .map(Returned::Reference);
    }
    if target.name == "getCacheDir" {
        return cache_dir::get(e, id, package).map(Returned::Reference);
    }
    if target.name == "getFilesDir" {
        let data = read_ref(e, package, PKG, "mDataDirFile", FILE)?;
        if data == 0 {
            return Err(Error::JavaLinkingUnavailable(
                "ContextImpl without a data directory".into(),
            ));
        }
        let name = e.new_string("files")?;
        let child = crate::java::instances::allocate(e, IMPL, FILE)?;
        crate::java::file::initialize_child(e, child, data, name)?;
        return Ok(Returned::Reference(child));
    }
    let info = read_ref(e, package, PKG, "mApplicationInfo", INFO)?;
    Ok(Returned::Reference(info))
}

mod activity;
mod cache_dir;
mod database_path;
mod foreground;
mod launcher_apps;
mod services;
mod user_manager;
