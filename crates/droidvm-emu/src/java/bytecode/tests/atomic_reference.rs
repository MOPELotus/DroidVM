//! Exercise both virtual invoke encodings including const/4 null.
use super::*;
use crate::java::{atomic, bootstrap};
use crate::Engine;

const OWNER: &str = "Ljava/util/concurrent/atomic/AtomicReference;";

#[test]
fn atomic_reference_reads_and_conditional_updates_share_the_same_volatile_slot() {
    let mut e = Engine::new().unwrap();
    let get = bootstrap_method_source(OWNER, "get", "Ljava/lang/Object;", "L");
    let exchange = bootstrap_method_source(OWNER, "compareAndSet", "Z", "ZLL");
    for (getter, cas, operands) in [(0x106e, 0x306e, 0x0210), (0x0174, 0x0374, 0)] {
        let id = bootstrap::new_default(&mut e, atomic::REFERENCE, OWNER).unwrap();
        let next = e.new_string("published").unwrap();
        let mut get_call = ordinary(
            "(Ljava/lang/Object;)Ljava/lang/Object;",
            1,
            1,
            &[getter, 0, 0, 0x000c, 0x0011],
        );
        get_call.code.as_mut().unwrap().outgoing = 1;
        // v0 = receiver, v1 is overwritten with the DEX null constant, v2 = new value.
        let mut cas_call = ordinary(
            "(Ljava/lang/Object;Ljava/lang/Object;Ljava/lang/Object;)Z",
            3,
            3,
            &[0x0112, cas, 0, operands, 0x000a, 0x000f],
        );
        cas_call.code.as_mut().unwrap().outgoing = 3;
        for (expected, success) in [(0, 1), (next, 0)] {
            let r = Register::Reference(id);
            assert_eq!(
                execute_static("Example", &get_call, Some(&get), &[r], Some(&mut e)).unwrap(),
                Returned::Reference(expected)
            );
            assert_eq!(
                execute_static(
                    "Example",
                    &cas_call,
                    Some(&exchange),
                    &[r, Register::Reference(next), Register::Reference(next)],
                    Some(&mut e)
                )
                .unwrap(),
                Returned::Word(success)
            );
        }
        assert_eq!(atomic::reference_get(&mut e, id).unwrap(), next);
    }
}
