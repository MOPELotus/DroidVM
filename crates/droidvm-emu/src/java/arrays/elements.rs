//! JNI 183..198, Android 16 ART's movable primitive array path.
//! android-16.0.0_r1 runtime/jni/jni_internal.cc:2964-3041. The VM stores
//! array data outside guest memory, so every acquisition is a fresh copy.
//! No pinning, `CheckJNI` guard pages or C++ `new_handler` are emulated.
use super::Contents;
use crate::{heap, Engine, Error};

const DESCRIPTORS: [&str; 8] = ["[Z", "[B", "[C", "[S", "[I", "[J", "[F", "[D"];
const JNI_COMMIT: i32 = 1;
const JNI_ABORT: i32 = 2;

fn abort(reason: &str) -> Error {
    Error::JniContext(format!("JNI abort: {reason}"))
}

pub(crate) fn call(engine: &mut Engine, slot: u32) -> Result<(), Error> {
    let (kind, release) = match slot {
        183..=190 => (slot - 183, false),
        191..=198 => (slot - 191, true),
        _ => return Err(Error::UnsupportedJni(slot)),
    };
    if !release && crate::jni::pending(engine).is_some() {
        return Err(Error::JniContext(
            "JNI array elements acquisition with pending exception".into(),
        ));
    }
    let object = engine.arg(0)?;
    let array = engine
        .java_arrays
        .values
        .get(&object)
        .ok_or_else(|| abort("null or invalid primitive array"))?;
    if array.descriptor != DESCRIPTORS[kind as usize] {
        return Err(abort("primitive array class mismatch"));
    }
    let Contents::Primitive { bytes, .. } = &array.contents else {
        return Err(abort("primitive array storage required"));
    };
    let len = bytes.len();
    let pointer = engine.arg(1)?;
    if release {
        let mode = engine.arg(2)? as i32;
        finish(engine, object, pointer, len, mode)
    } else {
        acquire(engine, object, pointer, len)
    }
}

fn acquire(engine: &mut Engine, object: u64, is_copy: u64, len: usize) -> Result<(), Error> {
    if is_copy != 0 {
        crate::libc_memory::access(engine, is_copy, 1, true)?;
    }
    engine
        .java_arrays
        .element_copies
        .try_reserve(1)
        .map_err(|_| Error::Allocation("JNI array copy registry exhausted".into()))?;
    // ART uses new uint64_t[ceil(len/8)]. Even new[0] returns a live,
    // independently releasable allocation on success.
    let size = (len as u64).next_multiple_of(8);
    let pointer = heap::allocate(engine, size)?
        .ok_or_else(|| Error::Allocation("JNI array copy exceeds guest heap".into()))?;
    let result = (|| {
        if len != 0 {
            let Contents::Primitive { bytes, .. } = &engine.java_arrays.values[&object].contents
            else {
                unreachable!()
            };
            crate::libc_memory::access(engine, pointer, len as u64, true)?;
            engine.uc.mem_write(pointer, bytes)?;
        }
        // Publish only a completed copy. ART's throwing new[] failure
        // path cannot be resumed by this VM.
        if is_copy != 0 {
            engine.write(is_copy, &[1])?;
        }
        engine.set_ret(pointer)
    })();
    if let Err(error) = result {
        heap::release(engine, pointer)?;
        return Err(error);
    }
    engine.java_arrays.element_copies.insert(pointer, object);
    Ok(())
}

