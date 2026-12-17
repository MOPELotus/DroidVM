//! Android 16 Color.java:984–986,1481–1508. The sRGB integer form
//! preserves all 32 input bits and leaves the low word clear.
use super::{
    class_value::{new_default, store},
    hash_map, value_of,
};
use crate::java::{classes, fields::Operand};
use crate::{Engine, Error};
use droidvm_apk::dex::Method;

const OWNER: &str = "android/graphics/Color";
const MAP: &str = "Ljava/util/HashMap;";
const COLORS: [(&str, u32); 23] = [
    ("black", 0xff00_0000),
    ("darkgray", 0xff44_4444),
    ("gray", 0xff88_8888),
    ("lightgray", 0xffcc_cccc),
    ("white", 0xffff_ffff),
    ("red", 0xffff_0000),
    ("green", 0xff00_ff00),
    ("blue", 0xff00_00ff),
    ("yellow", 0xffff_ff00),
    ("cyan", 0xff00_ffff),
    ("magenta", 0xffff_00ff),
    ("aqua", 0xff00_ffff),
    ("fuchsia", 0xffff_00ff),
    ("darkgrey", 0xff44_4444),
    ("grey", 0xff88_8888),
    ("lightgrey", 0xffcc_cccc),
    ("lime", 0xff00_ff00),
    ("maroon", 0xff80_0000),
    ("navy", 0xff00_0080),
    ("olive", 0xff80_8000),
    ("purple", 0xff80_0080),
    ("silver", 0xffc0_c0c0),
    ("teal", 0xff00_8080),
];

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let map = new_default(e, OWNER, MAP)?;
    store(e, OWNER, "sColorNameMap", MAP, Operand::Reference(map))?;
    classes::initialize_engine(e, "java/lang/Integer", e.current_tid)?;
    for (name, argb) in COLORS {
        let key = e.intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())?;
        let value = value_of(e, argb as i32)?;
        hash_map::access(e, map, key, Some(value))?;
    }
    Ok(())
}

pub(in crate::java) fn definition(owner: &str) -> Option<Method> {
    (owner == OWNER).then(|| Method {
        name: "pack".into(),
        descriptor: "(I)J".into(),
        access_flags: 9,
        code: None,
    })
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || name != "pack" || desc != "(I)J" {
        return Ok(false);
    }
    if !e.java_methods.classes.get(OWNER).is_some_and(|class| {
        class.source.is_none()
            && class.bootstrap_shape.is_some()
            && class.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
            })
    }) {
        return Err(Error::InvalidJavaMethod(
            "invalid Color.pack declaration".into(),
        ));
    }
    Ok(true)
}

pub(in crate::java) fn pack(e: &mut Engine, color: u32) -> Result<u64, Error> {
    classes::initialize_engine(e, OWNER, e.current_tid)?;
    Ok(u64::from(color) << 32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{boxed, values::Value};

    #[test]
    fn packing_initializes_the_named_color_map_once() {
        let mut e = Engine::new().unwrap();
        assert_eq!(pack(&mut e, 0xff00_0000).unwrap(), 0xff00_0000_0000_0000);
        let Value::Reference(map) =
            e.java_methods.classes[OWNER].fields[&("sColorNameMap".into(), MAP.into())]
        else {
            panic!()
        };
        assert_eq!(
            hash_map::integer(&e, map, "java/util/HashMap", "size").unwrap(),
            23
        );
        for (name, argb) in [
            ("black", 0xff00_0000u32),
            ("cyan", 0xff00_ffff),
            ("aqua", 0xff00_ffff),
            ("teal", 0xff00_8080),
        ] {
            let key = e.new_string(name).unwrap();
            let id = hash_map::access(&mut e, map, key, None).unwrap();
            assert_eq!(boxed::int_value(&mut e, id).unwrap(), argb as i32);
        }
        assert_eq!(pack(&mut e, 0x1234_5678).unwrap(), 0x1234_5678_0000_0000);
        assert_eq!(
            e.java_methods.classes[OWNER].fields[&("sColorNameMap".into(), MAP.into())],
            Value::Reference(map)
        );
    }
}
