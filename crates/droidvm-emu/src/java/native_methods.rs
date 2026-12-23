//! Selected source-backed native SDK bodies; not general virtual method resolution.
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};
use serde::Deserialize;
use std::sync::OnceLock;
#[derive(Deserialize)]
struct Profile {
    schema: u32,
    methods: Vec<Declaration>,
}
#[derive(Deserialize)]
struct Declaration {
    class_name: String,
    name: String,
    descriptor: String,
    access_flags: u32,
    backend: Backend,
}
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum Backend {
    StringToCharArray,
}
fn declarations() -> &'static [Declaration] {
    static PROFILE: OnceLock<Profile> = OnceLock::new();
    &PROFILE
        .get_or_init(|| {
            let profile: Profile = serde_json::from_str(include_str!(
                "../../../../profiles/android-36/native-methods.json"
            ))
            .expect("fixed SDK native declarations");
            assert_eq!(profile.schema, 1);
            for method in &profile.methods {
                assert_eq!(method.access_flags, 0x101);
                match method.backend {
                    Backend::StringToCharArray => assert_eq!(
                        (
                            method.class_name.as_str(),
                            method.name.as_str(),
                            method.descriptor.as_str()
                        ),
                        ("java/lang/String", "toCharArray", "()[C")
                    ),
                }
            }
            profile
        })
        .methods
}
// Android 16 libcore String.java, lines 797, 822, 861, 1269, 1625–1671, 1796–1867, 1882, 3363–3381 and 3929.
// The Android native declarations include charAt, compareTo, concat and intern.
const STRING_METHODS: [(&str, &str, u32); 64] = [
    ("valueOf", "(I)Ljava/lang/String;", 9),
    ("valueOf", "(J)Ljava/lang/String;", 9),
    ("valueOf", "(Z)Ljava/lang/String;", 9),
    ("valueOf", "(C)Ljava/lang/String;", 9),
    ("valueOf", "(F)Ljava/lang/String;", 9),
    ("valueOf", "(D)Ljava/lang/String;", 9),
    ("valueOf", "(Ljava/lang/Object;)Ljava/lang/String;", 9),
    ("valueOf", "([C)Ljava/lang/String;", 9),
    ("valueOf", "([CII)Ljava/lang/String;", 9),
    ("format", super::bytecode::string_format::DESC, 0x89),
    (
        "format",
        "(Ljava/util/Locale;Ljava/lang/String;[Ljava/lang/Object;)Ljava/lang/String;",
        0x89,
    ),
    ("copyValueOf", "([C)Ljava/lang/String;", 9),
    ("getBytes", "(Ljava/lang/String;)[B", 1),
    ("getChars", "(II[CI)V", 1),
    ("getBytes", "()[B", 1),
    ("getBytes", "(Ljava/nio/charset/Charset;)[B", 1),
    ("length", "()I", 1),
    ("isEmpty", "()Z", 1),
    ("charAt", "(I)C", 0x101),
    ("subSequence", "(II)Ljava/lang/CharSequence;", 1),
    ("substring", "(II)Ljava/lang/String;", 1),
    ("substring", "(I)Ljava/lang/String;", 1),
    ("codePointAt", "(I)I", 1),
    ("codePointBefore", "(I)I", 1),
    ("codePointCount", "(II)I", 1),
    ("offsetByCodePoints", "(II)I", 1),
    ("codePoints", "()Ljava/util/stream/IntStream;", 1),
    ("trim", "()Ljava/lang/String;", 1),
    ("split", "(Ljava/lang/String;)[Ljava/lang/String;", 1),
    ("split", "(Ljava/lang/String;I)[Ljava/lang/String;", 1),
    ("equals", "(Ljava/lang/Object;)Z", 1),
    ("startsWith", "(Ljava/lang/String;)Z", 1),
    ("startsWith", "(Ljava/lang/String;I)Z", 1),
    ("endsWith", "(Ljava/lang/String;)Z", 1),
    ("regionMatches", "(ILjava/lang/String;II)Z", 1),
    ("regionMatches", "(ZILjava/lang/String;II)Z", 1),
    ("replace", "(CC)Ljava/lang/String;", 1),
    (
        "replace",
        "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Ljava/lang/String;",
        1,
    ),
    (
        "replaceAll",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        1,
    ),
    (
        "replaceFirst",
        "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
        1,
    ),
    ("matches", "(Ljava/lang/String;)Z", 1),
    ("toLowerCase", "()Ljava/lang/String;", 1),
    ("toLowerCase", "(Ljava/util/Locale;)Ljava/lang/String;", 1),
    ("toUpperCase", "()Ljava/lang/String;", 1),
    ("toUpperCase", "(Ljava/util/Locale;)Ljava/lang/String;", 1),
    ("compareTo", "(Ljava/lang/Object;)I", 0x1041),
    ("indexOf", "(I)I", 1),
    ("indexOf", "(II)I", 1),
    ("indexOf", "(Ljava/lang/String;)I", 1),
    ("indexOf", "(Ljava/lang/String;I)I", 1),
    ("lastIndexOf", "(I)I", 1),
    ("lastIndexOf", "(II)I", 1),
    ("lastIndexOf", "(Ljava/lang/String;)I", 1),
    ("lastIndexOf", "(Ljava/lang/String;I)I", 1),
    ("contains", "(Ljava/lang/CharSequence;)Z", 1),
    ("contentEquals", "(Ljava/lang/StringBuffer;)Z", 1),
    ("contentEquals", "(Ljava/lang/CharSequence;)Z", 1),
    ("equalsIgnoreCase", "(Ljava/lang/String;)Z", 1),
    ("compareTo", "(Ljava/lang/String;)I", 0x101),
    ("compareToIgnoreCase", "(Ljava/lang/String;)I", 1),
    ("concat", "(Ljava/lang/String;)Ljava/lang/String;", 0x101),
    ("intern", "()Ljava/lang/String;", 0x101),
    ("hashCode", "()I", 1),
    ("toString", "()Ljava/lang/String;", 1),
];

