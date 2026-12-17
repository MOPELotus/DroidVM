//! Android 16 Settings.java:4143, 4174, 4306–4318.
use crate::{java::assignability, Engine, Error};
use droidvm_apk::dex::Method;
use std::sync::Arc;

const OWNER: &str = "android/provider/Settings$System";
const DESC: &str = "(Landroid/content/ContentResolver;Ljava/lang/String;)Ljava/lang/String;";

impl Engine {
    /// Bind the Android ID for this guest application once.
    pub fn configure_android_id(&mut self, android_id: &str) -> Result<(), Error> {
        let class = self.java_methods.classes.get_mut(OWNER).unwrap();
        if class.android_id.is_some() {
            return Err(Error::DeviceProfile("Android ID already bound".into()));
        }
        class.android_id = Some(Arc::from(android_id));
        Ok(())
    }
}

// The exact Android 16 hiddenapi declaration is public-api,sdk,system-api,test-api.
pub(in crate::java) fn definition(owner: &str) -> Option<Method> {
    (owner == OWNER).then(|| Method {
        name: "getString".into(),
        descriptor: DESC.into(),
        access_flags: 9,
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    descriptor: &str,
) -> Result<bool, Error> {
    if (owner, name, descriptor) != (OWNER, "getString", DESC) {
        return Ok(false);
    }
    let class = e
        .java_methods
        .classes
        .get(owner)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(owner.into()))?;
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || !class.definition.methods.iter().any(|m| {
            m.name == name && m.descriptor == descriptor && m.access_flags == 9 && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected Settings.System declaration".into(),
        ));
    }
    Ok(true)
}

// The emulator reads the explicitly bound settings snapshot without a provider.
pub(in crate::java) fn get_string(e: &mut Engine, resolver: u64, name: u64) -> Result<u64, Error> {
    if resolver == 0 || !assignability::reference(e, resolver, "Landroid/content/ContentResolver;")?
    {
        return Err(Error::InvalidJavaObject("expected ContentResolver".into()));
    }
    if name == 0
        || !crate::strings::contents(e, name)?
            .iter()
            .copied()
            .eq("android_id".encode_utf16())
    {
        return Ok(0);
    }
    match e.java_methods.classes[OWNER].android_id.clone() {
        Some(id) => e.new_string(&id),
        None => Ok(0),
    }
}
