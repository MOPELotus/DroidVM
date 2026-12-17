//! `JNIEnv` / `JavaVM` 函数表与本次调用所需的 `JNI` 语义。
//!
//! 槽位按固定 Android 16 `jni.h` 核对。调用在代码桩入口暂停，再由执行器在钩子外派发；
//! 已实现语义逐项验证，未知调用与生命周期缺项明确失败。

use crate::{Engine, Error, ObjectMap};
#[cfg(test)]
mod identity_tests;
mod invocation;
mod pending;
mod references;
pub(crate) use references::{native_frame, resolve as resolve_reference};
#[cfg(test)]
mod reference_guest_tests;
#[cfg(test)]
mod reference_tests;
pub(crate) use pending::{dispatch_uncaught, managed_return, pending, registration_failure};

pub(crate) fn raise(engine: &mut Engine, object: u64) -> Result<(), Error> {
    raise_with_origin(engine, object, None)
}

pub(crate) fn raise_with_origin(
    engine: &mut Engine,
    object: u64,
    registration: Option<crate::RegistrationFailure>,
) -> Result<(), Error> {
    if !crate::java::is_throwable(engine, object)? {
        return Err(Error::InvalidJavaObject(
            "pending JNI exception requires a constructed Throwable".into(),
        ));
    }
    pending::raise_with_origin(engine, object, registration)
}
pub(crate) use invocation::{
    bind_java_thread, current_peer, interrupt_status, is_attached, main_peer, monitor_state,
    monitor_thread, start_main, take_interrupt, thin_lock_id, unbind_java_thread,
    valid_jni_version, validate_env, Invocation,
};
pub use invocation::{install_env, install_jvm, jvm_call};

/// `JNIEnv` 保留槽数，函数从槽 4 开始。
pub const JNI_FIRST: u32 = 4;
/// 函数表槽数（含保留槽）。
pub const JNI_SLOTS: u32 = 233;
pub const REGISTER_NATIVES: u32 = 215;
pub const UNREGISTER_NATIVES: u32 = 216;
/// `JavaVM` 函数表槽数。
pub const JVM_SLOTS: u32 = 8;
pub const JVM_GET_ENV: u32 = 6;
pub const JVM_DESTROY: u32 = 3;
/// `JavaVM` 槽标记加此偏移，与 `JNIEnv` 槽共用陷入通道。
pub const JVM_BIAS: u32 = 0x1000;

const VERSION_1_6: u64 = 0x0001_0006;