pub(super) fn string_flags(name: &str, descriptor: &str) -> Option<u32> {
    if let Some(m) = declarations().iter().find(|m| {
        m.class_name == "java/lang/String" && m.name == name && m.descriptor == descriptor
    }) {
        return Some(m.access_flags);
    }
    STRING_METHODS
        .iter()
        .find_map(|&(n, d, flags)| (name == n && descriptor == d).then_some(flags))
}

pub(super) const PACKAGE_INFO_SIG: &str = "(Ljava/lang/String;I)Landroid/content/pm/PackageInfo;";
pub(super) const PROVIDER_INFO_SIG: &str =
    "(Landroid/content/ComponentName;I)Landroid/content/pm/ProviderInfo;";
pub(super) const SERVICE_INFO: &str = "android/content/pm/ServiceInfo";
pub(super) const ITEM: &str = "android/content/pm/PackageItemInfo";
pub(super) const LOAD_XML: &str = "(Landroid/content/pm/PackageManager;Ljava/lang/String;)Landroid/content/res/XmlResourceParser;";
pub(super) fn metadata_method(class: &str) -> Option<Method> {
    let (name, descriptor) = match class {
        ITEM => ("loadXmlMetaData", LOAD_XML),
        SERVICE_INFO => ("getForegroundServiceType", "()I"),
        _ => return None,
    };
    Some(Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags: 1,
        code: None,
    })
}
pub(super) const PACKAGE_METHODS: &[(&str, &str)] = &[
    ("getPackageInfo", PACKAGE_INFO_SIG),
    ("getXml","(Ljava/lang/String;ILandroid/content/pm/ApplicationInfo;)Landroid/content/res/XmlResourceParser;"),
    ("getProviderInfo", PROVIDER_INFO_SIG),
    ("getServiceInfo","(Landroid/content/ComponentName;I)Landroid/content/pm/ServiceInfo;"),
    (
        "resolveContentProvider",
        "(Ljava/lang/String;I)Landroid/content/pm/ProviderInfo;",
    ),
];
fn package_flags(class: &str) -> u32 {
    match class {
        "android/content/pm/PackageManager" => 0x401,
        "android/app/ApplicationPackageManager" => 1,
        _ => 0,
    }
}
fn package_method(class: &str) -> impl Iterator<Item = Method> {
    let access_flags = package_flags(class);
    PACKAGE_METHODS
        .iter()
        .copied()
        .filter(move |_| access_flags != 0)
        .map(move |(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
}
pub(super) const REGISTER_RECEIVER: &str =
    "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;)Landroid/content/Intent;";
pub(super) const REGISTER_FLAGS: &str =
    "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;I)Landroid/content/Intent;";
pub(super) const REGISTER_PERMISSION: &str = concat!(
    "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;",
    "Ljava/lang/String;Landroid/os/Handler;)Landroid/content/Intent;"
);
pub(super) const REGISTER_PERMISSION_FLAGS: &str = concat!(
    "(Landroid/content/BroadcastReceiver;Landroid/content/IntentFilter;",
    "Ljava/lang/String;Landroid/os/Handler;I)Landroid/content/Intent;"
);
// Android 16 IActivityManager.aidl:179–181,214–216. These are abstract methods
// on the AIDL interface, implemented by an explicitly bound guest service.
pub(super) const ACTIVITY_MANAGER: &str = "android/app/IActivityManager";
pub(super) const START_SERVICE: &str = concat!(
    "(Landroid/app/IApplicationThread;Landroid/content/Intent;Ljava/lang/String;",
    "ZLjava/lang/String;Ljava/lang/String;I)Landroid/content/ComponentName;"
);
pub(super) const REGISTER_WITH_FEATURE: &str = concat!(
    "(Landroid/app/IApplicationThread;Ljava/lang/String;Ljava/lang/String;",
    "Ljava/lang/String;Landroid/content/IIntentReceiver;Landroid/content/IntentFilter;",
    "Ljava/lang/String;II)Landroid/content/Intent;"
);
pub(super) fn activity_service_methods(owner: &str) -> impl Iterator<Item = Method> + '_ {
    [
        ("startService", START_SERVICE),
        ("registerReceiverWithFeature", REGISTER_WITH_FEATURE),
    ]
    .into_iter()
    .filter(move |_| owner == ACTIVITY_MANAGER || owner == super::bootstrap::local_activity::OWNER)
    .map(move |(name, descriptor)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags: if owner == ACTIVITY_MANAGER { 0x401 } else { 1 },
        code: None,
    })
}

