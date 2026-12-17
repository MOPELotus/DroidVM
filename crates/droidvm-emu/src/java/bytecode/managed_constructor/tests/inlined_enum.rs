use super::*;
use crate::java::{
    bytecode::tests::{frame, method},
    values::Value,
};

const ENUM: &str = "java/lang/Enum";
const OWNER: &str = "test/Choice";

fn caller_source() -> Source {
    let mut dex = crate::java::tests::minimal_dex();
    dex.truncate(180);
    dex[56..].fill(0);
    for (slot, value) in dex[56..96].chunks_exact_mut(4).zip([
        6_u32, 112, // strings
        4, 136, // types
        1, 152, // prototypes
        0, 0, // fields
        1, 164, // methods
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    for (index, text) in [
        "<init>",
        "I",
        "Ljava/lang/Enum;",
        "Ljava/lang/String;",
        "V",
        "VLI",
    ]
    .into_iter()
    .enumerate()
    {
        let offset = dex.len() as u32;
        dex[112 + index * 4..116 + index * 4].copy_from_slice(&offset.to_le_bytes());
        dex.push(text.len() as u8);
        dex.extend_from_slice(text.as_bytes());
        dex.push(0);
    }
    // External method@0 is Enum.<init>(String,int).
    for (slot, value) in dex[136..180].chunks_exact_mut(4).zip([
        1_u32, 2, 3, 4, // type names
        5, 3, 172, // shorty, return and parameter list
        1, 0, // Enum, proto 0, name 0
        2, 2, // two parameters of types 2 and 0
    ]) {
        slot.copy_from_slice(&value.to_le_bytes());
    }
    let len = dex.len() as u32;
    dex[32..36].copy_from_slice(&len.to_le_bytes());
    Source::from_bytes("enum.dex".into(), dex).unwrap()
}

fn setup_enum() -> (Engine, u64) {
    let mut e = Engine::new().unwrap();
    crate::jni::start_main(&mut e).unwrap();
    install(&mut e, OWNER, ENUM, None);
    let id = instances::allocate(&mut e, OWNER, "Ltest/Choice;").unwrap();
    (e, id)
}

#[test]
fn both_encodings_complete_the_allocated_subclass_once() {
    for (opcode, registers) in [(0x3070, 0x0210), (0x0376, 0)] {
        let (mut e, id) = setup_enum();
        let name = e.new_string("READY").unwrap();
        let mut m = method(3, &[opcode, 0, registers, 0x000e]);
        m.code.as_mut().unwrap().outgoing = 3;
        let mut f = frame(&m);
        f.class = Cow::Borrowed(OWNER);
        f.source = Some(SourceRef::Loaded(Arc::new(caller_source())));
        f.registers[0] = Register::Reference(id);
        f.registers[1] = Register::Reference(name);
        f.registers[2] = Register::Word(u32::MAX);
        f.run_with_engine(Some(&mut e)).unwrap();
        let v = &e.java_instances.values[&id];
        assert_eq!(v.construction, Construction::Complete);
        assert_eq!(v.class, OWNER);
        assert!(v.constructed_owners.contains(ENUM));
        assert!(v.constructed_owners.contains("java/lang/Object"));
        assert_eq!(
            v.fields[&(ENUM.into(), "name".into(), "Ljava/lang/String;".into())],
            Value::Reference(name)
        );
        assert_eq!(
            v.fields[&(ENUM.into(), "ordinal".into(), "I".into())],
            Value::Int(-1)
        );
        f.pc = 0;
        assert!(f.run_with_engine(Some(&mut e)).is_err());
        assert_eq!(
            e.java_instances.values[&id].construction,
            Construction::Complete
        );
    }
}

#[test]
fn protected_constructor_requires_a_related_caller_and_string_or_null() {
    let (mut e, id) = setup_enum();
    install(&mut e, "test/Other", "java/lang/Object", None);
    let m = method(1, &[0x000e]);
    let mut f = frame(&m);
    let target = MemberReference {
        owner: "Ljava/lang/Enum;".into(),
        name: "<init>".into(),
        descriptor: "(Ljava/lang/String;I)V".into(),
    };
    let mut args = [
        Register::Reference(id),
        Register::Word(0),
        Register::Word(0),
    ];
    f.class = Cow::Borrowed("test/Other");
    assert!(prepare(&mut e, Some(&f), &target, &args).is_err());
    f.class = Cow::Borrowed(OWNER);
    args[1] = Register::Reference(id);
    assert!(prepare(&mut e, Some(&f), &target, &args).is_err());
    assert_eq!(
        e.java_instances.values[&id].construction,
        Construction::Allocated
    );
    args[1] = Register::Word(0);
    let other = instances::allocate(&mut e, OWNER, "Ltest/Other;").unwrap();
    args[0] = Register::Reference(other);
    assert!(prepare(&mut e, Some(&f), &target, &args).is_err());
    assert_eq!(
        e.java_instances.values[&other].construction,
        Construction::Allocated
    );
    args[0] = Register::Reference(id);
    install(&mut e, "test/Sibling", ENUM, None);
    f.class = Cow::Borrowed("test/Sibling");
    assert!(prepare(&mut e, Some(&f), &target, &args).unwrap().is_none());
    assert_eq!(
        e.java_instances.values[&id].fields
            [&(ENUM.into(), "name".into(), "Ljava/lang/String;".into())],
        Value::Reference(0)
    );
}
