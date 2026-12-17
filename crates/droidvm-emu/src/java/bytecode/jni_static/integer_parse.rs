//! Android 16 Integer.parseInt(String[, int]) and NumberFormatException.java:63–68.
use crate::java::{
    boxed::integer_parse::parse,
    bytecode::Register::{self, Reference, Word},
    constructors::throwable::{self, Message},
};
use crate::{Engine, Error};

fn fail(e: &mut Engine, message: Message<'_>) -> Result<i32, Error> {
    let object = throwable::construct_native(e, throwable::NUMBER_FORMAT, message)?;
    Err(Error::UncaughtJavaException { object })
}

pub(super) fn invoke(e: &mut Engine, desc: &str, args: &[Register]) -> Result<i32, Error> {
    let (input, radix) = match (desc, args) {
        ("(Ljava/lang/String;)I", [input]) => (input, 10),
        ("(Ljava/lang/String;I)I", [input, Word(radix)]) => (input, *radix as i32),
        _ => return Err(super::invalid("unexpected Integer.parseInt arguments")),
    };
    let units = match input {
        Reference(0) | Word(0) => return fail(e, Message::Text("s == null")),
        Reference(id) => crate::strings::contents(e, *id)?,
        _ => return Err(super::invalid("expected a String for Integer.parseInt")),
    };
    if radix < 2 {
        return fail(
            e,
            Message::Text(&format!("radix {radix} less than Character.MIN_RADIX")),
        );
    }
    if radix > 36 {
        return fail(
            e,
            Message::Text(&format!("radix {radix} greater than Character.MAX_RADIX")),
        );
    }
    if let Some(value) = parse(&units, radix) {
        return Ok(value);
    }
    let mut message: Vec<_> = "For input string: \"".encode_utf16().collect();
    message.extend_from_slice(&units);
    message.push(u16::from(b'"'));
    if radix != 10 {
        message.extend(format!(" under radix {radix}").encode_utf16());
    }
    let id = e.new_utf16_string(&message)?;
    fail(e, Message::Reference(id))
}