fn finish(
    engine: &mut Engine,
    object: u64,
    pointer: u64,
    len: usize,
    mode: i32,
) -> Result<(), Error> {
    // Stricter than unchecked ART: enforce valid release modes (as in
    // CheckJNI) and require an active copy for this exact array. As with
    // native addresses, an old alias and a new copy at the same address
    // for the same object cannot be distinguished after reuse.
    if !matches!(mode, 0 | JNI_COMMIT | JNI_ABORT) {
        return Err(abort("invalid array elements release mode"));
    }
    if engine.java_arrays.element_copies.get(&pointer) != Some(&object) {
        return Err(abort(
            "array elements pointer does not belong to this array",
        ));
    }
    let mut data = Vec::new();
    if mode != JNI_ABORT && len != 0 {
        // Stage a whole snapshot before touching the VM or ending the lease.
        // A later COMMIT on another copy replaces the entire array.
        crate::libc_memory::access(engine, pointer, len as u64, false)?;
        data.try_reserve_exact(len)
            .map_err(|_| Error::Allocation("JNI array writeback staging failed".into()))?;
        data.resize(len, 0);
        engine.uc.mem_read(pointer, &mut data)?;
    }
    if mode != JNI_COMMIT {
        engine.java_arrays.element_copies.remove(&pointer);
        if let Err(error) = heap::release(engine, pointer) {
            engine.java_arrays.element_copies.insert(pointer, object);
            return Err(error);
        }
    }
    if !data.is_empty() {
        let array = engine.java_arrays.values.get_mut(&object).unwrap();
        let Contents::Primitive { bytes, .. } = &mut array.contents else {
            unreachable!()
        };
        *bytes = data;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::arrays::{allocate, primitive_bytes};
    use crate::{jni, RegisterARM64, PAGE};
    use unicorn_engine::{uc_error, unicorn_const::Prot};

    fn invoke(
        engine: &mut Engine,
        slot: u32,
        array: u64,
        pointer: u64,
        mode: u32,
    ) -> Result<u64, Error> {
        engine.uc.reg_write(RegisterARM64::X1, array)?;
        engine.uc.reg_write(RegisterARM64::X2, pointer)?;
        // Only the low 32 bits of a jint are defined on AArch64.
        engine
            .uc
            .reg_write(RegisterARM64::X3, 0xfeed_face_0000_0000 | u64::from(mode))?;
        jni::call(engine, slot)?;
        engine.reg(0)
    }

    #[test]
    fn host_byte_arrays_are_distinct_and_readable_through_jni() {
        let mut e = Engine::new().unwrap();
        for bytes in [&[0, 1, 0x80, 0xff][..], &[]] {
            let array = e.new_byte_array(bytes).unwrap();
            assert_ne!(array, 0);
            assert_ne!(array, e.new_byte_array(bytes).unwrap());
            assert_eq!(
                invoke(&mut e, 171, array, 0, 0).unwrap(),
                bytes.len() as u64
            );
            let copy = invoke(&mut e, 184, array, 0, 0).unwrap();
            assert_ne!(copy, 0);
            if !bytes.is_empty() {
                assert_eq!(e.read(copy, bytes.len()).unwrap(), bytes);
            }
            invoke(&mut e, 192, array, copy, 2).unwrap();
        }
    }

    #[test]
    fn pending_exception_blocks_creation_and_acquisition_but_allows_writeback_and_release() {
        let mut e = Engine::new().unwrap();
        let flag = e.alloc_data(1, 1).unwrap();
        e.write(flag, &[0xcc]).unwrap();
        let original =
            crate::java::constructors::throwable::no_such_method(&mut e, "missing").unwrap();
        for new_slot in 175..=182 {
            let array = invoke(&mut e, new_slot, 1, 0, 0).unwrap();
            let copy = invoke(&mut e, new_slot + 8, array, 0, 0).unwrap();
            e.write(copy, &[1]).unwrap();
            jni::raise(&mut e, original).unwrap();
            let next = e.objects.next;
            e.set_ret(0).unwrap();
            assert!(matches!(
                invoke(&mut e, new_slot, 1, 0, 0),
                Err(Error::JniContext(_))
            ));
            assert!(matches!(
                invoke(&mut e, new_slot + 8, array, flag, 0),
                Err(Error::JniContext(_))
            ));
            assert_eq!(e.reg(0).unwrap(), 0);
            assert_eq!(e.objects.next, next);
            assert_eq!(e.read(flag, 1).unwrap(), [0xcc]);
            assert_eq!(e.java_arrays.element_copies.len(), 1);
            assert_eq!(jni::pending(&e), Some(original));
            invoke(&mut e, new_slot + 16, array, copy, 0).unwrap();
            assert_eq!(primitive_bytes(&e, array).unwrap()[0], 1);
            assert!(e.java_arrays.element_copies.is_empty());
            assert_eq!(jni::pending(&e), Some(original));
            jni::call(&mut e, 17).unwrap();
        }
    }

    #[test]
    fn every_primitive_copy_round_trips_raw_bits_and_writes_one_flag_byte() {
        let mut e = Engine::new().unwrap();
        let flag = e.alloc_data(3, 1).unwrap();
        let payload = [0xa5, 0x80, 0xc1, 0x7f, 0x53, 0x16, 0xf8, 0x7f];
        for (slot, descriptor, width) in [
            (183, "[Z", 1),
            (184, "[B", 1),
            (185, "[C", 2),
            (186, "[S", 2),
            (187, "[I", 4),
            (188, "[J", 8),
            (189, "[F", 4),
            (190, "[D", 8),
        ] {
            let object = allocate(&mut e, "", descriptor, 1).unwrap();
            e.write(flag, &[0xcc; 3]).unwrap();
            let p = invoke(&mut e, slot, object, flag + 1, 0).unwrap();
            assert_ne!(p, 0);
            assert_eq!(p % 8, 0);
            assert_eq!(e.read(flag, 3).unwrap(), [0xcc, 1, 0xcc]);
            assert_eq!(e.read(p, width).unwrap(), vec![0; width]);
            e.write(p, &payload[..width]).unwrap();
            assert_eq!(primitive_bytes(&e, object).unwrap(), vec![0; width]);
            invoke(&mut e, slot + 8, object, p, 0).unwrap();
            assert_eq!(primitive_bytes(&e, object).unwrap(), &payload[..width]);
            let q = invoke(&mut e, slot, object, 0, 0).unwrap();
            assert_eq!(e.read(q, width).unwrap(), payload[..width]);
            invoke(&mut e, slot + 8, object, q, 2).unwrap();
        }
        assert!(e.java_arrays.element_copies.is_empty());
    }

    #[test]
    fn simultaneous_snapshots_commit_repeatedly_and_abort_preserves_the_latest_writeback() {
        let mut e = Engine::new().unwrap();
        let array = allocate(&mut e, "", "[B", 3).unwrap();
        let a = invoke(&mut e, 184, array, 0, 0).unwrap();
        let b = invoke(&mut e, 184, array, 0, 0).unwrap();
        assert_ne!(a, b);
        e.write(a, b"abc").unwrap();
        invoke(&mut e, 192, array, a, 1).unwrap();
        assert_eq!(primitive_bytes(&e, array).unwrap(), b"abc");
        assert_eq!(e.read(b, 3).unwrap(), [0; 3]);
        e.write(a + 1, b"X").unwrap();
        invoke(&mut e, 192, array, a, 1).unwrap();
        assert_eq!(primitive_bytes(&e, array).unwrap(), b"aXc");
        e.write(b + 2, b"Y").unwrap();
        invoke(&mut e, 192, array, b, 0).unwrap();
        assert_eq!(primitive_bytes(&e, array).unwrap(), b"\0\0Y");
        invoke(&mut e, 192, array, a, 2).unwrap();
        assert_eq!(primitive_bytes(&e, array).unwrap(), b"\0\0Y");
        assert!(e.java_arrays.element_copies.is_empty());
    }

    #[test]
    fn empty_snapshots_own_distinct_blocks_until_release_and_protect_against_guest_free() {
        let mut e = Engine::new().unwrap();
        let empty = allocate(&mut e, "", "[J", 0).unwrap();
        let flag = e.alloc_data(1, 1).unwrap();
        let p = invoke(&mut e, 188, empty, flag, 0).unwrap();
        let q = invoke(&mut e, 188, empty, 0, 0).unwrap();
        assert_ne!(p, 0);
        assert_ne!(p, q);
        assert_eq!(e.read(flag, 1).unwrap(), [1]);
        invoke(&mut e, 196, empty, p, 1).unwrap();
        for (name, size) in [
            ("free", 0),
            ("_ZdaPv", 0),
            ("realloc", 0),
            ("realloc", 8),
            ("realloc", 32),
        ] {
            e.set_ret(p).unwrap();
            e.uc.reg_write(RegisterARM64::X1, size).unwrap();
            assert!(matches!(
                heap::call(&mut e, name),
                Err(Error::Allocation(_))
            ));
        }
        invoke(&mut e, 196, empty, p, 0).unwrap();
        let reused = heap::allocate(&mut e, 1).unwrap().unwrap();
        assert_eq!(reused, p);
        assert!(invoke(&mut e, 196, empty, p, 2).is_err());
        heap::release(&mut e, reused).unwrap();
        invoke(&mut e, 196, empty, q, 2).unwrap();
        assert!(e.java_arrays.element_copies.is_empty());
    }

    #[test]
    fn invalid_array_type_pointer_and_mode_never_consume_a_live_copy() {
        let mut e = Engine::new().unwrap();
        let array = allocate(&mut e, "", "[B", 2).unwrap();
        let other = allocate(&mut e, "", "[B", 2).unwrap();
        let boolean = allocate(&mut e, "", "[Z", 2).unwrap();
        let nested = allocate(&mut e, "", "[[B", 2).unwrap();
        for bad in [0, boolean, nested] {
            assert!(matches!(
                invoke(&mut e, 184, bad, u64::MAX, 0),
                Err(Error::JniContext(_))
            ));
        }
        assert!(invoke(&mut e, 184, array, u64::MAX, 0).is_err());
        assert!(e.java_arrays.element_copies.is_empty());
        let p = invoke(&mut e, 184, array, 0, 0).unwrap();
        e.write(p, b"ok").unwrap();
        for (slot, object, pointer, mode) in [
            (191, array, p, 0),
            (192, 0, p, 0),
            (192, other, p, 0),
            (192, array, 0, 0),
            (192, array, p + 1, 2),
            (192, array, p, 3),
            (192, array, p, u32::MAX),
        ] {
            assert!(matches!(
                invoke(&mut e, slot, object, pointer, mode),
                Err(Error::JniContext(_))
            ));
            assert_eq!(primitive_bytes(&e, array).unwrap(), &[0; 2]);
            assert_eq!(primitive_bytes(&e, other).unwrap(), &[0; 2]);
            assert!(e.java_arrays.owns_elements(p));
        }
        invoke(&mut e, 192, array, p, 0).unwrap();
        assert_eq!(primitive_bytes(&e, array).unwrap(), b"ok");
        assert!(invoke(&mut e, 192, array, p, 0).is_err());
    }

    #[test]
    fn cross_page_faults_do_not_publish_or_partially_write_back_a_copy() {
        let mut e = Engine::new().unwrap();
        let len = PAGE as usize + 1;
        let array = allocate(&mut e, "", "[B", len as i32).unwrap();
        let flag = e.alloc_data(1, 1).unwrap();
        let p = invoke(&mut e, 184, array, 0, 0).unwrap();
        e.write(p, &vec![0xcc; len]).unwrap();
        e.uc.mem_protect(p + PAGE, PAGE, Prot::WRITE).unwrap();
        for mode in [0, 1] {
            assert!(matches!(
                invoke(&mut e, 192, array, p, mode),
                Err(Error::Unicorn(uc_error::READ_PROT))
            ));
            assert_eq!(primitive_bytes(&e, array).unwrap(), vec![0; len]);
            assert!(e.java_arrays.owns_elements(p));
        }
        // ABORT does not require a readable buffer.
        invoke(&mut e, 192, array, p, 2).unwrap();
        e.uc.mem_protect(p + PAGE, PAGE, Prot::READ).unwrap();
        e.write(flag, &[0x7b]).unwrap();
        assert!(matches!(
            invoke(&mut e, 184, array, flag, 0),
            Err(Error::Unicorn(uc_error::WRITE_PROT))
        ));
        assert_eq!(e.read(flag, 1).unwrap(), [0x7b]);
        assert!(e.java_arrays.element_copies.is_empty());
        e.uc.mem_protect(p + PAGE, PAGE, Prot::READ | Prot::WRITE)
            .unwrap();
        let q = invoke(&mut e, 184, array, flag, 0).unwrap();
        assert_eq!(q, p);
        invoke(&mut e, 192, array, q, 0).unwrap();
        assert_eq!(primitive_bytes(&e, array).unwrap(), vec![0; len]);
    }
}
