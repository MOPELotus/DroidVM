//! Android 16 ContentProvider.java:1303–1313, 2617–2651.
use super::super::{execute_entry, Returned};
use super::{context, Dispatch, Engine, Error, Frame, Register};
use crate::java::{
    arrays, assignability,
    bootstrap::{
        process,
        provider::{self, ATTACH, OWNER},
    },
    classes,
    fields::{self, Operand},
    instances::Construction,
    linking::virtual_method,
};
use crate::{jni, strings};
use droidvm_apk::dex::MemberReference;

const BASE: &str = "Landroid/content/Context;";
const INFO: &str = "Landroid/content/pm/ProviderInfo;";
const STRING: &str = "Ljava/lang/String;";
const STRINGS: &str = "[Ljava/lang/String;";
const TRANSPORT: &str = "Landroid/content/ContentProvider$Transport;";
const TYPE: &str = "Landroid/content/ContentProvider;";

fn member(owner: &str, name: &str, ty: &str) -> MemberReference {
    MemberReference {
        owner: owner.into(),
        name: name.into(),
        descriptor: ty.into(),
    }
}

impl Engine {
    /// Bind the guest build's `Build.IS_DEBUGGABLE` value once.
    pub fn configure_build_debuggable(&mut self, value: bool) -> Result<(), Error> {
        if self.build_debuggable.is_some() {
            return Err(Error::DeviceProfile(
                "build debuggable already bound".into(),
            ));
        }
        self.build_debuggable = Some(value);
        Ok(())
    }

    /// Dispatch the public `ContentProvider.attachInfo` call, including DEX
    /// overrides. A null context or metadata reference is represented by zero.
    pub fn attach_provider_info(
        &mut self,
        provider: u64,
        context: u64,
        info: u64,
    ) -> Result<(), Error> {
        if jni::pending(self).is_some() {
            return Err(Error::JniContext(
                "attachInfo with a pending exception".into(),
            ));
        }
        for (id, ty) in [(provider, TYPE), (context, BASE), (info, INFO)] {
            if id != 0
                && (!self
                    .java_instances
                    .values
                    .get(&id)
                    .is_some_and(|o| o.construction == Construction::Complete)
                    || !assignability::reference(self, id, ty)?)
            {
                return Err(Error::InvalidJavaObject(
                    "invalid attachInfo argument".into(),
                ));
            }
        }
        let target = member(TYPE, "attachInfo", ATTACH);
        let args = [provider, context, info].map(Register::Reference);
        let result = invoke(
            self,
            "android/app/ActivityThread",
            &target,
            provider,
            &args,
            Dispatch::Virtual,
        )
        .and_then(|frame| match frame {
            None => Ok(()),
            Some(entry) => match execute_entry(entry, Some(self))? {
                Returned::Void => Ok(()),
                _ => Err(Error::InvalidJavaMethod("non-void attachInfo".into())),
            },
        });
        if let Err(Error::UncaughtJavaException { object }) = &result {
            jni::raise(self, *object)?;
        }
        result
    }
}

pub(super) fn invoke(
    e: &mut Engine,
    caller: &str,
    target: &MemberReference,
    id: u64,
    args: &[Register],
    dispatch: Dispatch,
) -> Result<Option<Frame<'static>>, Error> {
    if id == 0 {
        super::check_null_virtual(e, target)?;
    }
    let (owner, index) = virtual_method(e, caller, target, id, dispatch)?;
    if owner != OWNER {
        return super::resolved_frame(e, owner, index, args).map(Some);
    }
    let class = &e.java_methods.classes[OWNER];
    let method = &class.definition.methods[index];
    if class.source.is_some()
        || class.bootstrap_shape.is_none()
        || method.access_flags != 1
        || method.code.is_some()
    {
        return Err(Error::InvalidJavaMethod(
            "unexpected ContentProvider.attachInfo".into(),
        ));
    }
    let [_, ctx, info] = args else {
        return Err(Error::InvalidJavaMethod(
            "invalid attachInfo arguments".into(),
        ));
    };
    let mut reference = |r: &Register, ty: &str| match *r {
        Register::Word(0) => Ok(0),
        Register::Reference(value) if assignability::reference(e, value, ty)? => Ok(value),
        _ => Err(Error::InvalidJavaObject(
            "invalid attachInfo reference".into(),
        )),
    };
    let ctx = reference(ctx, BASE)?;
    let info = reference(info, INFO)?;
    attach(e, id, ctx, info)?;
    Ok(None)
}

fn put(e: &mut Engine, id: u64, name: &str, ty: &str, value: Operand) -> Result<(), Error> {
    let kind = match ty {
        "I" => 0,
        "Z" => 3,
        _ => 2,
    };
    fields::write_instance(
        e,
        OWNER,
        "attachInfo",
        &member(TYPE, name, ty),
        kind,
        id,
        value,
    )
}

