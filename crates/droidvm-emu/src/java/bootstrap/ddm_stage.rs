//! ByteOrder.java:39–65, ChunkHandler.java:44–49,141–149 and DdmSyncStageUpdater.java:36.
use super::class_value::store;
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    values::Value,
};
use crate::{Engine, Error};
const ORDER: &str = "java/nio/ByteOrder";
const ORDER_T: &str = "Ljava/nio/ByteOrder;";
const CHUNK: &str = "org/apache/harmony/dalvik/ddmc/ChunkHandler";
const STAGE: &str = "android/os/DdmSyncStageUpdater";
fn orders(e: &mut Engine) -> Result<(), Error> {
    for key in ["BIG_ENDIAN", "LITTLE_ENDIAN"] {
        let order = construct(e, &[ORDER], |e, id, c| {
            let name = e.intern_utf16_string(&key.encode_utf16().collect::<Vec<_>>())?;
            assign(
                e,
                id,
                c,
                "name",
                "Ljava/lang/String;",
                Value::Reference(name),
            )
        })?;
        store(e, ORDER, key, ORDER_T, Operand::Reference(order))?;
        if key == "LITTLE_ENDIAN" {
            store(e, ORDER, "NATIVE_ORDER", ORDER_T, Operand::Reference(order))?;
        }
    }
    Ok(())
}
pub(super) fn initialize(e: &mut Engine, owner: &str) -> Result<(), Error> {
    match owner {
        ORDER => orders(e),
        CHUNK => {
            classes::initialize_engine(e, ORDER, e.current_tid)?;
            let Value::Reference(big) =
                e.java_methods.classes[ORDER].fields[&("BIG_ENDIAN".into(), ORDER_T.into())]
            else {
                return Err(Error::InvalidJavaField("BIG_ENDIAN".into()));
            };
            store(e, owner, "CHUNK_ORDER", ORDER_T, Operand::Reference(big))?;
            store(
                e,
                owner,
                "CHUNK_FAIL",
                "I",
                Operand::Word(u32::from_be_bytes(*b"FAIL")),
            )
        }
        STAGE => {
            classes::initialize_engine(e, CHUNK, e.current_tid)?;
            store(
                e,
                owner,
                "CHUNK_STAGE",
                "I",
                Operand::Word(u32::from_be_bytes(*b"STAG")),
            )
        }
        _ => Err(Error::InvalidJavaMethod(owner.into())),
    }
}
#[test]
fn ddm_types_are_big_endian_on_little_endian_android() {
    let mut e = Engine::new().unwrap();
    classes::initialize_engine(&mut e, STAGE, 1).unwrap();
    let get = |class: &str, key: &str, ty: &str| {
        &e.java_methods.classes[class].fields[&(key.into(), ty.into())]
    };
    assert_eq!(get(STAGE, "CHUNK_STAGE", "I"), &Value::Int(0x5354_4147));
    assert_eq!(get(CHUNK, "CHUNK_FAIL", "I"), &Value::Int(0x4641_494c));
    assert_eq!(
        get(CHUNK, "CHUNK_ORDER", ORDER_T),
        get(ORDER, "BIG_ENDIAN", ORDER_T)
    );
    assert_eq!(
        get(ORDER, "NATIVE_ORDER", ORDER_T),
        get(ORDER, "LITTLE_ENDIAN", ORDER_T)
    );
    assert_ne!(
        get(CHUNK, "CHUNK_ORDER", ORDER_T),
        get(ORDER, "NATIVE_ORDER", ORDER_T)
    );
}
