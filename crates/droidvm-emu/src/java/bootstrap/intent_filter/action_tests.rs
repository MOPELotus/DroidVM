use super::*;
use crate::java::{
    arrays,
    bytecode::{Register, Returned},
};
use crate::{jni, RegisterARM64};

fn empty(e: &mut Engine) -> u64 {
    super::super::new_default(e, OWNER, "Landroid/content/IntentFilter;").unwrap()
}
fn reference(e: &Engine, id: u64, name: &str, ty: &str) -> u64 {
    let obj = &e.java_instances.values[&id];
    let Value::Reference(value) = obj.fields[&(obj.class.clone(), name.into(), ty.into())] else {
        panic!()
    };
    value
}
fn backing(e: &Engine, id: u64) -> (u64, u64) {
    let set = reference(e, id, "mActions", SET);
    (
        reference(e, set, "mHashes", "[I"),
        reference(e, set, "mArray", "[Ljava/lang/Object;"),
    )
}

fn add(e: &mut Engine, id: u64, text: &str) {
    let action = e.new_string(text).unwrap();
    assert!(matches!(
        invoke(e, id, "addAction", &[Register::Reference(action)]).unwrap(),
        Returned::Void
    ));
}

#[test]
fn collisions_interning_and_duplicates_use_java_string_equality() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let id = empty(&mut e);
    let canonical = e.intern_utf16_string(&[66, 66]).unwrap();
    for action in ["BB", "Aa", "BB", "ZZZZZZ", "A"] {
        add(&mut e, id, action);
    }
    let (hashes, values) = backing(&e, id);
    let sorted = (0..4)
        .map(|i| {
            i32::from_le_bytes(
                arrays::element(&e, hashes, i)
                    .unwrap()
                    .1
                    .try_into()
                    .unwrap(),
            )
        })
        .collect::<Vec<_>>();
    assert!(sorted.windows(2).all(|p| p[0] <= p[1]));
    let i = sorted.iter().position(|&h| h == 2112).unwrap() as i32;
    assert_eq!(arrays::get_reference(&e, values, i).unwrap(), canonical);
    assert_eq!(sorted[i as usize + 1], 2112);
    assert!(matches!(
        invoke(&mut e, id, "countActions", &[]),
        Ok(Returned::Word(4))
    ));
    for name in ["matchAction", "hasAction"] {
        let action = e.new_string("Aa").unwrap();
        assert!(matches!(
            invoke(&mut e, id, name, &[Register::Reference(action)]),
            Ok(Returned::Word(1))
        ));
        assert!(matches!(
            invoke(&mut e, id, name, &[Register::Word(0)]),
            Ok(Returned::Word(0))
        ));
    }
}

#[test]
fn growth_reuses_the_four_and_eight_slot_caches_under_their_locks() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let id = empty(&mut e);
    let mut recycled = Vec::new();
    for i in 0..13 {
        add(&mut e, id, &i.to_string());
        if i == 0 || i == 4 {
            recycled.push(backing(&e, id));
        }
    }
    assert_eq!(arrays::length(&e, backing(&e, id).0).unwrap(), 18);
    let other = empty(&mut e);
    for i in 0..5 {
        add(&mut e, other, &i.to_string());
        if i == 0 || i == 4 {
            assert_eq!(backing(&e, other), recycled[i / 4]);
        }
    }
    assert!(matches!(
        invoke(&mut e, id, "countActions", &[]),
        Ok(Returned::Word(13))
    ));
    assert!(matches!(
        invoke(&mut e, other, "countActions", &[]),
        Ok(Returned::Word(5))
    ));
}

#[test]
fn jni_add_action_throws_for_null_and_leaves_the_set_empty() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let class = e.intern_class(OWNER).unwrap();
    let id = empty(&mut e);
    let text = b"addAction\0(Ljava/lang/String;)V\0";
    let ptr = e.alloc_data(text.len() as u64, 8).unwrap();
    e.write(ptr, text).unwrap();
    e.uc.reg_write(RegisterARM64::X1, class).unwrap();
    e.uc.reg_write(RegisterARM64::X2, ptr).unwrap();
    e.uc.reg_write(RegisterARM64::X3, ptr + b"addAction\0".len() as u64)
        .unwrap();
    jni::call(&mut e, 33).unwrap();
    let method = e.reg(0).unwrap();
    assert_ne!(method, 0);
    e.uc.reg_write(RegisterARM64::X1, id).unwrap();
    e.uc.reg_write(RegisterARM64::X2, method).unwrap();
    e.uc.reg_write(RegisterARM64::X3, 0).unwrap();
    jni::call(&mut e, 61).unwrap();
    assert_eq!(
        e.java_instances.values[&jni::pending(&e).unwrap()].class,
        "java/lang/NullPointerException"
    );
    jni::call(&mut e, 17).unwrap();
    assert!(matches!(
        invoke(&mut e, id, "countActions", &[]),
        Ok(Returned::Word(0))
    ));
}

#[test]
fn snapshots_preserve_order_surrogates_and_the_action_set_at_copy_time() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let filter = empty(&mut e);
    assert_eq!(e.intent_filter_actions(filter).unwrap().len(), 0);
    for text in ["BB", "Aa", "A", "BB"] {
        add(&mut e, filter, text);
    }
    let original = e.intent_filter_actions(filter).unwrap();
    let action = e.intern_utf16_string(&[0xd800]).unwrap();
    invoke(&mut e, filter, "addAction", &[Register::Reference(action)]).unwrap();
    let updated = e.intent_filter_actions(filter).unwrap();
    assert_eq!(original.len(), 3);
    assert_eq!(&updated[..3], original);
    assert_eq!(&*original[0], &[65]);
    assert_eq!(&*original[1], &[66, 66]);
    assert_eq!(&*original[2], &[65, 97]);
    assert_eq!(&*updated[3], &[0xd800]);
    assert!(e.intent_filter_actions(action).is_err());
    let (_, values) = backing(&e, filter);
    arrays::put_reference(&mut e, values, 0, 0).unwrap();
    assert!(e.intent_filter_actions(filter).is_err());
}