pub(super) const START_FOREGROUND: &str =
    "(Landroid/content/Intent;)Landroid/content/ComponentName;";
const CONTEXT_METHODS: &[(&str, &str)] = &[
    ("getClassLoader", "()Ljava/lang/ClassLoader;"),
    (
        "getApplicationInfo",
        "()Landroid/content/pm/ApplicationInfo;",
    ),
    ("getSystemService", "(Ljava/lang/String;)Ljava/lang/Object;"),
    // Context.java:1278, ContextWrapper.java:222–224, ContextImpl.java:587–610.
    ("getSharedPreferences", super::preferences::OPEN),
    // Context.java:1454. The concrete body is ContextImpl.getFilesDir.
    ("getFilesDir", "()Ljava/io/File;"),
    // Context.java:1805, ContextWrapper.java:327–329, ContextImpl.java:920–927.
    ("getCacheDir", "()Ljava/io/File;"),
    // Context.java:2133, ContextWrapper.java:385–386, ContextImpl.java:1041–1061.
    ("getDatabasePath", "(Ljava/lang/String;)Ljava/io/File;"),
    ("getResources", "()Landroid/content/res/Resources;"),
    ("getTheme", "()Landroid/content/res/Resources$Theme;"),
    ("getPackageManager", "()Landroid/content/pm/PackageManager;"),
    // Android 16 Context.java:911, ContextWrapper.java:151 and ContextImpl.java:475.
    ("getApplicationContext", "()Landroid/content/Context;"),
    ("getPackageName", "()Ljava/lang/String;"),
    ("getContentResolver", "()Landroid/content/ContentResolver;"),
    // Context.java:3816, ContextWrapper.java:854–855, ContextImpl.java:2001–2003.
    ("startService", START_FOREGROUND),
    // Context.java:3866, ContextWrapper.java:859–860, ContextImpl.java:2007–2009.
    ("startForegroundService", START_FOREGROUND),
    // Context.java:3392–3393, ContextWrapper.java:777–779, ContextImpl.java:1851–1853.
    ("registerReceiver", REGISTER_RECEIVER),
    // Context.java:3440,3492,3545. ContextWrapper.java:782–799.
    ("registerReceiver", REGISTER_FLAGS),
    ("registerReceiver", REGISTER_PERMISSION),
    ("registerReceiver", REGISTER_PERMISSION_FLAGS),
];

