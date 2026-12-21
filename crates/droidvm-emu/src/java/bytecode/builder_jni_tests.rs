// JNI access to StringBuilder and the StringFactory path for String(StringBuilder).
use super::file_jni_tests::{argument, call, method, string};
use crate::{java::instances::Construction, jni, Engine};

struct Ids {
    builder: u64,
    string: u64,
    empty: u64,
    from_string: u64,
    append: u64,
    to_string: u64,
    copy: u64,
}

fn fixture() -> (Engine, Ids) {
    let mut e = Engine::new().unwrap();
    jni::install_jvm(&mut e).unwrap();
    let [builder, string] = ["java/lang/StringBuilder", "java/lang/String"].map(|name| {
        let mirror = e.intern_class(name).unwrap();
        call(&mut e, 21, &[mirror])
    });
    let ids = Ids {
        builder,
        string,
        empty: method(&mut e, builder, "<init>", "()V"),
        from_string: method(&mut e, builder, "<init>", "(Ljava/lang/String;)V"),
        append: method(
            &mut e,
            builder,
            "append",
            "(Ljava/lang/String;)Ljava/lang/StringBuilder;",
        ),
        to_string: method(&mut e, builder, "toString", "()Ljava/lang/String;"),
        copy: method(&mut e, string, "<init>", "(Ljava/lang/StringBuilder;)V"),
    };
    assert_ne!(ids.empty, ids.from_string);
    (e, ids)
}

#[test]
fn append_returns_the_receiver_and_both_string_snapshots_survive_further_appends() {
    let (mut e, ids) = fixture();
    for variant in 0..=2 {
        let new = 28 + variant;
        let invoke = 34 + variant;
        let raw = e.new_string("中\0🙂").unwrap();
        let text = call(&mut e, 25, &[raw]);
        let arg = argument(&mut e, variant, text);
        let empty = call(&mut e, new, &[ids.builder, ids.empty, 0]);
        let seeded = call(&mut e, new, &[ids.builder, ids.from_string, arg]);
        assert_eq!(jni::pending(&e), None);
        assert_eq!(call(&mut e, 24, &[empty, seeded]), 0);
        let initial = call(&mut e, invoke, &[empty, ids.to_string, 0]);
        assert_eq!(string(&mut e, initial), "");
        let returned = call(&mut e, invoke, &[empty, ids.append, arg]);
        assert_eq!(call(&mut e, 24, &[empty, returned]), 1);
        call(&mut e, 23, &[text]); // Neither builder needs the caller's local input handle.

        for builder in [empty, seeded] {
            let rendered = call(&mut e, invoke, &[builder, ids.to_string, 0]);
            let source = argument(&mut e, variant, builder);
            let copied = call(&mut e, new, &[ids.string, ids.copy, source]);
            assert_eq!(call(&mut e, 24, &[rendered, copied]), 0);

            let null = argument(&mut e, variant, 0);
            let updated = call(&mut e, invoke, &[builder, ids.append, null]);
            assert_eq!(call(&mut e, 24, &[builder, updated]), 1);
            let after = call(&mut e, invoke, &[updated, ids.to_string, 0]);
            assert_eq!(string(&mut e, after), "中\0🙂null");
            assert_eq!(string(&mut e, rendered), "中\0🙂");
            assert_eq!(string(&mut e, copied), "中\0🙂");
            assert_eq!(jni::pending(&e), None);
        }
    }
}

#[test]
fn chained_append_distinguishes_signed_ints_from_empty_and_null_strings() {
    let (mut e, ids) = fixture();
    let append_int = method(
        &mut e,
        ids.builder,
        "append",
        "(I)Ljava/lang/StringBuilder;",
    );
    assert_ne!(append_int, ids.append);
    let raw = e.new_string("").unwrap();
    let empty = call(&mut e, 25, &[raw]);
    // Only the low 32 bits of a jint argument carry its signed value.
    let minimum = 0xfeed_face_0000_0000 | u64::from(i32::MIN as u32);
    for variant in 0..=2 {
        let invoke = 34 + variant;
        let builder = call(&mut e, 28 + variant, &[ids.builder, ids.empty, 0]);
        let mut receiver = builder;
        for (id, value, expected) in [
            (ids.append, empty, ""),
            (append_int, 0, "0"),
            (ids.append, 0, "0null"),
            (append_int, minimum, "0null-2147483648"),
        ] {
            let arg = argument(&mut e, variant, value);
            receiver = call(&mut e, invoke, &[receiver, id, arg]);
            assert_eq!(jni::pending(&e), None);
            assert_eq!(call(&mut e, 24, &[builder, receiver]), 1);
            let snapshot = call(&mut e, invoke, &[receiver, ids.to_string, 0]);
            assert_eq!(string(&mut e, snapshot), expected);
        }
    }
}

fn clear_npe(e: &mut Engine) {
    assert_eq!(call(e, 228, &[]), 1);
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/NullPointerException")
    );
    call(e, 17, &[]);
    assert_eq!(jni::pending(e), None);
}

