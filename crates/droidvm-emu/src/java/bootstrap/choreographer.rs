//! Android 16 Choreographer.java:90–170,280–282,334–359,369–380,407–408,465–466.
pub(in crate::java) mod callback;
mod timing;
use super::class_value::store;
use crate::java::{
    arrays,
    bytecode::{Register, Returned},
    classes::State,
    constructors::{class_value::construct, throwable},
    fields::{self, Operand},
    instances::Construction,
    thread_local,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(in crate::java) const OWNER: &str = "android/view/Choreographer";
pub(in crate::java) const APP_KEY: &str = "android/view/Choreographer$1";
pub(in crate::java) const SF_KEY: &str = "android/view/Choreographer$2";
const TY: &str = "Landroid/view/Choreographer;";
const LOCAL: &str = "java/lang/ThreadLocal";
const KEY: &str = "Ljava/lang/ThreadLocal;";
const TITLES: &str = "[Ljava/lang/String;";
const CALLBACK: &str = "android/view/Choreographer$FrameCallback";
const GET: &str = "()Landroid/view/Choreographer;";
const METHODS: [(&str, &str); 4] = [
    ("getInstance", GET),
    ("getSfInstance", GET),
    ("getMainThreadInstance", GET),
    ("getFrameDelay", "()J"),
];

impl Engine {
    /// Bind the guest's debug.choreographer.{vsync,frametime,skipwarning} properties.
    /// None means an explicitly absent property, using the Android 16 default.
    pub fn configure_choreographer_properties(
        &mut self,
        vsync: Option<bool>,
        frame_time: Option<bool>,
        skip_warning: Option<i32>,
    ) -> Result<(), Error> {
        if self.choreographer_properties.is_some()
            || self.java_methods.classes[OWNER].state != State::Uninitialized
        {
            return Err(Error::DeviceProfile(
                "Choreographer properties already bound or initialization started".into(),
            ));
        }
        self.choreographer_properties = Some((
            vsync.unwrap_or(true),
            frame_time.unwrap_or(true),
            skip_warning.unwrap_or(30),
        ));
        Ok(())
    }
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    store(e, OWNER, "sFrameDelay", "J", Operand::Wide(10))?;
    for (field, ty) in [("sThreadInstance", APP_KEY), ("sSfThreadInstance", SF_KEY)] {
        let id = construct(e, &[LOCAL, ty], |e, id, c| {
            if c == LOCAL {
                thread_local::initialize_key(e, id)
            } else {
                Ok(())
            }
        })?;
        store(e, OWNER, field, KEY, Operand::Reference(id))?;
    }
    let (vsync, frame_time, warning) = e
        .choreographer_properties
        .ok_or_else(|| Error::DeviceProfile("missing Choreographer property inputs".into()))?;
    store(e, OWNER, "USE_VSYNC", "Z", Operand::Word(u32::from(vsync)))?;
    store(
        e,
        OWNER,
        "USE_FRAME_TIME",
        "Z",
        Operand::Word(u32::from(frame_time)),
    )?;
    store(
        e,
        OWNER,
        "SKIPPED_FRAME_WARNING_LIMIT",
        "I",
        Operand::Word(warning as u32),
    )?;
    for (field, ty) in [
        ("FRAME_CALLBACK_TOKEN", "android/view/Choreographer$3"),
        ("VSYNC_CALLBACK_TOKEN", "android/view/Choreographer$4"),
    ] {
        let id = construct(e, &[ty], |_, _, _| Ok(()))?;
        store(
            e,
            OWNER,
            field,
            "Ljava/lang/Object;",
            Operand::Reference(id),
        )?;
    }
    let titles = [
        "input",
        "animation",
        "insets_animation",
        "traversal",
        "commit",
    ];
    let array = arrays::allocate(e, OWNER, TITLES, titles.len() as i32)?;
    for (index, title) in titles.into_iter().enumerate() {
        let id = e.intern_utf16_string(&title.encode_utf16().collect::<Vec<_>>())?;
        arrays::put_reference(e, array, index as i32, id)?;
    }
    store(
        e,
        OWNER,
        "CALLBACK_TRACE_TITLES",
        TITLES,
        Operand::Reference(array),
    )
}

pub(in crate::java) fn initial_value(e: &mut Engine, key: u64) -> Result<u64, Error> {
    let looper = e.my_looper()?;
    if looper == 0 {
        return Err(Error::UncaughtJavaException {
            object: throwable::construct_native(
                e,
                "java/lang/IllegalStateException",
                throwable::Message::Text("The current thread must have a looper!"),
            )?,
        });
    }
    let app = match e
        .java_instances
        .values
        .get(&key)
        .map(|obj| obj.class.as_str())
    {
        Some(APP_KEY) => true,
        Some(SF_KEY) => false,
        _ => return Err(invalid()),
    };
    let id = timing::new_instance(e, looper)?;
    if app && looper == e.main_looper()? {
        fields::write(
            e,
            OWNER,
            "initialValue",
            &MemberReference {
                owner: TY.into(),
                name: "mMainInstance".into(),
                descriptor: TY.into(),
            },
            2,
            Operand::Reference(id),
        )?;
    }
    Ok(id)
}

fn read(e: &mut Engine, name: &str, ty: &str, kind: u8) -> Result<Operand, Error> {
    fields::read(
        e,
        OWNER,
        &MemberReference {
            owner: TY.into(),
            name: name.into(),
            descriptor: ty.into(),
        },
        kind,
    )
}

pub(in crate::java) fn definitions(owner: &str) -> impl Iterator<Item = Method> + '_ {
    METHODS
        .into_iter()
        .filter(move |_| owner == OWNER)
        .map(|(name, desc)| Method {
            name: name.into(),
            descriptor: desc.into(),
            access_flags: 9,
            code: None,
        })
        .chain(callback::definitions(owner))
        .chain((owner == CALLBACK).then(|| Method {
            name: "doFrame".into(),
            descriptor: "(J)V".into(),
            access_flags: 0x401,
            code: None,
        }))
}