fn context_flags(class: &str) -> u32 {
    match class {
        "android/content/Context" => 0x401,
        "android/content/ContextWrapper" | "android/app/ContextImpl" => 1,
        _ => 0,
    }
}

fn context_methods(class: &str) -> impl Iterator<Item = Method> + '_ {
    let access_flags = context_flags(class);
    CONTEXT_METHODS
        .iter()
        .filter(move |_| access_flags != 0)
        .map(move |&(name, desc)| Method {
            name: name.into(),
            descriptor: desc.into(),
            access_flags,
            code: None,
        })
        // Context.java:1000–1002. The wrapper and implementation inherit this final method.
        .chain((class == "android/content/Context").then(|| Method {
            name: "getString".into(),
            descriptor: "(I)Ljava/lang/String;".into(),
            access_flags: 17,
            code: None,
        }))
}

// Android 16 CharSequence.java:67,87,122,131.
pub(super) const CHAR_SEQUENCE: [(&str, &str); 4] = [
    ("length", "()I"),
    ("charAt", "(I)C"),
    ("subSequence", "(II)Ljava/lang/CharSequence;"),
    ("toString", "()Ljava/lang/String;"),
];

pub(super) fn definitions(class: &str) -> Vec<Method> {
    // Collect in batches to bound nested Chain frames on small host stacks.
    let mut methods = core_definitions(class);
    methods.extend(additional_definitions(class));
    methods.extend(service_and_collection_definitions(class));
    // Android 16 Object.java:315–317, symbolic target for virtual overrides.
    if class == "java/lang/Object" {
        methods.push(Method {
            name: "toString".into(),
            descriptor: "()Ljava/lang/String;".into(),
            access_flags: 1,
            code: None,
        });
        methods.push(Method {
            name: "hashCode".into(),
            descriptor: "()I".into(),
            access_flags: 1,
            code: None,
        });
    }
    if class == "java/lang/CharSequence" {
        methods.extend(CHAR_SEQUENCE.into_iter().map(|(name, descriptor)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags: 0x401,
            code: None,
        }));
    }
    methods
}

pub(super) const APPLICATION_ATTACH: &str = "(Landroid/content/Context;)V";

// Android 16 Application.java:264–265,345–349.
fn application_methods(class: &str) -> impl Iterator<Item = Method> + '_ {
    [("onCreate", "()V", 1), ("attach", APPLICATION_ATTACH, 0x10)]
        .into_iter()
        .filter(move |_| class == "android/app/Application")
        .map(|(name, descriptor, access_flags)| Method {
            name: name.into(),
            descriptor: descriptor.into(),
            access_flags,
            code: None,
        })
}

