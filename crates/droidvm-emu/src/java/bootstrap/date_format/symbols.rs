//! Read-only Android `DateFormatSymbols` subset. Each public getter returns a fresh array.
use super::{
    arrays, assign, construct_on, data, invalid, link, nonnull, reference, Engine, Error, Register,
    Returned, Value, OWNER, SYMBOLS, SYMBOL_ARRAY,
};
const FIELDS: [(&str, &str); 6] = [
    ("eras", "getEras"),
    ("months", "getMonths"),
    ("shortMonths", "getShortMonths"),
    ("weekdays", "getWeekdays"),
    ("shortWeekdays", "getShortWeekdays"),
    ("ampms", "getAmPmStrings"),
];

fn data(e: &Engine, locale: u64) -> Result<[&'static str; 6], Error> {
    let class = e
        .java_methods
        .classes
        .get("java/util/Locale")
        .ok_or_else(invalid)?;
    super::super::locale::NAMES
        .into_iter()
        .find(|n| {
            class
                .fields
                .get(&((*n).into(), "Ljava/util/Locale;".into()))
                == Some(&Value::Reference(locale))
        })
        .and_then(data::data)
        .ok_or_else(|| {
            Error::JavaDateEnvironmentUnavailable("unsupported date symbols locale".into())
        })
}
pub(super) fn localized(e: &Engine, id: u64) -> Result<[&'static str; 6], Error> {
    data(e, link(e, id, OWNER, "locale", "Ljava/util/Locale;")?)
}
pub(super) fn create(
    e: &mut Engine,
    receiver: Option<u64>,
    args: &[Register],
) -> Result<u64, Error> {
    let locale = match args {
        [] => e.java_format_locale()?,
        [l] => reference(l)?,
        _ => return Err(invalid()),
    };
    nonnull(e, locale)?;
    let data = data(e, locale)?;
    construct_on(e, &[SYMBOLS], receiver, |e, id, _| {
        assign(
            e,
            id,
            SYMBOLS,
            "locale",
            "Ljava/util/Locale;",
            Value::Reference(locale),
        )?;
        for ((field, _), row) in FIELDS.into_iter().zip(data) {
            let array = arrays::allocate(e, SYMBOLS, SYMBOL_ARRAY, row.split('|').count() as i32)?;
            for (i, v) in row.split('|').enumerate() {
                let text = e.new_string(v)?;
                arrays::put_reference(e, array, i as i32, text)?;
            }
            assign(e, id, SYMBOLS, field, SYMBOL_ARRAY, Value::Reference(array))?;
        }
        Ok(())
    })
}
pub(super) fn get(e: &mut Engine, id: u64, name: &str) -> Result<Returned, Error> {
    let (field, _) = FIELDS
        .into_iter()
        .find(|(_, n)| *n == name)
        .ok_or_else(invalid)?;
    let src = link(e, id, SYMBOLS, field, SYMBOL_ARRAY)?;
    let count = arrays::length(e, src)? as i32;
    let dest = arrays::allocate(e, SYMBOLS, SYMBOL_ARRAY, count)?;
    for i in 0..count {
        let text = arrays::get_reference(e, src, i)?;
        arrays::put_reference(e, dest, i, text)?;
    }
    Ok(Returned::Reference(dest))
}