/// 槽号（函数表下标）含义。
#[allow(clippy::too_many_lines)]
pub fn name(slot: u32) -> &'static str {
    const NAMES: &[&str] = &[
        "GetVersion",
        "DefineClass",
        "FindClass",
        "FromReflectedMethod",
        "FromReflectedField",
        "ToReflectedMethod",
        "GetSuperclass",
        "IsAssignableFrom",
        "ToReflectedField",
        "Throw",
        "ThrowNew",
        "ExceptionOccurred",
        "ExceptionDescribe",
        "ExceptionClear",
        "FatalError",
        "PushLocalFrame",
        "PopLocalFrame",
        "NewGlobalRef",
        "DeleteGlobalRef",
        "DeleteLocalRef",
        "IsSameObject",
        "NewLocalRef",
        "EnsureLocalCapacity",
        "AllocObject",
        "NewObject",
        "NewObjectV",
        "NewObjectA",
        "GetObjectClass",
        "IsInstanceOf",
        "GetMethodID",
        "CallObjectMethod",
        "CallObjectMethodV",
        "CallObjectMethodA",
        "CallBooleanMethod",
        "CallBooleanMethodV",
        "CallBooleanMethodA",
        "CallByteMethod",
        "CallByteMethodV",
        "CallByteMethodA",
        "CallCharMethod",
        "CallCharMethodV",
        "CallCharMethodA",
        "CallShortMethod",
        "CallShortMethodV",
        "CallShortMethodA",
        "CallIntMethod",
        "CallIntMethodV",
        "CallIntMethodA",
        "CallLongMethod",
        "CallLongMethodV",
        "CallLongMethodA",
        "CallFloatMethod",
        "CallFloatMethodV",
        "CallFloatMethodA",
        "CallDoubleMethod",
        "CallDoubleMethodV",
        "CallDoubleMethodA",
        "CallVoidMethod",
        "CallVoidMethodV",
        "CallVoidMethodA",
        "CallNonvirtualObjectMethod",
        "CallNonvirtualObjectMethodV",
        "CallNonvirtualObjectMethodA",
        "CallNonvirtualBooleanMethod",
        "CallNonvirtualBooleanMethodV",
        "CallNonvirtualBooleanMethodA",
        "CallNonvirtualByteMethod",
        "CallNonvirtualByteMethodV",
        "CallNonvirtualByteMethodA",
        "CallNonvirtualCharMethod",
        "CallNonvirtualCharMethodV",
        "CallNonvirtualCharMethodA",
        "CallNonvirtualShortMethod",
        "CallNonvirtualShortMethodV",
        "CallNonvirtualShortMethodA",
        "CallNonvirtualIntMethod",
        "CallNonvirtualIntMethodV",
        "CallNonvirtualIntMethodA",
        "CallNonvirtualLongMethod",
        "CallNonvirtualLongMethodV",
        "CallNonvirtualLongMethodA",
        "CallNonvirtualFloatMethod",
        "CallNonvirtualFloatMethodV",
        "CallNonvirtualFloatMethodA",
        "CallNonvirtualDoubleMethod",
        "CallNonvirtualDoubleMethodV",
        "CallNonvirtualDoubleMethodA",
        "CallNonvirtualVoidMethod",
        "CallNonvirtualVoidMethodV",
        "CallNonvirtualVoidMethodA",
        "GetFieldID",
        "GetObjectField",
        "GetBooleanField",
        "GetByteField",
        "GetCharField",
        "GetShortField",
        "GetIntField",
        "GetLongField",
        "GetFloatField",
        "GetDoubleField",
        "SetObjectField",
        "SetBooleanField",
        "SetByteField",
        "SetCharField",
        "SetShortField",
        "SetIntField",
        "SetLongField",
        "SetFloatField",
        "SetDoubleField",
        "GetStaticMethodID",
        "CallStaticObjectMethod",
        "CallStaticObjectMethodV",
        "CallStaticObjectMethodA",
        "CallStaticBooleanMethod",
        "CallStaticBooleanMethodV",
        "CallStaticBooleanMethodA",
        "CallStaticByteMethod",
        "CallStaticByteMethodV",
        "CallStaticByteMethodA",
        "CallStaticCharMethod",
        "CallStaticCharMethodV",
        "CallStaticCharMethodA",
        "CallStaticShortMethod",
        "CallStaticShortMethodV",
        "CallStaticShortMethodA",
        "CallStaticIntMethod",
        "CallStaticIntMethodV",
        "CallStaticIntMethodA",
        "CallStaticLongMethod",
        "CallStaticLongMethodV",
        "CallStaticLongMethodA",
        "CallStaticFloatMethod",
        "CallStaticFloatMethodV",
        "CallStaticFloatMethodA",
        "CallStaticDoubleMethod",
        "CallStaticDoubleMethodV",
        "CallStaticDoubleMethodA",
        "CallStaticVoidMethod",
        "CallStaticVoidMethodV",
        "CallStaticVoidMethodA",
        "GetStaticFieldID",
        "GetStaticObjectField",
        "GetStaticBooleanField",
        "GetStaticByteField",
        "GetStaticCharField",
        "GetStaticShortField",
        "GetStaticIntField",
        "GetStaticLongField",
        "GetStaticFloatField",
        "GetStaticDoubleField",
        "SetStaticObjectField",
        "SetStaticBooleanField",
        "SetStaticByteField",
        "SetStaticCharField",
        "SetStaticShortField",
        "SetStaticIntField",
        "SetStaticLongField",
        "SetStaticFloatField",
        "SetStaticDoubleField",
        "NewString",
        "GetStringLength",
        "GetStringChars",
        "ReleaseStringChars",
        "NewStringUTF",
        "GetStringUTFLength",
        "GetStringUTFChars",
        "ReleaseStringUTFChars",
        "GetArrayLength",
        "NewObjectArray",
        "GetObjectArrayElement",
        "SetObjectArrayElement",
        "NewBooleanArray",
        "NewByteArray",
        "NewCharArray",
        "NewShortArray",
        "NewIntArray",
        "NewLongArray",
        "NewFloatArray",
        "NewDoubleArray",
        "GetBooleanArrayElements",
        "GetByteArrayElements",
        "GetCharArrayElements",
        "GetShortArrayElements",
        "GetIntArrayElements",
        "GetLongArrayElements",
        "GetFloatArrayElements",
        "GetDoubleArrayElements",
        "ReleaseBooleanArrayElements",
        "ReleaseByteArrayElements",
        "ReleaseCharArrayElements",
        "ReleaseShortArrayElements",
        "ReleaseIntArrayElements",
        "ReleaseLongArrayElements",
        "ReleaseFloatArrayElements",
        "ReleaseDoubleArrayElements",
        "GetBooleanArrayRegion",
        "GetByteArrayRegion",
        "GetCharArrayRegion",
        "GetShortArrayRegion",
        "GetIntArrayRegion",
        "GetLongArrayRegion",
        "GetFloatArrayRegion",
        "GetDoubleArrayRegion",
        "SetBooleanArrayRegion",
        "SetByteArrayRegion",
        "SetCharArrayRegion",
        "SetShortArrayRegion",
        "SetIntArrayRegion",
        "SetLongArrayRegion",
        "SetFloatArrayRegion",
        "SetDoubleArrayRegion",
        "RegisterNatives",
        "UnregisterNatives",
        "MonitorEnter",
        "MonitorExit",
        "GetJavaVM",
        "GetStringRegion",
        "GetStringUTFRegion",
        "GetPrimitiveArrayCritical",
        "ReleasePrimitiveArrayCritical",
        "GetStringCritical",
        "ReleaseStringCritical",
        "NewWeakGlobalRef",
        "DeleteWeakGlobalRef",
        "ExceptionCheck",
        "NewDirectByteBuffer",
        "GetDirectBufferAddress",
        "GetDirectBufferCapacity",
        "GetObjectRefType",
    ];
    NAMES
        .get(slot.wrapping_sub(JNI_FIRST) as usize)
        .copied()
        .unwrap_or("?")
}

