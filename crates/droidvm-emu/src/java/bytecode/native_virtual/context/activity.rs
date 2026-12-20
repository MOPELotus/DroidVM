//! Android 16 ContextImpl.java:460–462,542–549,2034–2062,3383–3385,
//! ActivityThread.java:3201–3204, AttributionSource.java:537–545.
//! Dispatch only to an actual DEX owner returned by IActivityManager.Stub.
use super::{
    content_resolver, fields, read_ref, Engine, Error, MemberReference, Operand, Register,
    Returned, IMPL,
};
use crate::java::{
    linking::Dispatch,
    native_methods::{ACTIVITY_MANAGER, START_SERVICE},
};
use crate::strings;

const STRING: &str = "Ljava/lang/String;";
const STATE: &str = "android/content/AttributionSourceState";

fn caller(e: &mut Engine, ctx: u64) -> Result<u64, Error> {
    let thread = read_ref(e, ctx, IMPL, "mMainThread", "Landroid/app/ActivityThread;")?;
    read_ref(
        e,
        thread,
        "android/app/ActivityThread",
        "mAppThread",
        "Landroid/app/ActivityThread$ApplicationThread;",
    )
}

fn attribution(e: &mut Engine, ctx: u64) -> Result<u64, Error> {
    let source = read_ref(
        e,
        ctx,
        IMPL,
        "mAttributionSource",
        "Landroid/content/AttributionSource;",
    )?;
    read_ref(
        e,
        source,
        "android/content/AttributionSource",
        "mAttributionSourceState",
        "Landroid/content/AttributionSourceState;",
    )
}

pub(super) fn user_id(e: &mut Engine, ctx: u64) -> Result<u32, Error> {
    let user = read_ref(e, ctx, IMPL, "mUser", "Landroid/os/UserHandle;")?;
    let field = MemberReference {
        owner: "Landroid/os/UserHandle;".into(),
        name: "mHandle".into(),
        descriptor: "I".into(),
    };
    match fields::read_instance(e, "android/os/UserHandle", &field, 0, user)? {
        Operand::Word(id) => Ok(id),
        _ => Err(Error::InvalidJavaField(field.name)),
    }
}

fn call(e: &mut Engine, name: &str, desc: &str, args: &[Register]) -> Result<u64, Error> {
    let target = MemberReference {
        owner: format!("L{ACTIVITY_MANAGER};"),
        name: name.into(),
        descriptor: desc.into(),
    };
    if let Some(result) = crate::java::bootstrap::local_activity::invoke(e, &target, args)? {
        return Ok(result);
    }
    let frame = super::super::managed(e, IMPL, &target, args, Dispatch::Interface)?;
    match super::super::super::execute_entry(frame, Some(e))? {
        Returned::Reference(value) => Ok(value),
        _ => Err(Error::InvalidJavaMethod(format!(
            "IActivityManager.{name} return type"
        ))),
    }
}

pub(super) fn start(
    e: &mut Engine,
    ctx: u64,
    service: u64,
    intent: u64,
    foreground: bool,
) -> Result<Returned, Error> {
    use Register::{Reference, Word};
    let client = caller(e, ctx)?;
    // Intent.java:9226–9235,9250–9258. check_local already excluded data
    // URIs, so both the component shortcut and resolveType return mType.
    content_resolver(e, ctx)?;
    let mime = read_ref(e, intent, "android/content/Intent", "mType", STRING)?;
    let state = attribution(e, ctx)?;
    let package = read_ref(e, state, STATE, "packageName", STRING)?;
    let tag = read_ref(e, state, STATE, "attributionTag", STRING)?;
    let user = user_id(e, ctx)?;
    let args = [
        Reference(service),
        Reference(client),
        Reference(intent),
        Reference(mime),
        Word(u32::from(foreground)),
        Reference(package),
        Reference(tag),
        Word(user),
    ];
    let result = call(e, "startService", START_SERVICE, &args)?;
    if result != 0 {
        let target = read_ref(
            e,
            result,
            "android/content/ComponentName",
            "mPackage",
            STRING,
        )?;
        let name = strings::contents(e, target)?;
        // "!" and "!!" encode SecurityException, "?" a start-policy denial.
        if matches!(&*name, [33 | 63] | [33, 33]) {
            let detail = read_ref(e, result, "android/content/ComponentName", "mClass", STRING)?;
            return super::foreground::denial(e, intent, &name, detail, foreground);
        }
        if foreground && name == strings::contents(e, package)? {
            let class = read_ref(e, result, "android/content/ComponentName", "mClass", STRING)?;
            crate::java::bootstrap::service::record_start(e, class)?;
        }
    }
    Ok(Returned::Reference(result))
}

