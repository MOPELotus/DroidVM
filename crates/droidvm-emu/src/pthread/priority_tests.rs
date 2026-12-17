//! Per-task nice values follow the creator at clone and expire at native exit.
use super::{nice, start};
use crate::{scheduler::QUANTUM, Engine, Module, RegisterARM64};

fn spawn(e: &mut Engine, routine: u64, arg: u64) -> (u64, u32) {
    let out = e.alloc_data(8, 8).unwrap();
    e.import_stub("pthread_create").unwrap();
    for (index, value) in [out, 0, routine, arg].into_iter().enumerate() {
        e.uc.reg_write(crate::reg_x(index as u32), value).unwrap();
    }
    e.dispatch_host_import("pthread_create").unwrap();
    assert_eq!(e.reg(0).unwrap(), 0);
    let record = e.read_u64(out).unwrap();
    let tid = u32::from_le_bytes(e.read(record + 16, 4).unwrap().try_into().unwrap());
    (record, tid)
}

#[test]
fn nested_children_copy_their_creator_nice_before_first_run() {
    let mut e = Engine::new().unwrap();
    let leader = e.process_id;
    e.pthreads.main_nice = -7;
    let (parent, tid) = spawn(&mut e, 0x4000, 0);
    e.pthreads.main_nice = 9;
    assert_eq!(nice(&e, tid), Some(-7));
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(e.current_tid, tid);
    start(&mut e).unwrap();
    assert_eq!(nice(&e, tid), Some(-7));

    e.pthreads.children.get_mut(&parent).unwrap().nice = 13;
    let (_, nested) = spawn(&mut e, 0x5000, 0);
    e.pthreads.children.get_mut(&parent).unwrap().nice = 3;
    assert_eq!(nice(&e, nested), Some(13));
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    e.scheduler.rotate(&e.uc, &mut e.current_tid).unwrap();
    assert_eq!(e.current_tid, nested);
    start(&mut e).unwrap();
    assert_eq!(nice(&e, leader), Some(9));
    assert_eq!(nice(&e, tid), Some(3));
    assert_eq!(nice(&e, nested), Some(13));
}

#[test]
fn exited_joinable_thread_loses_nice_before_its_record_is_reaped() {
    let mut e = Engine::new().unwrap();
    let flag = e.alloc_data(8, 8).unwrap();
    e.write_u64(flag, 0).unwrap();
    // Store the nonzero argument to signal the parent, then return normally.
    let routine = e.words_stub(&[0xf900_0000, 0xd65f_03c0]).unwrap();
    e.pthreads.main_nice = 6;
    let (record, tid) = spawn(&mut e, routine, flag);
    assert_eq!(nice(&e, tid), Some(6));
    e.uc.reg_write(RegisterARM64::X19, flag).unwrap();
    let base = e
        .words_stub(&[
            0xf940_0269,
            0xb4ff_ffe9, // wait for the child's store
            0xd280_00c0,
            0xf2a0_0020,
            0xd65f_03c0, // return JNI 1.6
        ])
        .unwrap();
    e.export("JNI_OnLoad", base);
    e.run_onload_with_budget(
        &Module {
            name: "priority.so".into(),
            base,
            size: 20,
        },
        QUANTUM * 6,
    )
    .unwrap();
    assert_eq!(e.current_tid, e.process_id);
    assert!(e.pthreads.children[&record].exited);
    assert_eq!(e.read(record + 16, 4).unwrap(), [0; 4]);
    assert_eq!(nice(&e, tid), None);
    assert_eq!(nice(&e, e.process_id), Some(6));
}
