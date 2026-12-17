use super::{append, append_object, buffer, to_string, OWNER};
use crate::{
    java::{arrays, constructors, file, instances},
    strings, Engine,
};
use droidvm_apk::dex::MemberReference;

fn construct(e: &mut Engine, class: &str) -> u64 {
    let ctor = MemberReference {
        owner: format!("L{class};"),
        name: "<init>".into(),
        descriptor: "()V".into(),
    };
    let id = instances::allocate(e, class, &ctor.owner).unwrap();
    assert!(constructors::invoke(e, &ctor, id).unwrap());
    id
}

fn assert_text(e: &mut Engine, id: u64, expected: &str) {
    let string = to_string(e, id).unwrap();
    let units = strings::contents(e, string).unwrap();
    assert!(units.iter().copied().eq(expected.encode_utf16()));
}

#[test]
fn null_and_string_append_the_literal_and_original_utf16_contents() {
    let mut e = Engine::new().unwrap();
    let id = construct(&mut e, OWNER);
    assert_eq!(append_object(&mut e, id, 0).unwrap(), id);
    assert_text(&mut e, id, "null");
    let text = e.new_string("中\0🙂").unwrap();
    assert_eq!(append_object(&mut e, id, text).unwrap(), id);
    assert_text(&mut e, id, "null中\0🙂");
}

#[test]
fn file_appends_the_normalized_relative_path() {
    let mut e = Engine::new().unwrap();
    e.configure_java_file_properties("/guest", None, None, None)
        .unwrap();
    let id = construct(&mut e, OWNER);
    let file = instances::allocate(&mut e, "java/io/File", "Ljava/io/File;").unwrap();
    let path = e.new_string("缓存//./data///").unwrap();
    file::initialize(&mut e, file, path).unwrap();
    assert_eq!(append_object(&mut e, id, file).unwrap(), id);
    assert_text(&mut e, id, "缓存/./data");
}

#[test]
fn builder_arguments_are_snapshots_even_when_appending_self_across_growth() {
    let mut e = Engine::new().unwrap();
    let id = construct(&mut e, OWNER);
    let other = construct(&mut e, OWNER);
    let prefix = e.new_string("seed:").unwrap();
    let suffix = e.new_string("多字节🙂").unwrap();
    append(&mut e, id, prefix).unwrap();
    append(&mut e, other, suffix).unwrap();
    assert_eq!(append_object(&mut e, id, other).unwrap(), id);
    assert_text(&mut e, other, "多字节🙂");
    append(&mut e, other, prefix).unwrap();
    assert_text(&mut e, id, "seed:多字节🙂");
    assert_eq!(append_object(&mut e, id, id).unwrap(), id);
    assert_text(&mut e, id, "seed:多字节🙂seed:多字节🙂");
}

#[test]
fn unsupported_object_leaves_builder_fields_and_backing_bytes_intact() {
    let mut e = Engine::new().unwrap();
    let id = construct(&mut e, OWNER);
    let unsupported = construct(&mut e, "java/lang/Object");
    let initial = e.new_string("unchanged").unwrap();
    append(&mut e, id, initial).unwrap();
    let before = e.java_instances.values[&id].fields.clone();
    let array = buffer(&e, id).unwrap().array;
    let bytes = arrays::primitive_bytes(&e, array).unwrap().to_vec();
    assert!(append_object(&mut e, id, unsupported).is_err());
    assert_eq!(e.java_instances.values[&id].fields, before);
    assert_eq!(arrays::primitive_bytes(&e, array).unwrap(), bytes);
    assert_text(&mut e, id, "unchanged");
}

#[test]
fn default_enum_format_requires_an_inherited_method() {
    let mut e = Engine::new().unwrap();
    let builder = construct(&mut e, OWNER);
    let owner = "java/io/File$PathStatus";
    crate::java::classes::initialize_engine(&mut e, owner, 1).unwrap();
    let crate::java::values::Value::Reference(value) = e.java_methods.classes[owner].fields
        [&("CHECKED".into(), "Ljava/io/File$PathStatus;".into())]
    else {
        panic!()
    };
    append_object(&mut e, builder, value).unwrap();
    assert_text(&mut e, builder, "CHECKED");
    let class = e.java_methods.classes.get_mut(owner).unwrap();
    std::sync::Arc::get_mut(&mut class.definition)
        .unwrap()
        .methods
        .push(droidvm_apk::dex::Method {
            name: "toString".into(),
            descriptor: "()Ljava/lang/String;".into(),
            access_flags: 1,
            code: None,
        });
    assert!(append_object(&mut e, builder, value).is_err());
    assert_text(&mut e, builder, "CHECKED");
}
