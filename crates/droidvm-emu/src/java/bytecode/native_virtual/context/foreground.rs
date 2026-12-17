//! Android 16 ContextImpl.java:1987–1998,2007–2009,2028–2037,2708–2713.
//! Only locally constructed intents without nested data are prepared here.
use super::{
    fields, read_ref, throwable, Construction, Engine, Error, MemberReference, Operand, Register,
    Returned, INFO, PKG,
};
use crate::java::{constructors::assign, values::Value};
const INTENT: &str = "android/content/Intent";
const COMPONENT: &str = "Landroid/content/ComponentName;";
const STRING: &str = "Ljava/lang/String;";
const AMS: &str =
    "ActivityManager.getService() unavailable for IActivityManager.startService (foreground)";

fn int(e: &mut Engine, id: u64, owner: &str, name: &str) -> Result<i32, Error> {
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

// Intent.java:11887–11897,11920–12039. Preserve Java UTF-16 in the
// exception, including unpaired surrogates in a caller-supplied action.
fn implicit(e: &mut Engine, package: u64, id: u64) -> Result<Returned, Error> {
    let info = read_ref(e, package, PKG, "mApplicationInfo", INFO)?;
    if int(
        e,
        info,
        "android/content/pm/ApplicationInfo",
        "targetSdkVersion",
    )? < 21
    {
        return Err(Error::JavaLinkingUnavailable(
            "implicit service Intent requires legacy Log.w and Debug.getCallers".into(),
        ));
    }
    let mut units: Vec<_> = "Service Intent must be explicit: Intent { "
        .encode_utf16()
        .collect();
    let mut first = true;
    for (name, prefix) in [
        ("mAction", "act="),
        ("mType", "typ="),
        ("mIdentifier", "id="),
    ] {
        let value = read_ref(e, id, INTENT, name, STRING)?;
        if value != 0 {
            if !first {
                units.push(32);
            }
            units.extend(prefix.encode_utf16());
            units.extend_from_slice(&crate::strings::contents(e, value)?);
            first = false;
        }
    }
    for (name, prefix) in [("mFlags", "flg"), ("mExtendedFlags", "xflg")] {
        let value = int(e, id, INTENT, name)?;
        if value != 0 {
            if !first {
                units.push(32);
            }
            units.extend(format!("{prefix}=0x{value:x}").encode_utf16());
            first = false;
        }
    }
    units.extend(" }".encode_utf16());
    let message = e.new_utf16_string(&units)?;
    let object = throwable::construct_native(
        e,
        "java/lang/IllegalArgumentException",
        throwable::Message::Reference(message),
    )?;
    Err(Error::UncaughtJavaException { object })
}

fn check_local(e: &mut Engine, id: u64) -> Result<(), Error> {
    if !e
        .java_instances
        .values
        .get(&id)
        .is_some_and(|v| v.class == INTENT && v.construction == Construction::Complete)
    {
        return Err(Error::InvalidJavaObject(
            "expected a constructed framework Intent".into(),
        ));
    }
    for (name, ty) in [
        ("mExtras", "Landroid/os/Bundle;"),
        ("mSelector", "Landroid/content/Intent;"),
        ("mClipData", "Landroid/content/ClipData;"),
        ("mOriginalIntent", "Landroid/content/Intent;"),
        ("mData", "Landroid/net/Uri;"),
        ("mCategories", "Landroid/util/ArraySet;"),
        ("mSourceBounds", "Landroid/graphics/Rect;"),
    ] {
        if read_ref(e, id, INTENT, name, ty)? != 0 {
            return Err(Error::JavaLinkingUnavailable(format!(
                "unsupported service Intent field {name}"
            )));
        }
    }
    if int(e, id, INTENT, "mLocalFlags")? != 0 || int(e, id, INTENT, "mContentUserHint")? != -2 {
        return Err(Error::JavaLinkingUnavailable(
            "nonlocal service Intent".into(),
        ));
    }
    Ok(())
}

pub(super) fn start(e: &mut Engine, package: u64, args: &[Register]) -> Result<Returned, Error> {
    // configure_application_uid permits only application IDs, so the
    // Process.SYSTEM_UID warning never runs in this profile.
    e.application_uid
        .ok_or_else(|| Error::DeviceProfile("missing application UID".into()))?;
    let id = match args {
        [Register::Word(0) | Register::Reference(0)] => {
            let message = concat!(
                "Attempt to invoke virtual method 'android.content.ComponentName ",
                "android.content.Intent.getComponent()' on a null object reference"
            );
            return Err(Error::UncaughtJavaException {
                object: throwable::null_with_message(e, message)?,
            });
        }
        [Register::Reference(id)] => *id,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "startForegroundService arguments".into(),
            ))
        }
    };
    check_local(e, id)?;
    let component = read_ref(e, id, INTENT, "mComponent", COMPONENT)?;
    let recipient = if component == 0 {
        let target = read_ref(e, id, INTENT, "mPackage", STRING)?;
        if target == 0 {
            return implicit(e, package, id);
        }
        target
    } else {
        read_ref(
            e,
            component,
            "android/content/ComponentName",
            "mPackage",
            STRING,
        )?
    };
    // Intent.java:13003–13124. A locally constructed Intent with no
    // extras, clip, selector, data or local flags has no parcel, URI or
    // StrictMode work on either side of the package boundary.
    let source = read_ref(e, package, PKG, "mPackageName", STRING)?;
    let _leaving_package = recipient != source
        && (recipient == 0
            || source == 0
            || crate::strings::contents(e, recipient)? != crate::strings::contents(e, source)?);
    // bp2a android.security.prevent_intent_redirect is read-only enabled.
    // Intent.java:7762,11363,12423–12470 marks even an empty extras set.
    let old = int(e, id, INTENT, "mExtendedFlags")?;
    assign(
        e,
        id,
        INTENT,
        "mExtendedFlags",
        "I",
        Value::Int(old | (1 << 2)),
    )?;
    // ActivityManager.java:5779–5796 resolves the binder before evaluating
    // arguments to startService. Do not fabricate a ComponentName.
    Err(Error::JavaLinkingUnavailable(AMS.into()))
}

#[cfg(test)]
mod tests;