fn slot_stub(engine: &mut Engine, code_slot: u32) -> Result<u64, Error> {
    let code = engine.alloc_code(8, 4)?;
    engine.write_u32(code, 0xd280_0000 | (code_slot << 5) | 16)?; // movz x16, #槽
    engine.write_u32(code + 4, 0xd65f_03c0)?; // ret
    Ok(code)
}

/// 处理一次 `JNIEnv` 槽调用（参数在 x1..x7）。
/// Native calls and explicit frames return managed local references.
/// Direct host calls outside a frame may borrow stable VM object identities.
pub fn call(engine: &mut Engine, slot: u32) -> Result<(), Error> {
    checked_call(engine, slot, false)
}

/// An attached native thread can invoke JNI without a managed caller.
/// Its returned locals belong to the root frame until deletion or detach.
pub(crate) fn guest_call(engine: &mut Engine, slot: u32) -> Result<(), Error> {
    validate_env(engine)?;
    if matches!(slot, 61..=63) {
        if let Some((object, timed_out)) = engine.scheduler.object_retry(engine.current_tid) {
            monitor_state(engine, None)?;
            return crate::java::monitor::join::resume(engine, object, timed_out);
        }
    }
    if slot == 217 {
        // MonitorEnter already decoded the handle before parking. A global
        // handle may have been deleted by another thread while we waited.
        if let Some(object) = engine.scheduler.monitor_retry() {
            monitor_state(engine, None)?;
            return crate::java::monitor::call(engine, slot, object);
        }
    }
    checked_call(engine, slot, true)
}

