//! Android 16 PreferenceManager.java:544–560. Both Context calls are virtual.
//! Storage policy and file lookup belong to Context.getSharedPreferences.
use super::{invalid, Engine, Error, Returned};
use crate::java::{
    bytecode::{execute_entry, native_virtual, Register},
    linking::{virtual_method, Dispatch},
    preferences,
};
use droidvm_apk::dex::{MemberReference, Method};

mod defaults;
const OWNER: &str = "android/preference/PreferenceManager";
const METHODS: [(&str, &str); 4] = [
    (
        "getDefaultSharedPreferencesName",
        "(Landroid/content/Context;)Ljava/lang/String;",
    ),
    (
        "getDefaultSharedPreferences",
        "(Landroid/content/Context;)Landroid/content/SharedPreferences;",
    ),
    ("setDefaultValues", "(Landroid/content/Context;IZ)V"),
    (
        "setDefaultValues",
        "(Landroid/content/Context;Ljava/lang/String;IIZ)V",
    ),
];

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| class == OWNER)
        .map(|(name, signature)| Method {
            name: name.into(),
            descriptor: signature.into(),
            access_flags: 9,
            code: None,
        })
}

fn call(
    e: &mut Engine,
    context: u64,
    name: &str,
    descriptor: &str,
    args: &[Register],
) -> Result<u64, Error> {
    let target = MemberReference {
        owner: "Landroid/content/Context;".into(),
        name: name.into(),
        descriptor: descriptor.into(),
    };
    if context == 0 {
        native_virtual::check_null_virtual(e, &target)?;
    }
    let (owner, index) = virtual_method(e, OWNER, &target, context, Dispatch::Virtual)?;
    let result = if e.java_methods.classes[&owner].source.is_some() {
        let mut registers = vec![Register::Reference(context)];
        registers.extend_from_slice(args);
        let frame = native_virtual::resolved_frame(e, owner, index, &registers)?;
        execute_entry(frame, Some(e))?
    } else {
        native_virtual::context::jni_query(e, &target, context, args)?
    };
    match result {
        Returned::Reference(value) => Ok(value),
        _ => Err(invalid("expected a reference from Context")),
    }
}

fn default_name(e: &mut Engine, context: u64) -> Result<u64, Error> {
    let package = call(e, context, "getPackageName", "()Ljava/lang/String;", &[])?;
    // JLS 5.1.11: concatenating a null reference uses the literal "null".
    let mut units = if package == 0 {
        "null".encode_utf16().collect::<Vec<_>>()
    } else {
        crate::strings::contents(e, package)?.to_vec()
    };
    units.extend("_preferences".encode_utf16());
    e.new_utf16_string(&units)
}

pub(super) fn invoke(
    e: &mut Engine,
    class: &str,
    method: &Method,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if class != OWNER || !METHODS.contains(&(method.name.as_str(), method.descriptor.as_str())) {
        return Ok(None);
    }
    if method.access_flags != 9
        || method.code.is_some()
        || !e.java_methods.classes.get(OWNER).is_some_and(|c| {
            c.source.is_none()
                && c.bootstrap_shape.is_some()
                && c.definition.methods.iter().any(|m| {
                    m.name == method.name
                        && m.descriptor == method.descriptor
                        && m.access_flags == 9
                        && m.code.is_none()
                })
        })
    {
        return Err(invalid("unverified PreferenceManager declaration"));
    }
    if method.name == "setDefaultValues" {
        return defaults::set(e, &method.descriptor, args).map(Some);
    }
    let context = match args {
        [Register::Reference(id)] => *id,
        [Register::Word(0)] => 0,
        _ => return Err(invalid("PreferenceManager requires one Context argument")),
    };
    let name = default_name(e, context)?;
    let result = if method.name == "getDefaultSharedPreferencesName" {
        name
    } else {
        call(
            e,
            context,
            "getSharedPreferences",
            preferences::OPEN,
            &[Register::Reference(name), Register::Word(0)],
        )?
    };
    Ok(Some(Returned::Reference(result)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{
        application, bootstrap, classes, constructors::assign, file, instances, values::Value,
    };
    fn run(e: &mut Engine, receiver: u64, index: usize) -> Result<u64, Error> {
        let method = definitions(OWNER).nth(index).unwrap();
        match super::super::bootstrap(e, OWNER, &method, &[Register::Reference(receiver)])? {
            Some(Returned::Reference(id)) => Ok(id),
            _ => panic!("expected static preference result"),
        }
    }

    pub(super) fn context() -> (Engine, u64, u64) {
        let (mut e, _, pkg, _, _, ctx) = application::context_fixture();
        let tid = e.current_tid;
        classes::initialize_engine(&mut e, OWNER, tid).unwrap();
        let app = bootstrap::new_default(&mut e, OWNER, "Landroid/app/Application;").unwrap();
        e.attach_application_context(app, ctx).unwrap();
        let data = e.new_string("/data/user/0/example.app").unwrap();
        let dir = instances::allocate(&mut e, OWNER, "Ljava/io/File;").unwrap();
        file::initialize(&mut e, dir, data).unwrap();
        assign(
            &mut e,
            pkg,
            "android/app/LoadedApk",
            "mCredentialProtectedDataDirFile",
            "Ljava/io/File;",
            Value::Reference(dir),
        )
        .unwrap();
        assign(
            &mut e,
            ctx,
            "android/app/ContextImpl",
            "mFlags",
            "I",
            Value::Int(0x10),
        )
        .unwrap();
        e.configure_guest_user_unlocking_or_unlocked(true).unwrap();
        (e, app, ctx)
    }

    #[test]
    fn context_name_and_private_store_follow_the_attached_application() {
        let (mut e, app, ctx) = context();
        let name = run(&mut e, app, 0).unwrap();
        assert_eq!(
            crate::strings::contents(&e, name).unwrap().as_ref(),
            "example.app_preferences".encode_utf16().collect::<Vec<_>>()
        );
        assert_ne!(name, run(&mut e, ctx, 0).unwrap());
        assert!(matches!(
            run(&mut e, 0, 0),
            Err(Error::UncaughtJavaException { .. })
        ));
        assert!(run(&mut e, app, 1).is_err());
        let xml = br#"<map><string name="key">from guest</string></map>"#;
        e.mount_read_only(
            b"/data/user/0/example.app/shared_prefs",
            [(
                b"example.app_preferences.xml".to_vec(),
                std::sync::Arc::from(xml.as_slice()),
            )],
        )
        .unwrap();
        let store = run(&mut e, app, 1).unwrap();
        assert_ne!(store, 0);
        let key = e.new_string("key").unwrap();
        let Returned::Reference(result) = preferences::invoke(
            &mut e,
            store,
            "getString",
            &[Register::Reference(key), Register::Word(0)],
        )
        .unwrap() else {
            panic!("expected string")
        };
        assert_eq!(
            crate::strings::contents(&e, result).unwrap().as_ref(),
            "from guest".encode_utf16().collect::<Vec<_>>()
        );
        assert_eq!(store, run(&mut e, ctx, 1).unwrap());
        assert_eq!(
            store,
            call(
                &mut e,
                ctx,
                "getSharedPreferences",
                preferences::OPEN,
                &[Register::Reference(name), Register::Word(0)]
            )
            .unwrap()
        );
    }
}
