//! Android 16 Intent.java:7894,8058–8060 and ComponentName.java:41–43,
//! 132–135,386–395. The profile initializes the parcel creator for `ComponentName`.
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

pub(in crate::java::bytecode) fn matches(owner: &str, signature: &str) -> bool {
    matches!(owner, INTENT | COMPONENT)
        && signature == "(Landroid/content/Context;Ljava/lang/Class;)V"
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

pub(in crate::java::bytecode) fn initialize(
    e: &mut Engine,
    owner: &str,
    receiver: u64,
    args: &[Register; 2],
) -> Result<(), Error> {
    let reference = |value: &Register| match value {
        Register::Reference(id) => Ok(*id),
        Register::Word(0) => Ok(0),
        _ => Err(Error::InvalidJavaMethod(
            "expected constructor reference".into(),
        )),
    };
    let context = reference(&args[0])?;
    let mirror = reference(&args[1])?;
    let result = match owner {
        COMPONENT => component(e, Some(receiver), context, mirror),
        INTENT => construct_on(e, &[INTENT], Some(receiver), |e, id, _| {
            assign(e, id, INTENT, "mContentUserHint", "I", Value::Int(-2))?;
            let value = component(e, None, context, mirror)?;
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
    fn explicit_intent_uses_context_package_and_cached_class_name() {
        let (mut e, _, _, pkg, _, ctx) = application::context_fixture();
        let target = "android/content/BroadcastReceiver";
        let mirror = e.intern_class(target).unwrap();
        let name = class_queries::binary_name(&mut e, mirror).unwrap();
        let mut components = vec![];
        for owner in [INTENT, COMPONENT] {
            let id = instances::allocate(&mut e, owner, &format!("L{owner};")).unwrap();
            let args = [ctx, mirror].map(Register::Reference);
            initialize(&mut e, owner, id, &args).unwrap();
            assert!(initialize(&mut e, owner, id, &args).is_err());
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
            let Err(Error::UncaughtJavaException { object }) =
                initialize(&mut e, owner, id, &args.map(Register::Reference))
            else {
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
            assert!(
                initialize(&mut e, owner, id, &[ctx, mirror].map(Register::Reference)).is_err()
            );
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
}
