use droidvm_emu::{jni, Engine, Error};

#[test]
fn names_and_table_length_match_pinned_android_header() {
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("fixtures/android16-jni.json")).unwrap();
    let slots = fixture["slots"].as_array().unwrap();
    assert_eq!(jni::JNI_SLOTS as usize, slots.len());
    for (slot, name) in slots.iter().enumerate().skip(4) {
        assert_eq!(
            jni::name(slot as u32),
            name.as_str().unwrap(),
            "slot {slot}"
        );
    }
    assert_eq!(slots[199], "GetBooleanArrayRegion");
    assert_eq!(slots[215], "RegisterNatives");
    assert_eq!(jni::REGISTER_NATIVES, 215);
    assert_eq!(jni::JVM_DESTROY, 3);
    assert_eq!(jni::JVM_GET_ENV, 6);
}

#[test]
fn array_region_slot_cannot_dispatch_native_registration() {
    let mut engine = Engine::new().unwrap();
    assert!(matches!(
        jni::call(&mut engine, 199),
        Err(Error::JniContext(ref reason)) if reason.contains("invalid primitive array")
    ));
    assert_eq!(engine.registry.0, Vec::new());
}