fn core_definitions(class: &str) -> Vec<Method> {
    declarations()
        .iter()
        .filter(|method| method.class_name == class)
        .map(|method| Method {
            name: method.name.clone(),
            descriptor: method.descriptor.clone(),
            access_flags: method.access_flags,
            code: None,
        })
        .chain(
            STRING_METHODS
                .into_iter()
                .filter(move |_| class == "java/lang/String")
                .map(|(name, desc, flags)| Method {
                    name: name.into(),
                    descriptor: desc.into(),
                    access_flags: flags,
                    code: None,
                }),
        )
        .chain(
            match class {
                // BroadcastReceiver.java:405.
                "android/content/BroadcastReceiver" => Some((
                    "onReceive",
                    "(Landroid/content/Context;Landroid/content/Intent;)V",
                )),
                "java/lang/Runnable" => Some(("run", "()V")),
                "java/lang/Thread$UncaughtExceptionHandler" => Some((
                    "uncaughtException",
                    "(Ljava/lang/Thread;Ljava/lang/Throwable;)V",
                )),
                _ => None,
            }
            .map(|(name, descriptor)| Method {
                name: name.into(),
                descriptor: descriptor.into(),
                access_flags: 0x401, // public abstract
                code: None,
            }),
        )
        .chain(super::bytecode::activity_callbacks::definitions(class))
        .chain(activity_service_methods(class))
        .chain(super::bootstrap::text_utils::interface_methods(class))
        .chain(super::bootstrap::widget_listeners::definitions(class))
        .chain(
            super::class_queries::FOR_NAME_SIGNATURES
                .into_iter()
                .filter(move |_| class == "java/lang/Class")
                .map(|desc| Method {
                    name: "forName".into(),
                    descriptor: desc.into(),
                    access_flags: 9,
                    code: None,
                }),
        )
        .chain((class == "java/lang/Class").then(|| Method {
            name: "isAssignableFrom".into(),
            descriptor: "(Ljava/lang/Class;)Z".into(),
            access_flags: 1,
            code: None,
        }))
        .chain(application_methods(class))
        // ContextWrapper.java:106–117. Both methods are inherited by Application.
        .chain((class == "android/content/ContextWrapper").then(|| Method {
            name: "getBaseContext".into(),
            descriptor: "()Landroid/content/Context;".into(),
            access_flags: 1,
            code: None,
        }))
        .chain((class == "android/content/ContextWrapper").then(|| Method {
            name: "attachBaseContext".into(),
            descriptor: "(Landroid/content/Context;)V".into(),
            access_flags: 4,
            code: None,
        }))
        .chain(
            RESOURCE_METHODS
                .into_iter()
                .filter(move |_| class == "android/content/res/Resources")
                .map(|(name, descriptor)| Method {
                    name: name.into(),
                    descriptor: descriptor.into(),
                    access_flags: 1,
                    code: None,
                }),
        )
        .chain(super::bytecode::factory::definitions(class))
        .chain(super::object_equals::definition(class))
        .chain(super::bootstrap::enum_access::definitions(class))
        .chain(super::bootstrap::reference::definition(class))
        .chain(context_methods(class))
        .chain(theme_method(class))
        .chain(super::preferences::definitions(class))
        .chain(super::bytecode::jni_static::preference_manager::definitions(class))
        .chain(package_method(class))
        .chain(metadata_method(class))
        .chain(super::thread_current::definitions(class))
        .chain(super::bootstrap::executors::definition(class))
        .collect()
}

fn additional_definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    super::access_controller::definition(class)
        .into_iter()
        .chain(super::boxed::definitions(class))
        .chain(super::dex_file::definitions(class))
        .chain(super::dex_path::definitions(class))
        .chain(super::dex_path::lookup::definition(class))
        .chain(super::file_descriptor::definitions(class))
        .chain(super::bootstrap::streams::input::definitions(class))
        .chain(super::atomic::definitions(class))
        .chain(super::bootstrap::math_random::definition(class))
        .chain(super::bootstrap::random::definitions(class))
        .chain(super::bootstrap::date_format::definitions(class))
        .chain(super::bootstrap::paint::instance::definitions(class))
        .chain(super::bootstrap::color::definition(class))
        .chain(super::bootstrap::character::definitions(class))
        .chain(super::builder::definitions(class))
        .chain(super::bootstrap::hash_map::definitions(class))
        .chain(super::bootstrap::intent_filter::definitions(class))
        .chain(super::bootstrap::launcher_callbacks::definition(class))
        .chain(super::bootstrap::activity_manager::processes::definition(
            class,
        ))
        .chain(super::bootstrap::uri_matcher::definitions(class))
        .chain(super::bootstrap::uri::builder::definitions(class))
        .chain(super::map_lookup::definitions(class))
        .chain(super::bootstrap::sqlite_open_helper::definition(class))
        .chain(super::bootstrap::sqlite_database::definitions(class))
        .chain(super::bootstrap::cursor::sqlite::definitions(class))
        .chain(super::array_list::definition(class))
        .chain(super::json_array::definitions(class))
        .chain(super::arrays::copy_of::definitions(class))
        .chain(super::bootstrap::readers::definitions(class))
}

