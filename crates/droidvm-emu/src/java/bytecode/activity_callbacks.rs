//! Android 16 Application.java:58–59,70–216,300–304.
use super::{native_virtual, Frame, Register};
use crate::java::{
    array_list, assignability,
    fields::{self, Operand},
    linking::{virtual_method, Dispatch},
    monitor,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

const APP: &str = "android/app/Application";
const CALLBACK: &str = "android/app/Application$ActivityLifecycleCallbacks";
pub(super) const REGISTER: &str = "registerActivityLifecycleCallbacks";
pub(super) const SIGNATURE: &str = "(Landroid/app/Application$ActivityLifecycleCallbacks;)V";

pub(in crate::java) fn definitions(owner: &str) -> Vec<Method> {
    if owner == APP {
        return vec![Method {
            name: REGISTER.into(),
            descriptor: SIGNATURE.into(),
            access_flags: 1,
            code: None,
        }];
    }
    if owner != CALLBACK {
        return Vec::new();
    }
    let mut methods = Vec::new();
    for event in [
        "Created",
        "Started",
        "Resumed",
        "Paused",
        "Stopped",
        "SaveInstanceState",
        "Destroyed",
        "ConfigurationChanged",
    ] {
        let descriptor = if matches!(event, "Created" | "SaveInstanceState") {
            "(Landroid/app/Activity;Landroid/os/Bundle;)V"
        } else {
            "(Landroid/app/Activity;)V"
        };
        for phase in ["Pre", "", "Post"] {
            let configuration = event == "ConfigurationChanged";
            if configuration && !phase.is_empty() {
                continue;
            }
            methods.push(Method {
                name: format!("onActivity{phase}{event}"),
                descriptor: descriptor.into(),
                access_flags: if phase.is_empty() && !configuration {
                    0x401
                } else {
                    1
                },
                code: None,
            });
        }
    }
    methods
}

pub(super) fn register(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    receiver: u64,
    args: &[Register],
    dispatch: Dispatch,
) -> Result<Option<Frame<'static>>, Error> {
    if receiver == 0 {
        native_virtual::check_null_virtual(e, target)?;
    }
    let (owner, index) = virtual_method(e, caller, target, receiver, dispatch)?;
    if owner != APP {
        return native_virtual::resolved_frame(e, owner, index, args).map(Some);
    }
    let callback = match args {
        [_, Register::Word(0)] => 0,
        [_, Register::Reference(id)]
            if *id == 0 || assignability::reference(e, *id, &format!("L{CALLBACK};"))? =>
        {
            *id
        }
        _ => {
            return Err(Error::InvalidJavaMethod(
                "invalid activity lifecycle callback".into(),
            ))
        }
    };
    let field = MemberReference {
        owner: format!("L{APP};"),
        name: "mActivityLifecycleCallbacks".into(),
        descriptor: "Ljava/util/ArrayList;".into(),
    };
    let Operand::Reference(list) = fields::read_instance(e, APP, &field, 2, receiver)? else {
        return Err(Error::InvalidJavaField(field.name));
    };
    monitor::synchronized(e, list, |vm| array_list::append(vm, list, callback))?;
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registration_preserves_duplicates_and_checks_callback_type_before_mutation() {
        let (mut e, ..) = crate::java::application::context_fixture();
        let app =
            crate::java::bootstrap::new_default(&mut e, APP, "Landroid/app/Application;").unwrap();
        let target = MemberReference {
            owner: format!("L{APP};"),
            name: REGISTER.into(),
            descriptor: SIGNATURE.into(),
        };
        let field = MemberReference {
            owner: target.owner.clone(),
            name: "mActivityLifecycleCallbacks".into(),
            descriptor: "Ljava/util/ArrayList;".into(),
        };
        let Operand::Reference(list) = fields::read_instance(&mut e, APP, &field, 2, app).unwrap()
        else {
            panic!("expected callback list");
        };
        let invoke = |e: &mut Engine, callback| {
            register(
                e,
                APP,
                &target,
                app,
                &[Register::Reference(app), callback],
                Dispatch::Virtual,
            )
        };
        assert_eq!(array_list::contents(&e, list).unwrap(), [] as [u64; 0]);
        for arg in [Register::Word(0), Register::Reference(0)] {
            assert!(invoke(&mut e, arg).unwrap().is_none());
        }
        let bad = e.new_string("unrelated").unwrap();
        assert!(matches!(
            invoke(&mut e, Register::Reference(bad)),
            Err(Error::InvalidJavaMethod(_))
        ));
        assert_eq!(array_list::contents(&e, list).unwrap(), [0, 0]);
    }
}
