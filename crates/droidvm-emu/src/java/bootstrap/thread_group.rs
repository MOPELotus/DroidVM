//! Android 16 libcore ThreadGroup.java lines 58–85, 126–131 and 821–837.
//! Construct the two bootstrap groups only, before any Java threads join.
use crate::java::{
    arrays,
    classes::State,
    constructors,
    fields::{self, Operand},
    instances,
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::MemberReference;

const OWNER: &str = "java/lang/ThreadGroup";
const TYPE: &str = "Ljava/lang/ThreadGroup;";
const ARRAY: &str = "[Ljava/lang/ThreadGroup;";

fn field(name: &str, descriptor: &str) -> MemberReference {
    MemberReference {
        owner: TYPE.into(),
        name: name.into(),
        descriptor: descriptor.into(),
    }
}

fn create(e: &mut Engine, name: &str, parent: u64) -> Result<u64, Error> {
    let object = instances::allocate(e, OWNER, TYPE)?;
    let literal = e.intern_utf16_string(&name.encode_utf16().collect::<Vec<_>>())?;
    // Thread.MAX_PRIORITY is inlined. Creating a group does not initialize Thread.
    let (priority, daemon) = if parent == 0 {
        (10, false)
    } else {
        let Operand::Word(priority) =
            fields::read_instance(e, OWNER, &field("maxPriority", "I"), 0, parent)?
        else {
            return Err(Error::InvalidJavaField(
                "expected thread group priority".into(),
            ));
        };
        let Operand::Word(daemon) =
            fields::read_instance(e, OWNER, &field("daemon", "Z"), 3, parent)?
        else {
            return Err(Error::InvalidJavaField(
                "expected thread group daemon flag".into(),
            ));
        };
        (priority as i32, daemon != 0)
    };
    constructors::bootstrap(
        e,
        object,
        OWNER,
        &[
            ("name", "Ljava/lang/String;", Value::Reference(literal)),
            ("maxPriority", "I", Value::Int(priority)),
            ("daemon", "Z", Value::Boolean(daemon)),
            ("parent", TYPE, Value::Reference(parent)),
        ],
    )?;
    Ok(object)
}

pub(super) fn initialize(e: &mut Engine, name: &str) -> Result<(), Error> {
    let class = &e.java_methods.classes[OWNER];
    if name != OWNER
        || class.source.is_some()
        || class.state != State::Initializing(e.current_tid)
        || !class.static_values_applied
    {
        return Err(Error::JavaClassInitializationUnavailable(name.into()));
    }
    let system = create(e, "system", 0)?;
    fields::write(
        e,
        OWNER,
        "<clinit>",
        &field("systemThreadGroup", TYPE),
        2,
        Operand::Reference(system),
    )?;
    let main = create(e, "main", system)?;
    let groups = arrays::allocate(e, OWNER, ARRAY, 4)?;
    fields::write_instance(
        e,
        OWNER,
        "add",
        &field("groups", ARRAY),
        2,
        system,
        Operand::Reference(groups),
    )?;
    arrays::put_reference(e, groups, 0, main)?;
    fields::write_instance(
        e,
        OWNER,
        "add",
        &field("ngroups", "I"),
        0,
        system,
        Operand::Word(1),
    )?;
    fields::write(
        e,
        OWNER,
        "<clinit>",
        &field("mainThreadGroup", TYPE),
        2,
        Operand::Reference(main),
    )
}
