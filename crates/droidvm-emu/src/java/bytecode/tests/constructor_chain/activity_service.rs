use super::{install_boot_parent, new_child, CHILD, OBJECT};
use crate::java::{
    bootstrap::{binder, concurrent_map::tests::fixture},
    bytecode::{Register, Returned},
};
use crate::{Engine, Error, IpcCacheFlags};
use droidvm_apk::dex::MemberReference;

fn attach(e: &mut Engine, binder: u64, owner: u64, name: &str) {
    let target = MemberReference {
        owner: "Landroid/os/Binder;".into(),
        name: "attachInterface".into(),
        descriptor: "(Landroid/os/IInterface;Ljava/lang/String;)V".into(),
    };
    let descriptor = e.new_string(name).unwrap();
    assert!(matches!(
        binder::invoke(
            e,
            CHILD,
            &target,
            binder,
            &[owner, descriptor].map(Register::Reference),
            0x6e
        )
        .unwrap(),
        Some(Returned::Void)
    ));
}

#[test]
fn activity_service_requires_both_the_descriptor_and_the_owner_type() {
    for (interface, correct_type) in [
        ("Landroid/app/IApplicationThread;", false),
        ("Landroid/app/IActivityManager;", true),
    ] {
        let mut e = fixture();
        crate::jni::start_main(&mut e).unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        e.configure_application_uid(10_000).unwrap();
        e.configure_ipc_cache_flags(IpcCacheFlags {
            application_shared_memory_enabled: Some(true),
            pic_uses_shared_memory: Some(true),
            pic_isolate_cache_by_uid: Some(true),
            pic_isolated_cache_statistics: Some(true),
        })
        .unwrap();
        install_boot_parent(&mut e, OBJECT, "V", 0);
        std::sync::Arc::make_mut(&mut e.java_methods.classes.get_mut(CHILD).unwrap().definition)
            .interfaces
            .push(interface.into());
        let owner = new_child(&mut e).unwrap();
        let token = e.new_local_binder(0).unwrap();
        let key = e.new_string("activity").unwrap();
        e.init_binder_service_cache(&[(key, token)]).unwrap();
        attach(&mut e, token, owner, "android.app.IApplicationThread");
        assert!(
            matches!(e.activity_manager_service(),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("Stub.Proxy"))
        );
        attach(&mut e, token, owner, "android.app.IActivityManager");
        if correct_type {
            assert_eq!(e.activity_manager_service().unwrap(), owner);
            attach(&mut e, token, 0, "android.app.IActivityManager");
            assert_eq!(e.activity_manager_service().unwrap(), owner);
        } else {
            assert!(
                matches!(e.activity_manager_service(),Err(Error::JavaLinkingUnavailable(reason)) if reason.contains("Stub.Proxy"))
            );
        }
    }
}
