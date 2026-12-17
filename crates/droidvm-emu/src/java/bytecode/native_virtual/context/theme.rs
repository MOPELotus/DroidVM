//! Android 16 Context.java:1091, ContextWrapper.java:168–170,
//! ContextImpl.java:498–517 and Resources.java:213–237,1757–1761.
use super::{
    fields, read_ref, text, Engine, Error, MemberReference, Operand, Register, Returned, BASE, IMPL,
};
use crate::java::{
    constructors::assign,
    monitor,
    native_methods::{self, RESOLVE_ATTRIBUTE, THEME},
    values::Value,
};

const TYPE: &str = "Landroid/content/res/Resources$Theme;";

pub(super) fn matches_query(target: &MemberReference) -> bool {
    (target.name == "getTheme" && target.descriptor == "()Landroid/content/res/Resources$Theme;")
        || (target.owner == TYPE
            && target.name == "resolveAttribute"
            && target.descriptor == RESOLVE_ATTRIBUTE)
}

// Android 16 framework style IDs: Theme, Theme.Holo, Theme.DeviceDefault,
// Theme.DeviceDefault.Light.DarkActionBar. ContextImpl starts with ID_NULL.
fn select(current: i32, target_sdk: i32) -> u32 {
    if current != 0 {
        return current as u32;
    }
    match target_sdk {
        ..=10 => 0x0103_0005,
        11..=13 => 0x0103_006b,
        14..=23 => 0x0103_0128,
        _ => 0x0103_013f,
    }
}

fn integer(e: &mut Engine, id: u64, owner: &str, name: &str) -> Result<i32, Error> {
    let field = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor: "I".into(),
    };
    match fields::read_instance(e, owner, &field, 0, id)? {
        Operand::Word(value) => Ok(value as i32),
        _ => Err(Error::InvalidJavaField(name.into())),
    }
}

pub(super) fn get(e: &mut Engine, id: u64, args: &[Register]) -> Result<u64, Error> {
    if !args.is_empty() {
        return Err(Error::InvalidJavaMethod(
            "getTheme takes no arguments".into(),
        ));
    }
    let lock = read_ref(e, id, IMPL, "mThemeLock", "Ljava/lang/Object;")?;
    monitor::synchronized(e, lock, |e| {
        let theme = read_ref(e, id, IMPL, "mTheme", TYPE)?;
        if theme != 0 {
            e.resource_theme_parts(theme)?;
            return Ok(theme);
        }
        let current = integer(e, id, IMPL, "mThemeResource")?;
        let outer = read_ref(e, id, IMPL, "mOuterContext", BASE)?;
        let info = text::call(
            e,
            outer,
            BASE,
            "getApplicationInfo",
            "()Landroid/content/pm/ApplicationInfo;",
            &[],
        )?;
        let sdk = integer(
            e,
            info,
            "android/content/pm/ApplicationInfo",
            "targetSdkVersion",
        )?;
        let style = select(current, sdk);
        let resources = e.context_resources(id)?;
        let theme = e.new_resource_theme(resources)?;
        e.apply_initial_resource_style(theme, style)?;
        assign(e, id, IMPL, "mThemeResource", "I", Value::Int(style as i32))?;
        assign(e, id, IMPL, "mTheme", TYPE, Value::Reference(theme))?;
        Ok(theme)
    })
}

pub(super) fn resolve(
    e: &mut Engine,
    id: u64,
    target: &MemberReference,
    args: &[Register],
) -> Result<Returned, Error> {
    if !native_methods::check_context_declaration(e, THEME, &target.name, &target.descriptor)? {
        return Err(Error::InvalidJavaMethod("unknown Theme query".into()));
    }
    let [Register::Word(key), value, Register::Word(resolve @ 0..=1)] = args else {
        return Err(Error::InvalidJavaMethod(
            "unexpected resolveAttribute arguments".into(),
        ));
    };
    let out = match value {
        Register::Reference(id) => *id,
        Register::Word(0) => 0,
        _ => return Err(Error::InvalidJavaMethod("expected a TypedValue".into())),
    };
    e.resolve_resource_attribute(id, *key, out, *resolve != 0)
        .map(|found| Returned::Word(u32::from(found)))
}

#[test]
fn theme_selection_respects_sdk_boundaries_and_existing_resource() {
    for (sdk, expected) in [
        (10, 0x0103_0005),
        (11, 0x0103_006b),
        (13, 0x0103_006b),
        (14, 0x0103_0128),
        (23, 0x0103_0128),
        (24, 0x0103_013f),
        (36, 0x0103_013f),
    ] {
        assert_eq!(select(0, sdk), expected);
        assert_eq!(select(0x7f09_0002, sdk), 0x7f09_0002);
    }
}
