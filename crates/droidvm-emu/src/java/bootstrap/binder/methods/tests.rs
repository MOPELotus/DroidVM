use super::*;
use crate::java::application;

fn call(
    e: &mut Engine,
    receiver: u64,
    name: &str,
    args: &[Register],
    interface: bool,
) -> Result<Returned, Error> {
    let owner = if interface { INTERFACE } else { OWNER };
    let descriptor = definitions(owner)
        .find(|m| m.name == name)
        .unwrap()
        .descriptor;
    let target = MemberReference {
        owner: format!("L{owner};"),
        name: name.into(),
        descriptor,
    };
    invoke(
        e,
        OWNER,
        &target,
        receiver,
        args,
        if interface { 0x78 } else { 0x74 },
    )?
    .ok_or_else(invalid)
}

#[test]
fn service_cache_keeps_the_application_threads_attached_local_interface() {
    let (mut e, thread, ..) = application::context_fixture();
    let Value::Reference(binder) = e.java_instances.values[&thread].fields[&(
        "android/app/ActivityThread".into(),
        "mAppThread".into(),
        "Landroid/app/ActivityThread$ApplicationThread;".into(),
    )] else {
        panic!()
    };
    let key = e.new_string("test.application_thread").unwrap();
    e.init_binder_service_cache(&[(key, binder)]).unwrap();
    let cached = e.service_manager_get_service(key).unwrap();
    let query = e.new_string("android.app.IApplicationThread").unwrap();
    let other = e.new_string("android.app.IActivityManager").unwrap();
    for interface in [true, false] {
        let Returned::Reference(descriptor) =
            call(&mut e, cached, "getInterfaceDescriptor", &[], interface).unwrap()
        else {
            panic!()
        };
        assert_ne!(descriptor, query);
        assert_eq!(
            strings::contents(&e, descriptor).unwrap(),
            strings::contents(&e, query).unwrap()
        );
        for (name, expected) in [(query, binder), (other, 0), (0, 0)] {
            let value = call(
                &mut e,
                cached,
                "queryLocalInterface",
                &[Register::Reference(name)],
                interface,
            )
            .unwrap();
            assert!(matches!(value,Returned::Reference(id) if id==expected));
        }
        for name in ["isBinderAlive", "pingBinder"] {
            assert!(matches!(
                call(&mut e, cached, name, &[], interface).unwrap(),
                Returned::Word(1)
            ));
        }
    }
}

#[test]
fn local_token_needs_an_attached_owner_and_a_live_holder() {
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    crate::jni::start_main(&mut e).unwrap();
    let name = e.new_string("test").unwrap();
    let token = e.new_local_binder(name).unwrap();
    let descriptor = Register::Reference(name);
    assert!(matches!(
        call(&mut e, token, "queryLocalInterface", &[descriptor], true).unwrap(),
        Returned::Reference(0)
    ));
    assert!(call(
        &mut e,
        token,
        "attachInterface",
        &[Register::Reference(token), Register::Word(0)],
        false
    )
    .is_err());
    assert!(
        matches!(call(&mut e,token,"getInterfaceDescriptor",&[],true).unwrap(),Returned::Reference(id) if id==name)
    );
    call(
        &mut e,
        token,
        "attachInterface",
        &[Register::Word(0), Register::Word(0)],
        false,
    )
    .unwrap();
    assert!(matches!(
        call(&mut e, token, "getInterfaceDescriptor", &[], false).unwrap(),
        Returned::Reference(0)
    ));
    let Value::Long(handle) =
        e.java_instances.values[&token].fields[&(OWNER.into(), "mObject".into(), "J".into())]
    else {
        panic!()
    };
    e.release_local_binder_holder(token, handle as u64).unwrap();
    assert!(matches!(
        call(&mut e, token, "isBinderAlive", &[], true),
        Err(Error::InvalidJavaObject(_))
    ));
    assert!(matches!(
        call(&mut e, 0, "pingBinder", &[], true),
        Err(Error::UncaughtJavaException { .. })
    ));
}
