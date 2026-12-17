//! Android 16 DateTimeFormatter.java:590–592,742–1314,1421–1434.
//! DateTimeFormatterBuilder.java:2306–2336,2403–2415. The composite
//! printer/parser keeps immutable instructions in the owning guest VM.
//! Unsupported chronology and calendar operations have no declarations.
mod plan;
mod presets;
use super::class_value::store;
use crate::java::{
    classes,
    constructors::{assign, class_value::construct},
    fields::Operand,
    instances::Construction,
    values::Value,
};
use crate::{Engine, Error};
pub(in crate::java) use plan::Plan;

const FORMAT: &str = "java/time/format/DateTimeFormatter";
const FORMAT_TYPE: &str = "Ljava/time/format/DateTimeFormatter;";
const COMPOSITE: &str = "java/time/format/DateTimeFormatterBuilder$CompositePrinterParser";
const PARSER: &str = "Ljava/time/format/DateTimeFormatterBuilder$CompositePrinterParser;";
const LOCALE: &str = "Ljava/util/Locale;";
const STYLE: &str = "Ljava/time/format/ResolverStyle;";
const DECIMAL: &str = "Ljava/time/format/DecimalStyle;";

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid date-time formatter state".into())
}

fn constant(e: &mut Engine, ty: &str, name: &str) -> Result<u64, Error> {
    let owner = &ty[1..ty.len() - 1];
    classes::initialize_engine(e, owner, e.current_tid)?;
    match e.java_methods.classes[owner]
        .fields
        .get(&(name.into(), ty.into()))
    {
        Some(&Value::Reference(id)) if id != 0 => Ok(id),
        _ => Err(invalid()),
    }
}

fn build(e: &mut Engine, plan: Plan, locale: u64, resolver: &str) -> Result<u64, Error> {
    let style = constant(e, STYLE, resolver)?;
    let parser = construct(e, &[COMPOSITE], |e, id, c| {
        assign(e, id, c, "optional", "Z", Value::Boolean(false))
    })?;
    let symbols = constant(e, DECIMAL, "STANDARD")?;
    let id = construct(e, &[FORMAT], |e, id, c| {
        for (name, ty, value) in [
            ("printerParser", PARSER, parser),
            ("locale", LOCALE, locale),
            ("decimalStyle", DECIMAL, symbols),
            ("resolverStyle", STYLE, style),
        ] {
            assign(e, id, c, name, ty, Value::Reference(value))?;
        }
        Ok(())
    })?;
    e.java_methods.date_time_plans.insert(parser, plan);
    Ok(id)
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    for &(name, steps) in presets::PRESETS {
        let style = if name == "RFC_1123_DATE_TIME" {
            "SMART"
        } else {
            "STRICT"
        };
        let locale = e.java_format_locale()?;
        let id = build(e, Plan(steps.to_vec()), locale, style)?;
        store(e, FORMAT, name, FORMAT_TYPE, Operand::Reference(id))?;
    }
    Ok(())
}

impl Engine {
    /// Build a guest `DateTimeFormatter` for numeric date and time fields,
    /// literal separators and fixed fractional seconds. Other patterns fail.
    pub fn new_numeric_date_time_formatter(
        &mut self,
        pattern: &str,
        locale: u64,
    ) -> Result<u64, Error> {
        classes::initialize_engine(self, FORMAT, self.current_tid)?;
        if !self.java_instances.values.get(&locale).is_some_and(|v| {
            v.class == "java/util/Locale" && v.construction == Construction::Complete
        }) {
            return Err(invalid());
        }
        let plan = plan::compile(pattern)?;
        build(self, plan, locale, "SMART")
    }

    /// Render the guest printer/parser description, as in `DateTimeFormatter.toString()`.
    pub fn date_time_formatter_description(&self, id: u64) -> Result<String, Error> {
        let object = self
            .java_instances
            .values
            .get(&id)
            .filter(|v| v.class == FORMAT && v.construction == Construction::Complete)
            .ok_or_else(invalid)?;
        let Some(Value::Reference(parser)) =
            object
                .fields
                .get(&(FORMAT.into(), "printerParser".into(), PARSER.into()))
        else {
            return Err(invalid());
        };
        Ok(self
            .java_methods
            .date_time_plans
            .get(parser)
            .ok_or_else(invalid)?
            .to_string())
    }
}

#[cfg(test)]
mod tests;
