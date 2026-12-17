//! Android 16 Intent.java:7894,8058–8060 and ComponentName.java:41–43,
//! 103–135,386–395. The profile initializes the parcel creator for `ComponentName`.
use super::{Dispatch, Engine, Error, Register};
use crate::java::{
    class_queries,
    constructors::{assign, class_value::construct_on},
    instances::Construction,
    linking::virtual_method,
    values::Value,
};
use droidvm_apk::dex::MemberReference;

const INTENT: &str = "android/content/Intent";
const COMPONENT: &str = "android/content/ComponentName";
const STRING: &str = "Ljava/lang/String;";
const ACTION: &str = "(Ljava/lang/String;)V";
const CONTEXT_CLASS: &str = "(Landroid/content/Context;Ljava/lang/Class;)V";
const CONTEXT_STRING: &str = "(Landroid/content/Context;Ljava/lang/String;)V";
const STRING_STRING: &str = "(Ljava/lang/String;Ljava/lang/String;)V";

pub(in crate::java::bytecode) fn matches(owner: &str, signature: &str) -> bool {
    matches!(
        (owner, signature),
        (INTENT, "()V" | ACTION)
            | (INTENT | COMPONENT, CONTEXT_CLASS)
            | (COMPONENT, CONTEXT_STRING | STRING_STRING)
    )
}

fn package_name(e: &mut Engine, context: u64) -> Result<u64, Error> {
    let target = MemberReference {
        owner: "Landroid/content/Context;".into(),
        name: "getPackageName".into(),
        descriptor: "()Ljava/lang/String;".into(),
    };
    if context == 0 {
        super::check_null_virtual(e, &target)?;
    }
    let (owner, index) = virtual_method(e, COMPONENT, &target, context, Dispatch::Virtual)?;
    let result = if e.java_methods.classes[&owner].source.is_some() {
        let frame = super::resolved_frame(e, owner, index, &[Register::Reference(context)])?;
        super::super::execute_entry(frame, Some(e))?
    } else {
        super::context::jni_query(e, &target, context, &[])?
    };
    match result {
        super::super::Returned::Reference(id) if id == 0 || crate::strings::is_string(e, id) => {
            Ok(id)
        }
        _ => Err(Error::InvalidJavaMethod(
            "getPackageName must return a String".into(),
        )),
    }
}

fn component(e: &mut Engine, id: Option<u64>, context: u64, mirror: u64) -> Result<u64, Error> {
    construct_on(e, &[COMPONENT], id, |e, id, _| {
        let package = package_name(e, context)?;
        assign(
            e,
            id,
            COMPONENT,
            "mPackage",
            STRING,
            Value::Reference(package),
        )?;
        if mirror == 0 {
            super::check_null_virtual(
                e,
                &MemberReference {
                    owner: "Ljava/lang/Class;".into(),
                    name: "getName".into(),
                    descriptor: "()Ljava/lang/String;".into(),
                },
            )?;
        }
        let name = class_queries::binary_name(e, mirror)?;
        assign(e, id, COMPONENT, "mClass", STRING, Value::Reference(name))
    })
}

fn required_string(e: &mut Engine, id: u64, message: &str) -> Result<(), Error> {
    if id == 0 {
        return Err(Error::UncaughtJavaException {
            object: crate::java::constructors::throwable::null_with_message(e, message)?,
        });
    }
    crate::strings::contents(e, id).map(|_| ())
}

fn named(
    e: &mut Engine,
    receiver: u64,
    signature: &str,
    source: u64,
    name: u64,
) -> Result<u64, Error> {
    construct_on(e, &[COMPONENT], Some(receiver), |e, id, _| {
        // The String overload checks package first. The Context overload
        // checks class before invoking an overridable getPackageName().
        if signature == STRING_STRING {
            required_string(e, source, "package name is null")?;
        }
        required_string(e, name, "class name is null")?;
        let package = if signature == STRING_STRING {
            source
        } else {
            package_name(e, source)?
        };
        assign(
            e,
            id,
            COMPONENT,
            "mPackage",
            STRING,
            Value::Reference(package),
        )?;
        assign(e, id, COMPONENT, "mClass", STRING, Value::Reference(name))
    })
}

