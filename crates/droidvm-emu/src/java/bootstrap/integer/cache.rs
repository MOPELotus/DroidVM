//! Android 16 Integer.java lines 1128–1199. Android removes the upper
//! bound property and CDS import. The class owns both array references.
use crate::java::{
    arrays, boxed,
    fields::{self, Operand},
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "java/lang/Integer$IntegerCache";
const ARRAY: &str = "[Ljava/lang/Integer;";
const LOW: i32 = -128;
const HIGH: i32 = 127;
const SIZE: i32 = HIGH - LOW + 1;

fn field(name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: format!("L{OWNER};"),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

fn invalid() -> Error {
    Error::InvalidJavaField("inconsistent IntegerCache fields".into())
}

pub(in crate::java::bootstrap) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    if name != OWNER || fields::read(e, OWNER, &field("low", "I"), 0)? != Operand::Word(LOW as u32)
    {
        return Err(invalid());
    }
    fields::write(
        e,
        OWNER,
        "<clinit>",
        &field("high", "I"),
        0,
        Operand::Word(HIGH as u32),
    )?;
    let archived = field("archivedCache", ARRAY);
    let Operand::Reference(mut array) = fields::read(e, OWNER, &archived, 2)? else {
        return Err(invalid());
    };
    if array == 0 || arrays::length(e, array)? < SIZE as usize {
        array = arrays::allocate(e, OWNER, ARRAY, SIZE)?;
        for value in LOW..=HIGH {
            let object = boxed::new_integer(e, value)?;
            arrays::put_reference(e, array, value - LOW, object)?;
        }
        fields::write(
            e,
            OWNER,
            "<clinit>",
            &archived,
            2,
            Operand::Reference(array),
        )?;
    }
    fields::write(
        e,
        OWNER,
        "<clinit>",
        &field("cache", ARRAY),
        2,
        Operand::Reference(array),
    )
}

pub(in crate::java) fn value_of(e: &mut Engine, value: i32) -> Result<u64, Error> {
    // low is a compile-time constant. Only reading high actively initializes
    // the nested class, so smaller inputs bypass the cache altogether.
    if value >= LOW {
        let Operand::Word(high) = fields::read(e, boxed::INTEGER, &field("high", "I"), 0)? else {
            return Err(invalid());
        };
        if value <= high as i32 {
            let Operand::Reference(array) =
                fields::read(e, boxed::INTEGER, &field("cache", ARRAY), 2)?
            else {
                return Err(invalid());
            };
            return arrays::get_reference(e, array, value.checked_sub(LOW).ok_or_else(invalid)?);
        }
    }
    boxed::new_integer(e, value)
}
