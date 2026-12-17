//! Android 16 ContentProvider.java:123–181,236–240,1112–1114,1447.
//! Construction precedes attachInfo. The local transport is not published.
use super::{binder, new_default};
use crate::java::{
    constructors::{assign, class_value::construct},
    fields::{self, Operand},
    values::Value,
};
use crate::{Engine, Error};
use droidvm_apk::dex::{MemberReference, Method};

pub(in crate::java) const OWNER: &str = "android/content/ContentProvider";
const BINDER: &str = "android/os/Binder";
const NATIVE: &str = "android/content/ContentProviderNative";
const TRANSPORT: &str = "android/content/ContentProvider$Transport";
const USERS: &str = "Landroid/util/SparseBooleanArray;";
pub(in crate::java) const ATTACH: &str =
    "(Landroid/content/Context;Landroid/content/pm/ProviderInfo;)V";
pub(in crate::java) const GET: &str = "()Landroid/content/Context;";

pub(in crate::java) fn definitions(class: &str) -> impl Iterator<Item = Method> + '_ {
    [
        ("attachInfo", ATTACH, 1),
        ("getContext", GET, 17),
        ("onCreate", "()Z", 0x401),
    ]
    .into_iter()
    .filter(move |_| class == OWNER)
    .map(|(name, descriptor, access_flags)| Method {
        name: name.into(),
        descriptor: descriptor.into(),
        access_flags,
        code: None,
    })
}

pub(in crate::java) fn initialize(e: &mut Engine, provider: u64) -> Result<(), Error> {
    let users = new_default(e, OWNER, USERS)?;
    assign(
        e,
        provider,
        OWNER,
        "mUsersRedirectedToOwnerForMedia",
        USERS,
        Value::Reference(users),
    )?;
    let mut holder = None;
    let result = construct(e, &[BINDER, NATIVE, TRANSPORT], |e, id, class| {
        match class {
            BINDER => {
                holder = Some((id, binder::init_holder(e, id, 0)?));
                Ok(())
            }
            // ContentProviderNative.java:46–50 and IContentProvider.java:205.
            NATIVE => binder::attach_local(e, id, "android.content.IContentProvider"),
            _ => {
                assign(
                    e,
                    id,
                    TRANSPORT,
                    "this$0",
                    "Landroid/content/ContentProvider;",
                    Value::Reference(provider),
                )?;
                // AppOpsManager.java:932 and AppOpEnums.APP_OP_NONE in ops.proto:26.
                for op in ["mReadOp", "mWriteOp"] {
                    assign(e, id, TRANSPORT, op, "I", Value::Int(-1))?;
                }
                assign(
                    e,
                    id,
                    TRANSPORT,
                    "mInterface",
                    "Landroid/content/ContentInterface;",
                    Value::Reference(provider),
                )
            }
        }
    })
    .and_then(|id| {
        assign(
            e,
            provider,
            OWNER,
            "mTransport",
            "Landroid/content/ContentProvider$Transport;",
            Value::Reference(id),
        )
    });
    if result.is_err() {
        if let Some((id, token)) = holder {
            e.release_local_binder_holder(id, token)?;
        }
    }
    result
}

pub(in crate::java) fn context(e: &mut Engine, id: u64) -> Result<u64, Error> {
    let field = MemberReference {
        owner: format!("L{OWNER};"),
        name: "mContext".into(),
        descriptor: "Landroid/content/Context;".into(),
    };
    match fields::read_instance(e, OWNER, &field, 2, id)? {
        Operand::Reference(ctx) => Ok(ctx),
        _ => Err(Error::InvalidJavaObject(
            "invalid ContentProvider context".into(),
        )),
    }
}