// Extend the same method table in two passes to keep iterator types shallow.
fn service_and_collection_definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    super::bootstrap::provider::definitions(class)
        .chain(super::bootstrap::binder::definitions(class))
        .chain(super::bootstrap::bundle::definitions(class))
        .chain(super::asset_tables::xml::definitions(class))
        .chain(super::bytecode::cow::definitions(class))
        .chain(super::bootstrap::unmodifiable_map::definition(class))
        .chain(super::bytecode::synchronized_list::definitions(class))
        .chain(super::bytecode::hash_set::definitions(class))
        .chain(super::bytecode::network_interface::definitions(class))
        .chain(super::constructors::throwable::string_method(
            class,
            "getMessage",
        ))
        .chain(super::constructors::throwable::string_method(
            class,
            "getLocalizedMessage",
        ))
        .chain(super::constructors::throwable::string_method(
            class, "toString",
        ))
        .chain(super::constructors::throwable::cause::definitions(class))
        .chain(super::file::definitions(class))
        .chain(super::bootstrap::charset::definitions(class))
        .chain(super::bootstrap::environment::definition(class))
        .chain(super::bootstrap::handler::definition(class))
        .chain(super::bytecode::message_dispatch::definition(class))
        .chain(super::bootstrap::process_name::definition(class))
        .chain(super::bootstrap::looper::definitions(class))
        .chain(super::bootstrap::message::definitions(class))
        .chain(super::bootstrap::handler::send::definitions(class))
        .chain(super::bootstrap::text_utils::definition(class))
        .chain(super::bootstrap::read_write_lock::definitions(class))
        .chain(super::bootstrap::reentrant_lock::definitions(class))
        .chain(super::bootstrap::time_unit::definitions(class))
        .chain(super::bootstrap::providers::definitions(class))
        .chain(super::bootstrap::uuid::definitions(class))
        .chain(super::bootstrap::choreographer::definitions(class))
        .chain(super::bootstrap::trace::definitions(class))
        .chain(super::bootstrap::work_source::definitions(class))
        .chain(super::bootstrap::process::definitions(class))
        .chain(super::bootstrap::settings::definition(class))
        .chain(super::bootstrap::uri::definition(class))
        .chain(super::bootstrap::uri::accessors::definitions(class))
        .chain(super::bootstrap::uri::list::definitions(class))
        .chain(super::bootstrap::log::definitions(class))
        .chain(super::bootstrap::base64::definitions(class))
        .chain(super::system_clock::definitions(class))
        .chain(super::system_methods::definitions(class))
}

pub(super) fn check_string_declaration(
    e: &Engine,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    let Some(flags) = string_flags(name, descriptor).filter(|flags| flags & 8 == 0) else {
        return Ok(false);
    };
    let class = e
        .java_methods
        .classes
        .get("java/lang/String")
        .ok_or_else(|| Error::JavaClassInitializationUnavailable("java/lang/String".into()))?;
    if class.source.is_some()
        || class.definition.name != "Ljava/lang/String;"
        || class.definition.access_flags != 0x11
        || !matches!(
            class.bootstrap_shape.as_ref().map(|s| s.initializer),
            Some(super::bootstrap::shapes::Initializer::String)
        )
    {
        return Err(Error::InvalidJavaMethod(
            "declaring class differs from pinned String".into(),
        ));
    }
    let method = class
        .definition
        .methods
        .iter()
        .find(|m| m.name == name && m.descriptor == descriptor)
        .ok_or_else(|| Error::JavaLinkingUnavailable("missing String method declaration".into()))?;
    if method.access_flags != flags || method.code.is_some() {
        return Err(Error::InvalidJavaMethod(
            "String method declaration differs from pinned source".into(),
        ));
    }
    Ok(true)
}

pub(in crate::java) const THEME: &str = "android/content/res/Resources$Theme";
pub(in crate::java) const RESOLVE_ATTRIBUTE: &str = "(ILandroid/util/TypedValue;Z)Z";
pub(in crate::java) fn theme_method(class: &str) -> Option<Method> {
    (class == THEME).then(|| Method {
        name: "resolveAttribute".into(),
        descriptor: RESOLVE_ATTRIBUTE.into(),
        access_flags: 1,
        code: None,
    })
}

pub(in crate::java) const RESOURCE_METHODS: [(&str, &str); 3] = [
    ("getXml", "(I)Landroid/content/res/XmlResourceParser;"),
    ("getDisplayMetrics", "()Landroid/util/DisplayMetrics;"),
    ("getString", "(I)Ljava/lang/String;"),
];