// AppOpsManager.java:3608–3616. A registered BroadcastReceiver is neither
// null nor a PendingIntent. Use its runtime binary name and identity hash.
fn receiver_id(e: &mut Engine, receiver: u64) -> Result<u64, Error> {
    let class = crate::java::instances::object_class(e, receiver)?;
    let name = crate::java::class_queries::binary_name(e, class)?;
    let mut units = strings::contents(e, name)?.to_vec();
    units.push(u16::from(b'@'));
    units.extend(
        (e.managed_identity_hash(receiver)? as i32)
            .to_string()
            .encode_utf16(),
    );
    e.new_utf16_string(&units)
}

// ContextImpl.java:1934–1948. Each overload passes its resolved arguments.
pub(super) fn register(
    e: &mut Engine,
    ctx: u64,
    dispatcher: u64,
    user: u32,
    request: &super::receiver::Registration,
) -> Result<Returned, Error> {
    use Register::{Reference, Word};
    let service = e.activity_manager_service()?;
    let client = caller(e, ctx)?;
    let base = read_ref(e, ctx, IMPL, "mBasePackageName", STRING)?;
    let state = attribution(e, ctx)?;
    let feature = read_ref(e, state, STATE, "attributionTag", STRING)?;
    let receiver_name = receiver_id(e, request.receiver)?;
    let args = [
        Reference(service),
        Reference(client),
        Reference(base),
        Reference(feature),
        Reference(receiver_name),
        Reference(dispatcher),
        Reference(request.filter),
        Reference(request.permission),
        Word(user),
        Word(request.flags),
    ];
    let result = call(
        e,
        "registerReceiverWithFeature",
        crate::java::native_methods::REGISTER_WITH_FEATURE,
        &args,
    )?;
    if result != 0 {
        return Err(Error::JavaLinkingUnavailable(
            "sticky Intent requires Intent.prepareToEnterProcess".into(),
        ));
    }
    Ok(Returned::Reference(result))
}

// SystemServiceRegistry.java:358–363. The manager receives the outer
// context. Its constructor ignores the handler and leaves getService()
// lazy until an operation actually needs the IActivityManager singleton.
impl Engine {
    /// Bind the per-context `ActivityManager` fetcher to an observed cache slot.
    pub fn bind_activity_service(&mut self, slot: i32) -> Result<(), Error> {
        self.bind_cached_service_factory("activity", slot, |e, ctx| {
            let outer = read_ref(e, ctx, IMPL, "mOuterContext", super::BASE)?;
            let thread = read_ref(e, ctx, IMPL, "mMainThread", "Landroid/app/ActivityThread;")?;
            read_ref(
                e,
                thread,
                "android/app/ActivityThread",
                "mH",
                "Landroid/app/ActivityThread$H;",
            )?;
            e.new_activity_manager(outer)
        })
    }
}

#[cfg(test)]
mod manager_tests {
    use super::*;
    use crate::java::bootstrap;

    #[test]
    fn manager_is_cached_per_context_before_application_publication() {
        let (mut e, _, other, _, ctx, _) = bootstrap::process_name::bound_context();
        e.configure_ipc_cache_flags(crate::IpcCacheFlags {
            application_shared_memory_enabled: Some(true),
            pic_uses_shared_memory: Some(true),
            pic_isolate_cache_by_uid: Some(true),
            pic_isolated_cache_statistics: Some(true),
        })
        .unwrap();
        let key = e.new_string("activity").unwrap();
        let lookup =
            |e: &mut Engine, id| super::super::cached_service(e, id, &[Register::Reference(key)]);
        assert!(lookup(&mut e, ctx).is_err());
        e.bind_activity_service(0).unwrap();
        let first = lookup(&mut e, ctx).unwrap();
        assert_eq!(lookup(&mut e, ctx).unwrap(), first);
        let second = lookup(&mut e, other).unwrap();
        assert_ne!(first, second);
        let owner = "android/app/ActivityManager";
        for (id, outer) in [(first, ctx), (second, other)] {
            assert_eq!(
                read_ref(&mut e, id, owner, "mContext", super::super::BASE).unwrap(),
                outer
            );
            let callback = read_ref(
                &mut e,
                id,
                owner,
                "mFrozenStateChangedCallback",
                "Landroid/app/IUidFrozenStateChangedCallback;",
            )
            .unwrap();
            assert_eq!(
                read_ref(
                    &mut e,
                    callback,
                    "android/app/ActivityManager$2",
                    "this$0",
                    "Landroid/app/ActivityManager;"
                )
                .unwrap(),
                id
            );
        }
    }
}
