//! ART `Thread::CreateInternalStackTrace` on `AArch64`. The VM keeps opaque
//! method identities independent of JNI ID publication and host addresses.
use super::{arrays, THROWABLE};
use crate::java::assignability;
use crate::{Engine, Error};

pub(super) fn capture(e: &mut Engine) -> Result<u64, Error> {
    let mut frames = e.java_methods.frames.clone();
    while let Some((method, _)) = frames.last() {
        if !assignability::subtype(e, &method.class, THROWABLE)? {
            break;
        }
        frames.pop();
    }
    pack(e, frames)
}
pub(super) fn pack(e: &mut Engine, frames: Vec<(crate::java::Key, usize)>) -> Result<u64, Error> {
    // The interpreter limits the total depth to 128. ART keeps all method
    // slots before all dex PCs, with the most recent frame first.
    let depth =
        i32::try_from(frames.len()).map_err(|_| Error::Allocation("DEX trace depth".into()))?;
    let trace = arrays::allocate(e, THROWABLE, "[Ljava/lang/Object;", depth + 1)?;
    let data = arrays::allocate(e, THROWABLE, "[J", depth * 2)?;
    arrays::put_reference(e, trace, 0, data)?;
    for (index, (key, pc)) in (0..depth).zip(frames.into_iter().rev()) {
        let class = e.intern_class(&key.class)?;
        let id = e.java_methods.method_identity(key);
        arrays::put_element(e, data, index, "[J", &id.to_le_bytes())?;
        arrays::put_element(e, data, depth + index, "[J", &(pc as u64).to_le_bytes())?;
        arrays::put_reference(e, trace, index + 1, class)?;
    }
    Ok(trace)
}

#[test]
fn only_leading_throwable_frames_are_skipped_and_pc_slots_follow_methods() {
    let mut e = Engine::new().unwrap();
    let frame = |owner: &str, pc| {
        (
            crate::java::Key {
                class: owner.into(),
                name: "work".into(),
                descriptor: "()V".into(),
                is_static: false,
            },
            pc,
        )
    };
    let outer = frame("java/lang/Throwable", 7);
    let inner = frame("java/lang/Object", 23);
    e.java_methods.frames = vec![outer.clone(), inner.clone(), frame("java/lang/Error", 4)];
    let trace = capture(&mut e).unwrap();
    assert_eq!(arrays::length(&e, trace).unwrap(), 3);
    for (slot, class) in [(1, "java/lang/Object"), (2, THROWABLE)] {
        assert_eq!(
            arrays::get_reference(&e, trace, slot).unwrap(),
            e.classes[class]
        );
    }
    let data = arrays::get_reference(&e, trace, 0).unwrap();
    assert_eq!(arrays::length(&e, data).unwrap(), 4);
    let ids = &e.java_methods.trace_ids;
    assert_ne!(ids[&inner.0], ids[&outer.0]);
    for (index, expected) in (0..4).zip([ids[&inner.0], ids[&outer.0], 23, 7]) {
        assert_eq!(
            arrays::element(&e, data, index).unwrap(),
            ("[J", expected.to_le_bytes().as_slice())
        );
    }
    assert_eq!(ids.len(), 2);
    assert_eq!(e.java_methods.frames.len(), 3);
}