fn attach(e: &mut Engine, id: u64, ctx: u64, info: u64) -> Result<(), Error> {
    put(e, id, "mNoPerms", "Z", Operand::Word(0))?;
    let key = e.new_thread_local()?;
    put(
        e,
        id,
        "mCallingAttributionSource",
        "Ljava/lang/ThreadLocal;",
        Operand::Reference(key),
    )?;
    if provider::context(e, id)? != 0 {
        return Ok(());
    }
    put(e, id, "mContext", BASE, Operand::Reference(ctx))?;
    if ctx != 0 {
        let Operand::Reference(transport) =
            fields::read_instance(e, OWNER, &member(TYPE, "mTransport", TRANSPORT), 2, id)?
        else {
            return Err(Error::InvalidJavaObject(
                "invalid provider transport".into(),
            ));
        };
        if transport != 0 {
            app_ops(e, transport, ctx)?;
        }
    }
    classes::initialize_engine(e, "android/os/Process", e.current_tid)?;
    process::declared(e, "android/os/Process", "myUid", "()I")?;
    let Returned::Word(uid) = process::invoke(e, "myUid", &[])? else {
        return Err(Error::InvalidJavaMethod("invalid Process.myUid".into()));
    };
    put(e, id, "mMyUid", "I", Operand::Word(uid))?;
    if info != 0 {
        metadata(e, id, info)?;
    }
    match e.build_debuggable {
        None => return Err(Error::DeviceProfile("missing Build.IS_DEBUGGABLE".into())),
        Some(true) => {
            return Err(Error::JavaLinkingUnavailable(
                "debug provider transport logging".into(),
            ))
        }
        Some(false) => {}
    }
    let target = member(TYPE, "onCreate", "()Z");
    let entry = super::managed(
        e,
        OWNER,
        &target,
        &[Register::Reference(id)],
        Dispatch::Virtual,
    )?;
    match execute_entry(entry, Some(e))? {
        Returned::Word(_) => Ok(()),
        _ => Err(Error::InvalidJavaMethod(
            "invalid ContentProvider.onCreate result".into(),
        )),
    }
}

fn app_ops(e: &mut Engine, transport: u64, ctx: u64) -> Result<(), Error> {
    let target = member(
        BASE,
        "getSystemService",
        "(Ljava/lang/String;)Ljava/lang/Object;",
    );
    let name = e.intern_utf16_string(&"appops".encode_utf16().collect::<Vec<_>>())?;
    let mut pending = None;
    let frame = context::resolve_query(
        OWNER,
        &mut pending,
        e,
        &target,
        ctx,
        &[Register::Reference(name)],
        Dispatch::Virtual,
    )?;
    if let Some(entry) = frame {
        pending = Some(execute_entry(entry, Some(e))?);
    }
    let Some(Returned::Reference(service)) = pending else {
        return Err(Error::InvalidJavaMethod(
            "invalid app ops service result".into(),
        ));
    };
    fields::write_instance(
        e,
        OWNER,
        "attachInfo",
        &member(TRANSPORT, "mAppOpsManager", "Landroid/app/AppOpsManager;"),
        2,
        transport,
        Operand::Reference(service),
    )
}

fn metadata(e: &mut Engine, id: u64, info: u64) -> Result<(), Error> {
    for (name, dest, ty) in [
        ("readPermission", "mReadPermission", STRING),
        ("writePermission", "mWritePermission", STRING),
        (
            "pathPermissions",
            "mPathPermissions",
            "[Landroid/content/pm/PathPermission;",
        ),
        ("exported", "mExported", "Z"),
    ] {
        let kind = if ty == "Z" { 3 } else { 2 };
        let declaring = if name == "exported" {
            "Landroid/content/pm/ComponentInfo;"
        } else {
            INFO
        };
        let value = fields::read_instance(e, OWNER, &member(declaring, name, ty), kind, info)?;
        put(e, id, dest, ty, value)?;
    }
    let Operand::Word(flags) =
        fields::read_instance(e, OWNER, &member(INFO, "flags", "I"), 0, info)?
    else {
        return Err(Error::InvalidJavaField("provider flags".into()));
    };
    // ProviderInfo.java:98–105 and ActivityInfo.FLAG_SYSTEM_USER_ONLY.
    for (name, mask) in [
        ("mSingleUser", 0x4000_0000),
        ("mSystemUserOnly", 0x2000_0000),
    ] {
        put(
            e,
            id,
            name,
            "Z",
            Operand::Word(u32::from(flags & mask != 0)),
        )?;
    }
    let Operand::Reference(authority) =
        fields::read_instance(e, OWNER, &member(INFO, "authority", STRING), 2, info)?
    else {
        return Err(Error::InvalidJavaField("provider authority".into()));
    };
    authorities(e, id, authority)
}

fn authorities(e: &mut Engine, id: u64, authority: u64) -> Result<(), Error> {
    if authority == 0 {
        return Ok(());
    }
    let units = strings::contents(e, authority)?;
    let sep = u16::from(b';');
    if !units.contains(&sep) {
        put(e, id, "mAuthority", STRING, Operand::Reference(authority))?;
        return put(e, id, "mAuthorities", STRINGS, Operand::Reference(0));
    }
    put(e, id, "mAuthority", STRING, Operand::Reference(0))?;
    // String.split(";") drops trailing empty parts, preserving raw UTF-16.
    let end = units.iter().rposition(|&c| c != sep).map_or(0, |i| i + 1);
    let parts = units[..end].split(|&c| c == sep).filter(|_| end != 0);
    let count = i32::try_from(parts.clone().count())
        .map_err(|_| Error::InvalidJavaObject("too many authorities".into()))?;
    let array = arrays::allocate(e, OWNER, STRINGS, count)?;
    for (i, part) in parts.enumerate() {
        let value = e.new_utf16_string(part)?;
        arrays::put_reference(e, array, i as i32, value)?;
    }
    put(e, id, "mAuthorities", STRINGS, Operand::Reference(array))
}
