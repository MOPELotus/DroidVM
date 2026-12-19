//! Android 16 Uri.java:459–466,495–510,525,535,566–579,603,623,668,705.
//! Parsing stores the input untouched. Accessors populate caches on demand.
use super::{assign, construct, hierarchy, sentinel, Engine, Error, Value, ABSTRACT, STRING, URI};
use crate::java::{bytecode::Register, constructors::throwable};
use droidvm_apk::dex::Method;
const STRING_URI: &str = "android/net/Uri$StringUri";
const DESC: &str = "(Ljava/lang/String;)Landroid/net/Uri;";

pub(in crate::java) fn definition(class: &str) -> Option<Method> {
    (class == URI).then(|| Method {
        name: "parse".into(),
        descriptor: DESC.into(),
        access_flags: 9,
        code: None,
    })
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    owner: &str,
    method: &Method,
    args: &[Register],
) -> Result<Option<u64>, Error> {
    if owner != URI || method.name != "parse" || method.descriptor != DESC {
        return Ok(None);
    }
    let class = e
        .java_methods
        .classes
        .get(URI)
        .ok_or_else(|| Error::JavaClassInitializationUnavailable(URI.into()))?;
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 9
        || method.code.is_some()
        || !class.definition.methods.iter().any(|m| {
            m.name == method.name && m.descriptor == DESC && m.access_flags == 9 && m.code.is_none()
        })
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected Uri.parse declaration".into(),
        ));
    }
    let text = match args {
        [Register::Word(0)] => 0,
        [Register::Reference(id)] if *id == 0 || crate::strings::is_string(e, *id) => *id,
        _ => {
            return Err(Error::InvalidJavaMethod(
                "Uri.parse expects one String".into(),
            ))
        }
    };
    construct(e, &[URI, ABSTRACT, STRING_URI], |e, id, class| {
        if class == ABSTRACT {
            hierarchy(e, id)?;
        }
        if class == STRING_URI {
            let pending = sentinel(e)?;
            for name in ["cachedSsi", "cachedFsi"] {
                assign(e, id, STRING_URI, name, "I", Value::Int(-2))?;
            }
            assign(
                e,
                id,
                STRING_URI,
                "scheme",
                STRING,
                Value::Reference(pending),
            )?;
            if text == 0 {
                return Err(Error::UncaughtJavaException {
                    object: throwable::null_with_message(e, "uriString")?,
                });
            }
            assign(
                e,
                id,
                STRING_URI,
                "uriString",
                STRING,
                Value::Reference(text),
            )?;
        }
        Ok(())
    })
    .map(Some)
}
