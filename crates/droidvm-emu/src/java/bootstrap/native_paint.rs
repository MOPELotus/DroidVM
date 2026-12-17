//! Android 16 Paint.java:80–84,700–711 and jni/Paint.cpp:91–100.
//! Each handle identifies one pre-render Paint state in this engine.
use super::class_value::store;
use crate::java::{classes, constructors::assign, fields::Operand, values::Value};
use crate::{Engine, Error};
use std::collections::HashMap;

const HOLDER: &str = "android/graphics/Paint$NoImagePreloadHolder";
const PAINT: &str = "android/graphics/Paint";
const REG: &str = "Llibcore/util/NativeAllocationRegistry;";
const DESTROY: u64 = 0x001f_0000_0000_0000;

#[derive(Clone, Debug, Default)]
pub(in crate::java) struct Store {
    next: u64,
    values: HashMap<u64, State>,
}

#[derive(Clone, Debug)]
struct State {
    runner: u64,
    flags: u32,
    locale: i32,
    default_family: bool,
    size: f32,
}

fn invalid() -> Error {
    Error::InvalidJavaObject("invalid Paint allocation".into())
}

pub(super) fn initialize(e: &mut Engine) -> Result<(), Error> {
    let registry = e.new_malloced_registry(DESTROY)?;
    store(e, HOLDER, "sRegistry", REG, Operand::Reference(registry))
}

pub(in crate::java) fn allocate(e: &mut Engine, paint: u64) -> Result<u64, Error> {
    let slot = (PAINT.into(), "mNativePaint".into(), "J".into());
    if e.java_instances
        .values
        .get(&paint)
        .and_then(|o| o.fields.get(&slot))
        != Some(&Value::Long(0))
    {
        return Err(invalid());
    }
    let next = e.java_methods.paints.next + 1;
    if next >= 1 << 48 {
        return Err(invalid());
    }
    let handle = DESTROY | next;
    assign(
        e,
        paint,
        PAINT,
        "mNativePaint",
        "J",
        Value::Long(handle as i64),
    )?;
    let registration = (|| {
        classes::initialize_engine(e, HOLDER, e.current_tid)?;
        let Value::Reference(registry) =
            e.java_methods.classes[HOLDER].fields[&("sRegistry".into(), REG.into())]
        else {
            return Err(invalid());
        };
        e.track_native_allocation(registry, paint, handle)
    })();
    let runner = match registration {
        Ok(runner) => runner,
        Err(error) => {
            assign(e, paint, PAINT, "mNativePaint", "J", Value::Long(0))?;
            return Err(error);
        }
    };
    e.java_methods.paints.next = next;
    // PaintImpl.cpp:22–33, SkFont.cpp:42,68 and SkPaintDefaults.h:19–21.
    e.java_methods.paints.values.insert(
        handle,
        State {
            runner,
            flags: 0,
            locale: 0,
            default_family: true,
            size: 12.0,
        },
    );
    Ok(handle)
}

// Undo a registered allocation if a later step of guest construction fails.
pub(in crate::java) fn release(e: &mut Engine, paint: u64, handle: u64) -> Result<(), Error> {
    let slot = (PAINT.into(), "mNativePaint".into(), "J".into());
    if e.java_instances
        .values
        .get(&paint)
        .and_then(|o| o.fields.get(&slot))
        != Some(&Value::Long(handle as i64))
    {
        return Err(invalid());
    }
    let runner = state(e, handle)?.runner;
    if !e.release_native_allocation(runner, |free, ptr| {
        if (free, ptr) == (DESTROY, handle) {
            Ok(())
        } else {
            Err(invalid())
        }
    })? {
        return Err(invalid());
    }
    e.java_methods.paints.values.remove(&handle);
    assign(e, paint, PAINT, "mNativePaint", "J", Value::Long(0))
}

fn state(e: &mut Engine, handle: u64) -> Result<&mut State, Error> {
    e.java_methods
        .paints
        .values
        .get_mut(&handle)
        .ok_or_else(invalid)
}