fn checked_call(engine: &mut Engine, slot: u32, guest: bool) -> Result<(), Error> {
    // CheckJNI permits a pending exception for MonitorExit but not
    // MonitorEnter. Reject restricted calls before translating handles.
    if matches!(slot, 27 | 31 | 171 | 217) && pending(engine).is_some() {
        return Err(Error::JniContext(format!(
            "JNI {} with pending exception",
            name(slot)
        )));
    }
    match references::call(engine, slot, guest) {
        // ART AllocObject and member lookups return null when
        // EnsureInitialized fails with a pending guest exception.
        Err(Error::UncaughtJavaException { object })
            if matches!(slot, 27 | 33 | 94 | 113 | 144) =>
        {
            raise(engine, object)?;
            engine.set_ret(0)
        }
        result => result,
    }
}

fn dispatch(engine: &mut Engine, slot: u32) -> Result<(), Error> {
    let args = |engine: &Engine, n: u32| engine.arg(n);
    match slot {
        4 => engine.set_ret(VERSION_1_6)?,
        10 | 11 | 32 => crate::java::class_queries::call(engine, slot)?,
        13 => {
            let throwable = engine.arg(0)?;
            if throwable == 0 {
                engine.set_ret(u64::from(u32::MAX))?;
            } else {
                raise(engine, throwable)?;
                engine.set_ret(0)?;
            }
        }
        14 => crate::java::throw_new(engine)?,
        15..=17 | 228 => pending::call(engine, slot)?,
        6 => crate::java::class_queries::find(engine)?,
        27..=30 => crate::java::new_object(engine, slot)?,
        163..=170 | 220 | 221 => engine.string_slot(slot)?,
        34..=93 => crate::java::call_virtual(engine, slot)?,
        114..=143 => crate::java::call_static(engine, slot)?,
        171 => {
            let length = crate::java::array_length(engine, args(engine, 0)?)?;
            engine.set_ret(length as u64)?;
        }
        172..=174 => crate::java::object_array(engine, slot)?,
        175..=182 => crate::java::new_primitive_array(engine, slot)?,
        183..=198 => crate::java::array_elements(engine, slot)?,
        199..=214 => crate::java::array_region(engine, slot)?,
        31 => {
            let class = crate::java::object_class(engine, args(engine, 0)?)?;
            engine.set_ret(class)?;
        }
        33 | 113 => crate::java::lookup_method(engine, slot == 113)?,
        94 | 144 => crate::java::lookup_field(engine, slot == 144)?,
        95..=112 | 145..=162 => crate::java::access_field(engine, slot)?,
        REGISTER_NATIVES => engine.register_natives()?,
        UNREGISTER_NATIVES => crate::java::registration::unregister(engine)?,
        217 | 218 => crate::java::monitor::call(engine, slot, args(engine, 0)?)?,
        219 => {
            engine.write_u64(args(engine, 0)?, engine.jvm)?;
            engine.set_ret(0)?;
        }
        _ => {
            engine.unknown_slots.push(slot);
            return Err(Error::UnsupportedJni(slot));
        }
    }
    Ok(())
}

/// The virtual, nonvirtual and static `Call<Type>Method`, V and A slots.
#[must_use]
pub const fn is_call_family(slot: u32) -> bool {
    matches!(slot, 34..=93 | 114..=143)
}

#[test]
fn call_families_match_the_jni_table_and_exclude_field_and_id_slots() {
    for slot in 0..=JNI_SLOTS {
        assert_eq!(
            is_call_family(slot),
            name(slot).starts_with("Call"),
            "{slot}"
        );
    }
    assert!(!is_call_family(u32::MAX));
}

/// 对象头：`[长度: u64][保留: u64][数据...]`。
pub const OBJ_HEADER: u64 = 16;

/// 仅预留对象地址；运行时映射和清零由 `Engine::new_object` 完成。
pub fn new_object(map: &mut ObjectMap, len: usize) -> Result<u64, Error> {
    map.alloc(len)
}
