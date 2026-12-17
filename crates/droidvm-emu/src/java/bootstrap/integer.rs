//! Android 16 libcore `Integer.java`. The nested `IntegerCache` is not
//! initialized until its own first active use.
use super::super::{arrays, fields, types};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

pub(super) mod cache;

const OWNER: &str = "java/lang/Integer";

fn store(e: &mut Engine, name: &str, descriptor: &str, object: u64) -> Result<(), Error> {
    fields::write(
        e,
        OWNER,
        "<clinit>",
        &MemberReference {
            owner: format!("L{OWNER};"),
            name: name.into(),
            descriptor: descriptor.into(),
        },
        2,
        fields::Operand::Reference(object),
    )
}

pub(super) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    if name != OWNER {
        return Err(Error::InvalidJavaMethod(
            "invalid Integer initializer owner".into(),
        ));
    }
    let primitive = types::resolve(e, OWNER, "I")?;
    store(e, "TYPE", "Ljava/lang/Class;", primitive)?;

    let digits = (*b"0123456789abcdefghijklmnopqrstuvwxyz").map(u16::from);
    let chars = arrays::from_chars(e, OWNER, &digits)?;
    store(e, "digits", "[C", chars)?;

    for field in ["SMALL_NEG_VALUES", "SMALL_NONNEG_VALUES"] {
        super::shapes::set_array(e, OWNER, field, "[Ljava/lang/String;", 100)?;
    }
    for (field, divisor) in [("DigitTens", 10), ("DigitOnes", 1)] {
        let table = arrays::allocate(e, OWNER, "[B", 100)?;
        for i in 0u8..100 {
            let byte = b'0' + (i / divisor) % 10;
            arrays::put_element(e, table, i32::from(i), "[B", &[byte])?;
        }
        store(e, field, "[B", table)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