// Explicit JNI allowlist for Context queries, followed by validation of the
// pinned declaration. Android 16 hiddenapi-flags.csv marks the three Context
// getResources declarations and public Resources queries as sdk.
pub(super) fn check_context_declaration(
    e: &Engine,
    class: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    let flags = match (class, name, descriptor) {
        ("android/content/Context", "getString", "(I)Ljava/lang/String;") => 17,
        (SERVICE_INFO, "getForegroundServiceType", "()I")
        | (THEME, "resolveAttribute", RESOLVE_ATTRIBUTE) => 1,
        (_, name, descriptor) if PACKAGE_METHODS.contains(&(name, descriptor)) => {
            package_flags(class)
        }
        ("android/content/res/Resources", name, descriptor)
            if RESOURCE_METHODS.contains(&(name, descriptor)) =>
        {
            1
        }
        (_, name, descriptor)
            if name != "getSharedPreferences" && CONTEXT_METHODS.contains(&(name, descriptor)) =>
        {
            context_flags(class)
        }
        _ => return Ok(false),
    };
    if flags == 0 {
        return Ok(false);
    }
    let owner = e
        .java_methods
        .classes
        .get(class)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(class.into()))?;
    if owner.source.is_some() || owner.definition.name != format!("L{class};") {
        return Err(Error::InvalidJavaMethod(format!(
            "declaring class differs from pinned {class}"
        )));
    }
    let method = owner
        .definition
        .methods
        .iter()
        .find(|m| m.name == name && m.descriptor == descriptor)
        .ok_or_else(|| {
            Error::JavaLinkingUnavailable(format!("missing {class}->{name} declaration"))
        })?;
    if method.access_flags != flags || method.code.is_some() {
        return Err(Error::InvalidJavaMethod(format!(
            "{class}->{name} declaration differs from pinned source"
        )));
    }
    Ok(true)
}

