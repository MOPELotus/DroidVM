//! Android 16 XmlBlock.java:131–146,204,219,246,290–394,645–671.
//! The VM owns immutable binary XML snapshots and one cursor per parser.
use super::{assign, construct, get, monitor, Engine, Error, Value};
use crate::java::{
    arrays,
    bytecode::{Register, Returned},
    linking::{virtual_method, Dispatch},
};
use droidvm_apk::{
    dex::{MemberReference, Method},
    resources::XmlDocument,
};
use std::{collections::HashMap, sync::Arc};
mod cache;
pub(in crate::java) use cache::open;

const PARSER: &str = "android/content/res/XmlBlock$Parser";
const BLOCK: &str = "android/content/res/XmlBlock";
const TY: &str = "Landroid/content/res/XmlBlock;";
const RESOURCE: &str = "android/content/res/XmlResourceParser";
const PULL: &str = "org/xmlpull/v1/XmlPullParser";
const ATTR: &str = "android/util/AttributeSet";
const GET: &str = "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;";
const METHODS: &[(&str, &str)] = &[
    ("next", "()I"),
    ("getEventType", "()I"),
    ("getDepth", "()I"),
    ("getName", "()Ljava/lang/String;"),
    ("getAttributeValue", GET),
    ("close", "()V"),
];

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .iter()
        .filter(move |&&(name, _)| match owner {
            PARSER => true,
            RESOURCE => name == "close",
            PULL => name != "close",
            ATTR => name == "getAttributeValue",
            _ => false,
        })
        .map(move |&(name, ty)| Method {
            name: name.into(),
            descriptor: ty.into(),
            access_flags: if owner == PARSER { 1 } else { 0x401 },
            code: None,
        })
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid XML parser state".into())
}

#[derive(Clone, Default, Debug)]
pub(super) struct Store {
    documents: HashMap<u64, Arc<XmlDocument>>,
    cursors: HashMap<u64, Cursor>,
}

#[derive(Clone, Default, Debug)]
struct Cursor {
    next: usize,
    stack: Vec<usize>,
    current: Option<usize>,
}

impl Cursor {
    // The decoder retains preorder depth. Pop one pending end tag at a
    // time, preserving the closing element's depth until the next call.
    fn advance(&mut self, doc: &XmlDocument) -> Result<(i32, i32), Error> {
        if let Some(node) = doc.elements.get(self.next) {
            if node.depth > self.stack.len() {
                return Err(invalid());
            }
            if node.depth == self.stack.len() {
                self.current = Some(self.next);
                self.stack.push(self.next);
                self.next += 1;
                return Ok((2, self.stack.len() as i32));
            }
        }
        self.current = self.stack.pop();
        Ok(if self.current.is_some() {
            (3, self.stack.len() as i32 + 1)
        } else {
            (1, 0)
        })
    }
}

fn integer(e: &Engine, id: u64, name: &str) -> Result<i32, Error> {
    match get(e, id, PARSER, name, "I")? {
        Value::Int(v) => Ok(v),
        _ => Err(invalid()),
    }
}
fn block(e: &Engine, id: u64) -> Result<u64, Error> {
    match get(e, id, PARSER, "mBlock", TY)? {
        Value::Reference(v) if v != 0 => Ok(v),
        _ => Err(invalid()),
    }
}

fn next(e: &mut Engine, id: u64) -> Result<i32, Error> {
    if get(e, id, PARSER, "mStarted", "Z")? == Value::Boolean(false) {
        assign(e, id, PARSER, "mStarted", "Z", Value::Boolean(true))?;
        return Ok(0);
    }
    if get(e, id, PARSER, "mParseState", "J")? == Value::Long(0) {
        return Ok(1);
    }
    let owner = block(e, id)?;
    let store = &mut e.java_methods.asset_tables.xml;
    let doc = store.documents.get(&owner).ok_or_else(invalid)?;
    let cursor = store.cursors.get_mut(&id).ok_or_else(invalid)?;
    let (event, depth) = cursor.advance(doc)?;
    assign(e, id, PARSER, "mEventType", "I", Value::Int(event))?;
    assign(e, id, PARSER, "mDepth", "I", Value::Int(depth))?;
    assign(
        e,
        id,
        PARSER,
        "mDecNextDepth",
        "Z",
        Value::Boolean(event == 3),
    )?;
    if event == 1 {
        cache::close(e, id)?;
    }
    Ok(event)
}

fn text(e: &Engine, arg: &Register) -> Result<Option<String>, Error> {
    match arg {
        Register::Word(0) | Register::Reference(0) => Ok(None),
        Register::Reference(id) => String::from_utf16(&crate::strings::contents(e, *id)?)
            .map(Some)
            .map_err(|_| invalid()),
        _ => Err(invalid()),
    }
}

fn pooled(
    e: &mut Engine,
    id: u64,
    attribute: Option<(&Register, &Register)>,
) -> Result<u64, Error> {
    let owner = block(e, id)?;
    let store = &e.java_methods.asset_tables.xml;
    let Some(index) = store.cursors.get(&id).ok_or_else(invalid)?.current else {
        return Ok(0);
    };
    let doc = store.documents.get(&owner).ok_or_else(invalid)?.clone();
    let key = if let Some((ns, name)) = attribute {
        if integer(e, id, "mEventType")? != 2 {
            return Ok(0);
        }
        let namespace = text(e, ns)?;
        let Some(name) = text(e, name)? else {
            return Err(invalid());
        };
        let Some(a) = doc.elements[index]
            .attributes
            .iter()
            .find(|a| a.name == name && a.namespace == namespace)
        else {
            return Ok(0);
        };
        if a.kind != 3 {
            return Err(Error::JavaLinkingUnavailable(
                "typed XML attribute coercion".into(),
            ));
        }
        a.data
    } else {
        doc.name_indices[index]
    };
    let Value::Reference(strings) = get(e, owner, BLOCK, "mStrings", super::BLOCK_T)? else {
        return Err(invalid());
    };
    let value = doc.strings.get(key as usize).ok_or_else(invalid)?;
    monitor::synchronized(e, strings, |e| {
        super::strings::pooled(e, strings, doc.strings.len(), key, value)
    })
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
) -> Result<Option<Returned>, Error> {
    if !matches!(
        target.owner.as_str(),
        "Landroid/content/res/XmlResourceParser;"
            | "Lorg/xmlpull/v1/XmlPullParser;"
            | "Landroid/util/AttributeSet;"
    ) || !METHODS.contains(&(target.name.as_str(), target.descriptor.as_str()))
        || e.java_instances
            .values
            .get(&id)
            .is_none_or(|v| v.class != PARSER)
    {
        return Ok(None);
    }
    let (owner, index) = virtual_method(e, caller, target, id, Dispatch::Interface)?;
    let class = &e.java_methods.classes[&owner];
    let method = &class.definition.methods[index];
    if owner != PARSER
        || class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(invalid());
    }
    Ok(Some(match (target.name.as_str(), args) {
        ("next", []) => Returned::Word(next(e, id)? as u32),
        ("getDepth", []) => Returned::Word(integer(e, id, "mDepth")? as u32),
        ("getEventType", []) => Returned::Word(integer(e, id, "mEventType")? as u32),
        ("getName", []) => Returned::Reference(pooled(e, id, None)?),
        ("getAttributeValue", [ns, name]) => Returned::Reference(pooled(e, id, Some((ns, name)))?),
        ("close", []) => {
            cache::close(e, id)?;
            Returned::Void
        }
        _ => return Err(invalid()),
    }))
}

#[cfg(test)]
mod tests;
