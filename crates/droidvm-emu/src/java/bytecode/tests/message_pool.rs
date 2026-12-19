//! Interleave DEX calls and guest JNI slots against the same Android 16 pool.
use super::super::file_jni_tests::{call, method as lookup};
use super::*;
use crate::java::{bootstrap::message, values::Value};
use crate::{jni, Engine};

const CLASS: &str = "android/os/Message";
const TY: &str = "Landroid/os/Message;";

fn obtain(e: &mut Engine, opcode: u16) -> u64 {
    let source = bootstrap_method_source(TY, "obtain", TY, "L");
    let m = ordinary(message::EMPTY, 1, 0, &[opcode, 0, 0, 0x000c, 0x0011]);
    let Returned::Reference(id) =
        execute_static("Example", &m, Some(&source), &[], Some(e)).unwrap()
    else {
        panic!()
    };
    id
}

#[test]
fn message_pool_is_shared_between_dex_and_jni() {
    let mut e = Engine::new().unwrap();
    jni::start_main(&mut e).unwrap();
    let first = obtain(&mut e, 0x0071);
    assert_ne!(first, 0);
    assert!(e.java_methods.ids.is_empty());
    let class = e.intern_class(CLASS).unwrap();
    let recycle = lookup(&mut e, class, "recycle", "()V");
    call(&mut e, 61, &[first, recycle]);
    let [name, sig] = ["obtain", message::WITH_OBJECT].map(|s| {
        let s = format!("{s}\0");
        let ptr = e.alloc_data(s.len() as u64, 8).unwrap();
        e.write(ptr, s.as_bytes()).unwrap();
        ptr
    });
    let with_object = call(&mut e, 113, &[class, name, sig]);
    let obj = e.new_string("payload").unwrap();
    let handle = call(&mut e, 114, &[class, with_object, 0, (-7_i32) as u64, obj]);
    let msg = jni::resolve_reference(&e, handle).unwrap();
    assert_eq!(msg, first);
    let fields = &e.java_instances.values[&msg].fields;
    let what = (CLASS.into(), "what".into(), "I".into());
    let payload = (CLASS.into(), "obj".into(), "Ljava/lang/Object;".into());
    assert_eq!(fields[&what], Value::Int(-7));
    assert_eq!(fields[&payload], Value::Reference(obj));
    let source = bootstrap_method_source(TY, "recycle", "V", "V");
    let mut m = ordinary("(Landroid/os/Message;)V", 1, 1, &[0x0174, 0, 0, 0x000e]);
    m.code.as_mut().unwrap().outgoing = 1;
    execute_static(
        "Example",
        &m,
        Some(&source),
        &[Register::Reference(msg)],
        Some(&mut e),
    )
    .unwrap();
    assert_eq!(obtain(&mut e, 0x0077), msg);
    let fields = &e.java_instances.values[&msg].fields;
    assert_eq!(fields[&what], Value::Int(0));
    assert_eq!(fields[&payload], Value::Reference(0));
    call(&mut e, 61, &[handle, recycle]);
    call(&mut e, 61, &[handle, recycle]);
    let thrown = jni::pending(&e).unwrap();
    assert_eq!(
        e.java_instances.values[&thrown].class,
        "java/lang/IllegalStateException"
    );
}