fn invalid() -> Error {
    Error::InvalidJavaMethod("unexpected Choreographer invocation".into())
}

pub(in crate::java) fn declared(
    e: &Engine,
    owner: &str,
    name: &str,
    desc: &str,
) -> Result<bool, Error> {
    if owner != OWNER || !METHODS.contains(&(name, desc)) {
        return Ok(false);
    }
    if !e.java_methods.classes.get(OWNER).is_some_and(|c| {
        c.source.is_none()
            && matches!(
                c.bootstrap_shape.as_ref().map(|s| s.initializer),
                Some(super::shapes::Initializer::AndroidResource(
                    super::shapes::ResourceInit::Choreographer
                ))
            )
            && c.definition.methods.iter().any(|m| {
                m.name == name && m.descriptor == desc && m.access_flags == 9 && m.code.is_none()
            })
    }) {
        return Err(invalid());
    }
    Ok(true)
}

pub(in crate::java) fn invoke(
    e: &mut Engine,
    method: &Method,
    args: &[Register],
) -> Result<Returned, Error> {
    let name = method.name.as_str();
    if !args.is_empty()
        || method.code.is_some()
        || method.access_flags != 9
        || !declared(e, OWNER, name, &method.descriptor)?
    {
        return Err(invalid());
    }
    if name == "getFrameDelay" {
        let Operand::Wide(delay) = read(e, "sFrameDelay", "J", 1)? else {
            return Err(invalid());
        };
        return Ok(Returned::Wide(delay));
    }
    let id = if name == "getMainThreadInstance" {
        let Operand::Reference(main) = read(e, "mMainInstance", TY, 2)? else {
            return Err(invalid());
        };
        main
    } else {
        let field = if name == "getInstance" {
            "sThreadInstance"
        } else {
            "sSfThreadInstance"
        };
        let Operand::Reference(key) = read(e, field, KEY, 2)? else {
            return Err(invalid());
        };
        e.thread_local_get(key)?
    };
    if id != 0
        && !e
            .java_instances
            .values
            .get(&id)
            .is_some_and(|obj| obj.class == OWNER && obj.construction == Construction::Complete)
    {
        return Err(invalid());
    }
    Ok(Returned::Reference(id))
}
#[cfg(test)]
mod tests;