// PaintImpl.cpp:129–148,208–224 ignores the unused 0x200 and high bits.
pub(in crate::java) fn set_flags(e: &mut Engine, handle: u64, flags: u32) -> Result<(), Error> {
    state(e, handle)?.flags = flags & 0x7dff;
    Ok(())
}

pub(in crate::java) fn set_locale(
    e: &mut Engine,
    handle: u64,
    locale_id: i32,
) -> Result<(), Error> {
    state(e, handle)?.locale = locale_id;
    Ok(())
}

// Paint.java:1927–1949. Change 279646685 uses the bound target SDK in
// this single-package environment without compatibility overrides.
pub(in crate::java) fn reset_elegant_text_height(e: &mut Engine, handle: u64) -> Result<(), Error> {
    let target = e
        .java_methods
        .archive
        .as_ref()
        .ok_or_else(|| Error::DeviceProfile("missing Paint target SDK".into()))?
        .application_version()?
        .target_sdk;
    state(e, handle)?.default_family = target < 35;
    Ok(())
}

// jni/Paint.cpp:997–1005, SkFont.cpp:129–131. Ignore NaN and negatives.
pub(in crate::java) fn set_text_size(e: &mut Engine, handle: u64, size: f32) -> Result<(), Error> {
    let paint = state(e, handle)?;
    if size >= 0.0 {
        paint.size = if size == 0.0 { 0.0 } else { size };
    }
    Ok(())
}

pub(in crate::java) fn text_size(e: &Engine, handle: u64) -> Result<f32, Error> {
    e.java_methods
        .paints
        .values
        .get(&handle)
        .map(|s| s.size)
        .ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pending(e: &mut Engine) -> u64 {
        crate::java::instances::allocate(e, PAINT, "Landroid/graphics/Paint;").unwrap()
    }

    #[test]
    fn paint_storage_is_local_and_retains_the_last_valid_size() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let a = pending(&mut e);
        let b = pending(&mut e);
        let first = allocate(&mut e, a).unwrap();
        let second = allocate(&mut e, b).unwrap();
        assert_ne!(first, second);
        assert!(allocate(&mut e, a).is_err());
        assert!(set_flags(&mut e, DESTROY, 1).is_err());
        set_flags(&mut e, first, u32::MAX).unwrap();
        set_locale(&mut e, first, 7).unwrap();
        assert!(reset_elegant_text_height(&mut e, first).is_err());
        let entry = &e.java_methods.paints.values[&first];
        assert_eq!((entry.flags, entry.locale), (0x7dff, 7));
        assert!(entry.default_family);
        for size in [10.0, -1.0, f32::NAN] {
            set_text_size(&mut e, first, size).unwrap();
            assert_eq!(text_size(&e, first).unwrap().to_bits(), 10f32.to_bits());
        }
        set_text_size(&mut e, first, -0.0).unwrap();
        assert_eq!(text_size(&e, first).unwrap().to_bits(), 0);
        assert_eq!(text_size(&e, second).unwrap().to_bits(), 12f32.to_bits());
        assert_eq!(e.registered_native_bytes(), 0);
        assert!(release(&mut e, b, first).is_err());
        release(&mut e, a, first).unwrap();
        assert!(text_size(&e, first).is_err());
        assert!(release(&mut e, a, first).is_err());
        assert_ne!(allocate(&mut e, a).unwrap(), first);
    }

    #[test]
    fn failed_registration_does_not_publish_a_handle() {
        let mut e = Engine::new().unwrap();
        e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
            .unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let paint = pending(&mut e);
        e.java_methods.malloc_allocation_count = 63;
        assert!(
            matches!(allocate(&mut e,paint),Err(Error::JavaLinkingUnavailable(reason)) if reason=="ART malloc pressure check")
        );
        assert_eq!(
            e.java_instances.values[&paint].fields
                [&(PAINT.into(), "mNativePaint".into(), "J".into())],
            Value::Long(0)
        );
        assert!(e.java_methods.paints.values.is_empty());
        assert_eq!(e.java_methods.paints.next, 0);
    }
}