#[test]
fn constructor_null_inputs_raise_instead_of_appending_the_word_null() {
    let (mut e, ids) = fixture();
    for variant in 0..=2 {
        let null = argument(&mut e, variant, 0);
        for (class, init) in [(ids.builder, ids.from_string), (ids.string, ids.copy)] {
            assert_eq!(call(&mut e, 28 + variant, &[class, init, null]), 0);
            clear_npe(&mut e);
        }

        // AllocObject leaves an observable receiver even if its constructor throws.
        let allocated = call(&mut e, 27, &[ids.builder]);
        let object = jni::resolve_reference(&e, allocated).unwrap();
        call(
            &mut e,
            91 + variant,
            &[allocated, ids.builder, ids.from_string, null],
        );
        clear_npe(&mut e);
        assert_eq!(jni::resolve_reference(&e, allocated).unwrap(), object);
        assert_eq!(
            e.java_instances.values[&object].construction,
            Construction::Failed
        );
    }
}

#[test]
fn nonvirtual_string_constructor_initializes_the_allocated_builder_in_place() {
    let (mut e, ids) = fixture();
    let raw = e.new_string("prefix").unwrap();
    let text = call(&mut e, 21, &[raw]);
    for variant in 0..=2 {
        let allocated = call(&mut e, 27, &[ids.builder]);
        let object = jni::resolve_reference(&e, allocated).unwrap();
        let input = argument(&mut e, variant, text);
        call(
            &mut e,
            91 + variant,
            &[allocated, ids.builder, ids.from_string, input],
        );
        assert_eq!(jni::pending(&e), None);
        assert_eq!(jni::resolve_reference(&e, allocated).unwrap(), object);
        assert_eq!(
            e.java_instances.values[&object].construction,
            Construction::Complete
        );
        let rendered = call(&mut e, 34 + variant, &[allocated, ids.to_string, 0]);
        assert_eq!(string(&mut e, rendered), "prefix");
        assert_eq!(call(&mut e, 24, &[rendered, text]), 0);
    }
}

#[test]
fn boolean_append_preserves_receiver_and_coder_across_growth() {
    let (mut e, ids) = fixture();
    let append = method(
        &mut e,
        ids.builder,
        "append",
        "(Z)Ljava/lang/StringBuilder;",
    );
    for variant in 0..=2 {
        for prefix in ["", "中"] {
            let raw = e.new_string(prefix).unwrap();
            let initial = call(&mut e, 25, &[raw]);
            let arg = argument(&mut e, variant, initial);
            let builder = call(&mut e, 28 + variant, &[ids.builder, ids.from_string, arg]);
            let mut expected = prefix.to_owned();
            for flag in [false, true, true, false, true] {
                let arg = argument(&mut e, variant, u64::from(flag));
                let updated = call(&mut e, 34 + variant, &[builder, append, arg]);
                assert_eq!(call(&mut e, 24, &[builder, updated]), 1);
                expected.push_str(if flag { "true" } else { "false" });
                let output = call(&mut e, 34 + variant, &[builder, ids.to_string, 0]);
                assert_eq!(string(&mut e, output), expected);
            }
        }
    }
}

#[test]
fn append_long_uses_both_words_for_all_jni_call_forms() {
    let (mut e, ids) = fixture();
    let append = method(
        &mut e,
        ids.builder,
        "append",
        "(J)Ljava/lang/StringBuilder;",
    );
    for variant in 0..=2 {
        let invoke = 34 + variant;
        let builder = call(&mut e, 28 + variant, &[ids.builder, ids.empty, 0]);
        let mut expected = String::new();
        for n in [i64::MIN, 0, 0x1_0000_0001, -1, i64::MAX] {
            let arg = argument(&mut e, variant, n as u64);
            let receiver = call(&mut e, invoke, &[builder, append, arg]);
            assert_eq!(jni::pending(&e), None);
            assert_eq!(call(&mut e, 24, &[builder, receiver]), 1);
            let text = call(&mut e, invoke, &[builder, ids.to_string, 0]);
            expected.push_str(&n.to_string());
            assert_eq!(string(&mut e, text), expected);
        }
    }
}

#[test]
fn search_delete_and_insert_use_utf16_indices_and_return_the_receiver() {
    let (mut e, ids) = fixture();
    let last = method(&mut e, ids.builder, "lastIndexOf", "(Ljava/lang/String;)I");
    let delete = method(
        &mut e,
        ids.builder,
        "deleteCharAt",
        "(I)Ljava/lang/StringBuilder;",
    );
    let insert = method(
        &mut e,
        ids.builder,
        "insert",
        "(ILjava/lang/String;)Ljava/lang/StringBuilder;",
    );
    let text = e.new_string("a.🙂.b").unwrap();
    let dot = e.new_string(".").unwrap();
    let value = e.new_string("中").unwrap();
    let builder = call(&mut e, 28, &[ids.builder, ids.from_string, text]);
    assert_eq!(call(&mut e, 49, &[builder, last, dot]), 4);
    let removed = call(&mut e, 34, &[builder, delete, 4]);
    assert_eq!(call(&mut e, 24, &[removed, builder]), 1);
    let inserted = call(&mut e, 34, &[builder, insert, 4, value]);
    assert_eq!(call(&mut e, 24, &[inserted, builder]), 1);
    let result = call(&mut e, 34, &[builder, ids.to_string]);
    assert_eq!(string(&mut e, result), "a.🙂中b");
    assert_eq!(jni::pending(&e), None);
}
