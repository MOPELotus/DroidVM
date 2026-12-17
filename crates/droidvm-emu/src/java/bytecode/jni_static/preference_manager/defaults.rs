//! Android 16 PreferenceManager.java:337–352,626–682,726–738.
//! Only built-in preferences with explicit persistence-relevant attributes.
use super::{call, default_name, invalid, preferences, Engine, Error, Register, Returned, METHODS};
use Register::{Reference, Word};
mod xml;
use xml::Value;

const MARKER: &str = "_has_set_default_values";

fn object(r: &Register) -> Result<u64, Error> {
    match r {
        Reference(id) => Ok(*id),
        Word(0) => Ok(0),
        _ => Err(invalid("expected reference")),
    }
}

fn open(e: &mut Engine, ctx: u64, name: u64, mode: u32) -> Result<u64, Error> {
    call(
        e,
        ctx,
        "getSharedPreferences",
        preferences::OPEN,
        &[Reference(name), Word(mode)],
    )
}

fn edit(e: &mut Engine, id: u64) -> Result<u64, Error> {
    match preferences::invoke(e, id, "edit", &[])? {
        Returned::Reference(v) => Ok(v),
        _ => Err(invalid("missing preference editor")),
    }
}

pub(super) fn set(e: &mut Engine, descriptor: &str, args: &[Register]) -> Result<Returned, Error> {
    let (ctx, name, mode, res, again) = match args {
        [ctx, Word(res), Word(again @ 0..=1)] if descriptor == METHODS[2].1 => {
            let context = object(ctx)?;
            (context, default_name(e, context)?, 0, *res, *again)
        }
        [ctx, name, Word(mode), Word(res), Word(again @ 0..=1)] if descriptor == METHODS[3].1 => {
            (object(ctx)?, object(name)?, *mode, *res, *again)
        }
        _ => return Err(invalid("setDefaultValues arguments")),
    };
    let key = e.new_string(MARKER)?;
    let marker = open(e, ctx, key, 0)?;
    if again == 0
        && preferences::invoke(e, marker, "getBoolean", &[Reference(key), Word(0)])?
            == Returned::Word(1)
    {
        return Ok(Returned::Void);
    }
    let resources = call(
        e,
        ctx,
        "getResources",
        "()Landroid/content/res/Resources;",
        &[],
    )?;
    let nodes = e.primary_xml_resource(resources, res)?;
    let defaults = xml::read(&nodes, |id| {
        let string = e.static_resource_text(resources, id)?;
        String::from_utf16(&crate::strings::contents(e, string)?)
            .map_err(|_| invalid("invalid resource text"))
    })?;
    let target = open(e, ctx, name, mode)?;
    initialize(e, target, defaults)?;
    let editor = edit(e, marker)?;
    preferences::invoke(e, editor, "putBoolean", &[Reference(key), Word(1)])?;
    preferences::invoke(e, editor, "apply", &[])
}

// Preference.java:1578–1593,1640–1659,1909–1929. Restore existing typed
// values, batch only missing defaults and never clear user choices.
fn initialize(e: &mut Engine, target: u64, defaults: Vec<(String, Value)>) -> Result<(), Error> {
    let mut changes = Vec::new();
    for (key, value) in defaults {
        let name = e.new_string(&key)?;
        let (getter, setter) = match value {
            Value::Text(_) => ("getString", "putString"),
            Value::Boolean(_) => ("getBoolean", "putBoolean"),
        };
        if preferences::contains(e, target, name)? {
            preferences::invoke(e, target, getter, &[Reference(name), Word(0)])?;
        } else {
            let arg = match value {
                Value::Text(text) => Reference(e.new_string(&text)?),
                Value::Boolean(b) => Word(u32::from(b)),
            };
            changes.push((setter, [Reference(name), arg]));
        }
    }
    if !changes.is_empty() {
        let editor = edit(e, target)?;
        for (setter, args) in changes {
            preferences::invoke(e, editor, setter, &args)?;
        }
        preferences::invoke(e, editor, "apply", &[])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
