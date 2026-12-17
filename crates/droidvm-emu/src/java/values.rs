//! Runtime values never contain unresolved DEX String or Class constants.
use crate::{Engine, Error};
use droidvm_apk::dex::InitialValue;
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Value {
    Byte(i8),
    Short(i16),
    Char(u16),
    Int(i32),
    Long(i64),
    FloatBits(u32),
    DoubleBits(u64),
    Boolean(bool),
    Reference(u64),
}
impl Value {
    pub fn zero(descriptor: &str) -> Result<Self, Error> {
        Ok(match descriptor {
            "B" => Self::Byte(0),
            "S" => Self::Short(0),
            "C" => Self::Char(0),
            "I" => Self::Int(0),
            "J" => Self::Long(0),
            "F" => Self::FloatBits(0),
            "D" => Self::DoubleBits(0),
            "Z" => Self::Boolean(false),
            name if name.starts_with('[') || (name.starts_with('L') && name.ends_with(';')) => {
                Self::Reference(0)
            }
            _ => return Err(Error::InvalidJavaMethod("invalid field descriptor".into())),
        })
    }
    pub fn materialize(
        engine: &mut Engine,
        class: &str,
        seed: &InitialValue,
    ) -> Result<Self, Error> {
        Ok(match seed {
            InitialValue::Byte(v) => Self::Byte(*v),
            InitialValue::Short(v) => Self::Short(*v),
            InitialValue::Char(v) => Self::Char(*v),
            InitialValue::Int(v) => Self::Int(*v),
            InitialValue::Long(v) => Self::Long(*v),
            InitialValue::FloatBits(v) => Self::FloatBits(*v),
            InitialValue::DoubleBits(v) => Self::DoubleBits(*v),
            InitialValue::Boolean(v) => Self::Boolean(*v),
            InitialValue::Null => Self::Reference(0),
            InitialValue::String { utf16, .. } => {
                Self::Reference(engine.intern_utf16_string(utf16)?)
            }
            InitialValue::Type(descriptor) => {
                Self::Reference(super::types::resolve(engine, class, descriptor)?)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scalars_preserve_width_sign_and_floating_point_bits() {
        let mut engine = Engine::new().unwrap();
        for (seed, value) in [
            (InitialValue::Byte(-128), Value::Byte(-128)),
            (InitialValue::Short(-32768), Value::Short(-32768)),
            (InitialValue::Char(65535), Value::Char(65535)),
            (InitialValue::Int(i32::MIN), Value::Int(i32::MIN)),
            (InitialValue::Long(i64::MIN), Value::Long(i64::MIN)),
            (
                InitialValue::FloatBits(0x7fc0_1234),
                Value::FloatBits(0x7fc0_1234),
            ),
            (
                InitialValue::DoubleBits(0xfff0_0000_0000_0000),
                Value::DoubleBits(0xfff0_0000_0000_0000),
            ),
            (InitialValue::Boolean(true), Value::Boolean(true)),
            (InitialValue::Null, Value::Reference(0)),
        ] {
            assert_eq!(
                Value::materialize(&mut engine, "Child", &seed).unwrap(),
                value
            );
        }
        assert_eq!(Value::zero("F").unwrap(), Value::FloatBits(0));
        assert_eq!(Value::zero("D").unwrap(), Value::DoubleBits(0));
        assert!(Value::zero("V").is_err());
    }
}
