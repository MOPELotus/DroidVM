//! Android 16 AbsListView.java:828–871. Listener implementations belong to
//! their DEX receivers. Referencing the interface does not initialize the view.
use droidvm_apk::dex::Method;

const SCROLL: &str = "android/widget/AbsListView$OnScrollListener";

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> {
    let methods: &[(&str, &str)] = match owner {
        SCROLL => &[
            ("onScrollStateChanged", "(Landroid/widget/AbsListView;I)V"),
            ("onScroll", "(Landroid/widget/AbsListView;III)V"),
        ],
        _ => &[],
    };
    methods.iter().map(|&(name, descriptor)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags: 0x401,
        code: None,
    })
}

#[test]
fn scroll_listener_exposes_constants_without_creating_the_view() {
    use crate::java::{classes, values::Value};
    let mut e = crate::Engine::new().unwrap();
    classes::initialize_engine(&mut e, SCROLL, 1).unwrap();
    let c = &e.java_methods.classes[SCROLL];
    assert_eq!(c.definition.access_flags, 0x601);
    for (name, expected) in [
        ("SCROLL_STATE_IDLE", 0),
        ("SCROLL_STATE_TOUCH_SCROLL", 1),
        ("SCROLL_STATE_FLING", 2),
    ] {
        assert_eq!(c.fields[&(name.into(), "I".into())], Value::Int(expected));
    }
    let methods = &c.definition.methods;
    assert!(methods
        .iter()
        .any(|m| m.name == "onScrollStateChanged"
            && m.descriptor == "(Landroid/widget/AbsListView;I)V"));
    assert!(methods
        .iter()
        .any(|m| m.name == "onScroll" && m.descriptor == "(Landroid/widget/AbsListView;III)V"));
    assert!(!e
        .java_instances
        .values
        .values()
        .any(|v| v.class == "android/widget/AbsListView"));
}