pub(in crate::java::bytecode) fn initialize(
    e: &mut Engine,
    owner: &str,
    signature: &str,
    receiver: u64,
    args: &[Register],
) -> Result<(), Error> {
    let reference = |value: &Register| match value {
        Register::Reference(id) => Ok(*id),
        Register::Word(0) => Ok(0),
        _ => Err(Error::InvalidJavaMethod(
            "expected constructor reference".into(),
        )),
    };
    if !matches(owner, signature) {
        return Err(Error::InvalidJavaMethod(
            "unknown intent or component constructor".into(),
        ));
    }
    if signature == "()V" || signature == ACTION {
        let action = match (signature, args) {
            ("()V", []) => 0,
            (ACTION, [value]) => reference(value)?,
            _ => {
                return Err(Error::InvalidJavaMethod(
                    "Intent constructor arguments".into(),
                ))
            }
        };
        return e
            .construct_action_intent(Some(receiver), action)
            .map(|_| ());
    }
    let [context, target] = args else {
        return Err(Error::InvalidJavaMethod(
            "component constructor arguments".into(),
        ));
    };
    let context = reference(context)?;
    let target = reference(target)?;
    let result = match owner {
        COMPONENT if signature != CONTEXT_CLASS => named(e, receiver, signature, context, target),
        COMPONENT => component(e, Some(receiver), context, target),
        INTENT => construct_on(e, &[INTENT], Some(receiver), |e, id, _| {
            assign(e, id, INTENT, "mContentUserHint", "I", Value::Int(-2))?;
            let value = component(e, None, context, target)?;
            assign(
                e,
                id,
                INTENT,
                "mComponent",
                "Landroid/content/ComponentName;",
                Value::Reference(value),
            )
        }),
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid component constructor".into(),
            ))
        }
    };
    if matches!(result, Err(Error::UncaughtJavaException { .. })) {
        e.java_instances
            .values
            .get_mut(&receiver)
            .unwrap()
            .construction = Construction::Failed;
    }
    result.map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{application, classes::State, instances};
    fn read(e: &Engine, id: u64, key: &str, ty: &str) -> u64 {
        let instance = &e.java_instances.values[&id];
        let Value::Reference(v) = instance.fields[&(instance.class.clone(), key.into(), ty.into())]
        else {
            panic!("expected reference")
        };
        v
    }
    #[test]
    fn simple_constructors_use_the_supplied_receiver_and_intern_actions() {
        let (mut e, ..) = application::context_fixture();
        let canonical = e.new_string("sample.ACTION").unwrap();
        crate::strings::intern_object(&mut e, canonical).unwrap();
        let other = e.new_string("sample.ACTION").unwrap();
        for (signature, args, expected) in [
            ("()V", vec![], 0),
            (ACTION, vec![Register::Word(0)], 0),
            (ACTION, vec![Register::Reference(other)], canonical),
        ] {
            let id = instances::allocate(&mut e, INTENT, "Landroid/content/Intent;").unwrap();
            initialize(&mut e, INTENT, signature, id, &args).unwrap();
            assert_eq!(read(&e, id, "mAction", STRING), expected);
            assert_eq!(
                read(&e, id, "mComponent", "Landroid/content/ComponentName;"),
                0
            );
            assert_eq!(
                e.java_instances.values[&id].construction,
                Construction::Complete
            );
            assert!(initialize(&mut e, INTENT, signature, id, &args).is_err());
        }
    }

    #[test]
    fn explicit_intent_uses_context_package_and_cached_class_name() {
        let (mut e, _, _, pkg, _, ctx) = application::context_fixture();
        let target = "android/content/BroadcastReceiver";
        let mirror = e.intern_class(target).unwrap();
        let name = class_queries::binary_name(&mut e, mirror).unwrap();
        let mut components = vec![];
        for owner in [INTENT, COMPONENT] {
            let id = instances::allocate(&mut e, owner, &format!("L{owner};")).unwrap();
            let args = [ctx, mirror].map(Register::Reference);
            initialize(&mut e, owner, CONTEXT_CLASS, id, &args).unwrap();
            assert!(initialize(&mut e, owner, CONTEXT_CLASS, id, &args).is_err());
            let component = if owner == INTENT {
                let fields = &e.java_instances.values[&id].fields;
                assert_eq!(
                    fields[&(INTENT.into(), "mContentUserHint".into(), "I".into())],
                    Value::Int(-2)
                );
                assert_eq!(read(&e, id, "mAction", STRING), 0);
                read(&e, id, "mComponent", "Landroid/content/ComponentName;")
            } else {
                id
            };
            assert_eq!(
                e.java_instances.values[&component].construction,
                Construction::Complete
            );
            assert_eq!(read(&e, component, "mPackage", STRING), pkg);
            assert_eq!(read(&e, component, "mClass", STRING), name);
            components.push(component);
        }
        assert_ne!(components[0], components[1]);
        assert_eq!(e.java_methods.classes[target].state, State::Uninitialized);
        let value = &e.java_methods.classes[COMPONENT].fields
            [&("CREATOR".into(), "Landroid/os/Parcelable$Creator;".into())];
        let Value::Reference(creator) = value else {
            panic!()
        };
        assert_eq!(
            e.java_instances.values[creator].class,
            "android/content/ComponentName$1"
        );
    }

    #[test]
    fn null_component_arguments_fail_the_receiver_and_keep_earlier_writes() {
        let (mut e, _, _, pkg, _, ctx) = application::context_fixture();
        let mirror = e.intern_class("android/app/Application").unwrap();
        for (owner, args) in [(COMPONENT, [ctx, 0]), (INTENT, [0, mirror])] {
            let id = instances::allocate(&mut e, owner, &format!("L{owner};")).unwrap();
            let Err(Error::UncaughtJavaException { object }) = initialize(
                &mut e,
                owner,
                CONTEXT_CLASS,
                id,
                &args.map(Register::Reference),
            ) else {
                panic!("expected null dereference")
            };
            assert_eq!(
                e.java_instances.values[&object].class,
                "java/lang/NullPointerException"
            );
            assert_eq!(
                e.java_instances.values[&id].construction,
                Construction::Failed
            );
            assert!(initialize(
                &mut e,
                owner,
                CONTEXT_CLASS,
                id,
                &[ctx, mirror].map(Register::Reference)
            )
            .is_err());
            if owner == COMPONENT {
                assert_eq!(read(&e, id, "mPackage", STRING), pkg);
                assert_eq!(read(&e, id, "mClass", STRING), 0);
            } else {
                assert_eq!(
                    read(&e, id, "mComponent", "Landroid/content/ComponentName;"),
                    0
                );
            }
        }
    }

    #[test]
    fn component_names_retain_exact_strings_without_relative_expansion() {
        let (mut e, _, _, pkg, _, context) = application::context_fixture();
        let name = e.new_string(".Init").unwrap();
        for (sig, source) in [(STRING_STRING, pkg), (CONTEXT_STRING, context)] {
            let id =
                instances::allocate(&mut e, COMPONENT, "Landroid/content/ComponentName;").unwrap();
            initialize(
                &mut e,
                COMPONENT,
                sig,
                id,
                &[source, name].map(Register::Reference),
            )
            .unwrap();
            assert_eq!(read(&e, id, "mPackage", STRING), pkg);
            assert_eq!(read(&e, id, "mClass", STRING), name);
            assert!(!matches(INTENT, sig));
        }
    }

    #[test]
    fn component_null_checks_follow_the_selected_overload() {
        let mut e = Engine::new().unwrap();
        let pkg = e.new_string("example").unwrap();
        for (sig, source, expected) in [
            (STRING_STRING, 0, "package name is null"),
            (STRING_STRING, pkg, "class name is null"),
            (CONTEXT_STRING, 0, "class name is null"),
        ] {
            let id =
                instances::allocate(&mut e, COMPONENT, "Landroid/content/ComponentName;").unwrap();
            let Err(Error::UncaughtJavaException { object }) = initialize(
                &mut e,
                COMPONENT,
                sig,
                id,
                &[Register::Reference(source), Register::Word(0)],
            ) else {
                panic!()
            };
            let throwable = &e.java_instances.values[&object];
            assert_eq!(throwable.class, "java/lang/NullPointerException");
            let Value::Reference(msg) = throwable.fields[&(
                "java/lang/Throwable".into(),
                "detailMessage".into(),
                STRING.into(),
            )] else {
                panic!()
            };
            assert_eq!(
                &*crate::strings::contents(&e, msg).unwrap(),
                expected.encode_utf16().collect::<Vec<_>>()
            );
            assert_eq!(
                e.java_instances.values[&id].construction,
                Construction::Failed
            );
            assert_eq!(read(&e, id, "mPackage", STRING), 0);
        }
    }
}