pub(super) fn invoke_virtual(
    engine: &mut Engine,
    target: &MemberReference,
    receiver: u64,
) -> Result<Option<u64>, Error> {
    super::validate_lookup(&target.name, &target.descriptor, false)?;
    if target.name == "<init>" {
        return Err(Error::InvalidJavaMethod(
            "constructor cannot be invoked virtually".into(),
        ));
    }
    let owner = super::classes::name(&target.owner)?;
    let Some(declaration) = declarations().iter().find(|method| {
        method.class_name == owner
            && method.name == target.name
            && method.descriptor == target.descriptor
    }) else {
        return Ok(None);
    };
    super::archive::ensure_loaded(engine, &owner)?;
    let class = &engine.java_methods.classes[&owner];
    // This backend is for a public method on the exact final, source-pinned String
    // class. It makes no guess about inheritance, overriding, interfaces, or APK bodies.
    if class.source.is_some()
        || class.definition.access_flags != 0x11
        || !super::bootstrap::owns(&owner)
    {
        return Err(Error::InvalidJavaMethod(
            "native SDK declaring class differs from pinned source".into(),
        ));
    }
    let Some(method) = class
        .definition
        .methods
        .iter()
        .find(|method| method.name == target.name && method.descriptor == target.descriptor)
    else {
        return Err(Error::JavaLinkingUnavailable(
            "native SDK method declaration missing".into(),
        ));
    };
    if method.access_flags != declaration.access_flags || method.code.is_some() {
        return Err(Error::InvalidJavaMethod(
            "native SDK method declaration differs from pinned source".into(),
        ));
    }
    if receiver == 0 {
        return Err(Error::InvalidJavaObject(
            "null virtual receiver; Java exception delivery unavailable".into(),
        ));
    }
    match declaration.backend {
        Backend::StringToCharArray => {
            let contents = crate::strings::contents(engine, receiver)?;
            super::arrays::from_chars(engine, &owner, &contents).map(Some)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn target() -> MemberReference {
        MemberReference {
            owner: "Ljava/lang/String;".into(),
            name: "toCharArray".into(),
            descriptor: "()[C".into(),
        }
    }
    #[test]
    fn string_native_returns_fresh_exact_utf16_arrays_even_for_empty_strings() {
        let mut engine = Engine::new().unwrap();
        for units in [
            vec![],
            vec![
                0, 65, 0xff, 0x8000, 0xffff, 0xd800, 66, 0xdfff, 0xd83d, 0xde00,
            ],
        ] {
            let string = engine.intern_utf16_string(&units).unwrap();
            let first = invoke_virtual(&mut engine, &target(), string)
                .unwrap()
                .unwrap();
            let second = invoke_virtual(&mut engine, &target(), string)
                .unwrap()
                .unwrap();
            assert_ne!(first, second);
            for object in [first, second] {
                assert_eq!(
                    super::super::arrays::descriptor(&engine, object),
                    Some("[C")
                );
                assert_eq!(
                    super::super::arrays::length(&engine, object).unwrap(),
                    units.len()
                );
                for (index, &unit) in units.iter().enumerate() {
                    assert_eq!(
                        super::super::arrays::get_char(&engine, object, index as i32).unwrap(),
                        unit
                    );
                }
            }
            if !units.is_empty() {
                super::super::arrays::set_char(&mut engine, first, 0, 0xabcd).unwrap();
                assert_eq!(
                    super::super::arrays::get_char(&engine, second, 0).unwrap(),
                    units[0]
                );
                assert_eq!(
                    crate::strings::contents(&engine, string).unwrap().as_ref(),
                    units
                );
            }
        }
        assert_eq!(
            engine.java_methods.classes["java/lang/String"].state,
            super::super::classes::State::Uninitialized
        );
        assert!(engine.java_methods.ids.is_empty());
    }
    #[test]
    fn native_entry_rejects_wrong_receivers_and_changed_declarations_without_faking_success() {
        let mut engine = Engine::new().unwrap();
        let string = engine.new_utf16_string(&[65]).unwrap();
        let object = engine.new_object(0).unwrap();
        let array = super::super::arrays::allocate(&mut engine, "Caller", "[C", 1).unwrap();
        for receiver in [0, object, array, u64::MAX] {
            let cursor = engine.objects.next;
            assert!(invoke_virtual(&mut engine, &target(), receiver).is_err());
            assert_eq!(engine.objects.next, cursor);
        }
        let mut unknown = target();
        unknown.name = "other".into();
        assert!(invoke_virtual(&mut engine, &unknown, string)
            .unwrap()
            .is_none());
        unknown = target();
        unknown.descriptor = "()Ljava/lang/Object;".into();
        assert!(invoke_virtual(&mut engine, &unknown, string)
            .unwrap()
            .is_none());
        for flags in [1, 0x109, 0x102, 0x401] {
            let definition = std::sync::Arc::get_mut(
                &mut engine
                    .java_methods
                    .classes
                    .get_mut("java/lang/String")
                    .unwrap()
                    .definition,
            )
            .unwrap();
            definition.methods[0].access_flags = flags;
            let cursor = engine.objects.next;
            assert!(invoke_virtual(&mut engine, &target(), string).is_err());
            assert_eq!(engine.objects.next, cursor);
        }
        let definition = std::sync::Arc::get_mut(
            &mut engine
                .java_methods
                .classes
                .get_mut("java/lang/String")
                .unwrap()
                .definition,
        )
        .unwrap();
        definition.methods.clear();
        assert!(matches!(
            invoke_virtual(&mut engine, &target(), string),
            Err(Error::JavaLinkingUnavailable(_))
        ));
    }
    #[test]
    fn array_allocation_failure_keeps_string_and_can_be_retried() {
        let mut engine = Engine::new().unwrap();
        let string = engine.new_utf16_string(&[0xd800, 65]).unwrap();
        let cursor = engine.objects.next;
        engine.objects.next = u64::MAX;
        assert!(invoke_virtual(&mut engine, &target(), string).is_err());
        assert_eq!(engine.objects.next, u64::MAX);
        assert_eq!(
            crate::strings::contents(&engine, string).unwrap().as_ref(),
            [0xd800, 65]
        );
        engine.objects.next = cursor;
        let array = invoke_virtual(&mut engine, &target(), string)
            .unwrap()
            .unwrap();
        assert_eq!(array, cursor);
        assert_eq!(
            super::super::arrays::get_char(&engine, array, 0).unwrap(),
            0xd800
        );
        assert_eq!(
            super::super::arrays::get_char(&engine, array, 1).unwrap(),
            65
        );
    }
}
