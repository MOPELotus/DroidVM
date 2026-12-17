// Android 16 Thread.java:1623–1701, using an AArch64 CallVoidMethod entry.
// Joining the main thread from itself can only return by timeout or exception.
use crate::{jni, scheduler::QUANTUM, Engine, Error, Module, RegisterARM64};

fn call(e: &mut Engine, slot: u32, receiver: u64, second: u64, third: u64) -> u64 {
    let env = jni::install_env(e).unwrap().0;
    e.set_ret(env).unwrap();
    e.uc.reg_write(RegisterARM64::X1, receiver).unwrap();
    e.uc.reg_write(RegisterARM64::X2, second).unwrap();
    e.uc.reg_write(RegisterARM64::X3, third).unwrap();
    jni::call(e, slot).unwrap();
    e.reg(0).unwrap()
}

fn method(e: &mut Engine, name: &str, descriptor: &str) -> u64 {
    let class = e.intern_class("java/lang/Thread").unwrap();
    let [name, sig] = [name, descriptor].map(|text| {
        let s = format!("{text}\0");
        let p = e.alloc_data(s.len() as u64, 8).unwrap();
        e.write(p, s.as_bytes()).unwrap();
        p
    });
    let id = call(e, 33, class, name, sig);
    assert_ne!(id, 0);
    assert_eq!(jni::pending(e), None);
    id
}

fn invoke(code: &mut Vec<u32>, slot: u32) {
    code.extend([
        0xaa13_03e0,                // mov x0,x19 (env)
        0xf940_0009,                // ldr x9,[x0]
        0xf940_0129 | (slot << 10), // ldr x9,[x9,#slot*8]
        0xd63f_0120,                // blr x9
    ]);
}

struct Guest {
    entry: Module,
    target: u64,
    alive: u64,
    millis: u64,
    nanos: u64,
}

impl Guest {
    fn new(e: &mut Engine) -> Self {
        let main = jni::start_main(e).unwrap();
        let target = call(e, 21, main, 0, 0);
        assert_eq!(jni::resolve_reference(e, target).unwrap(), main);
        let alive = method(e, "isAlive", "()Z");
        let millis = method(e, "join", "(J)V");
        let nanos = method(e, "join", "(JI)V");
        assert_ne!(millis, nanos);

        let mut code = vec![
            0xa9bf_7bfd, // save fp/lr
            0xaa14_03e1, // mov x1,x20 (global Thread)
            0xaa15_03e2, // mov x2,x21 (method)
            0xaa16_03e3, // mov x3,x22 (long)
            0xaa17_03e4, // mov x4,x23 (int in low word)
        ];
        invoke(&mut code, 61);
        invoke(&mut code, 228); // ExceptionCheck
        code.push(0x2a00_03f8); // mov w24,w0
        invoke(&mut code, 16); // ExceptionDescribe preserves the pending root
        code.extend([0x5280_00c0, 0x72a0_0020, 0xa8c1_7bfd, 0xd65f_03c0]);
        let base = e.words_stub(&code).unwrap();
        e.export("JNI_OnLoad", base);
        let entry = Module {
            name: "thread-join.so".into(),
            base,
            size: code.len() as u64 * 4,
        };
        Self {
            entry,
            target,
            alive,
            millis,
            nanos,
        }
    }

    fn run(&self, e: &mut Engine, ms: i64, ns: Option<i32>) -> Result<(), Error> {
        assert_eq!(call(e, 37, self.target, self.alive, 0), 1);
        let env = jni::install_env(e).unwrap().0;
        for (reg, value) in [
            (19, env),
            (20, self.target),
            (
                21,
                if ns.is_some() {
                    self.nanos
                } else {
                    self.millis
                },
            ),
            (22, ms as u64),
            (
                23,
                0xa5a5_a5a5_0000_0000 | u64::from(ns.unwrap_or(-1) as u32),
            ),
            (24, u64::MAX),
        ] {
            e.uc.reg_write(crate::reg_x(reg), value).unwrap();
        }
        let result = e.run_onload_with_budget(&self.entry, QUANTUM);
        assert_eq!(e.current_tid, e.process_id);
        assert!(!e.scheduler.has_timers());
        assert!(!e.scheduler.has_ready());
        assert!(!e.scheduler.is_blocked(e.process_id));
        assert!(!e.scheduler.waiting_for_monitor(e.process_id));
        assert_eq!(e.scheduler.object_retry(e.process_id), None);
        if matches!(result, Err(Error::Clock(_))) {
            assert_eq!(e.reg(24).unwrap(), u64::MAX);
        } else {
            assert_eq!(e.reg(24).unwrap(), u64::from(jni::pending(e).is_some()));
        }
        result
    }
}

#[cfg(target_os = "linux")]
#[test]
fn timed_self_join_rounds_nanos_and_releases_after_frozen_clock_error() {
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    let g = Guest::new(&mut e);
    for (ms, ns, minimum_ms) in [
        (2, None, 2),
        (0, Some(1), 1),
        (1, Some(500_000), 2),
        (1, Some(999_999), 2),
        (1, None, 1),
    ] {
        let before = crate::cond_deadline::now().unwrap();
        assert!(
            matches!(g.run(&mut e, ms, ns),Err(Error::Clock(message)) if message.contains("Thread.join"))
        );
        let elapsed = crate::cond_deadline::now().unwrap() - before;
        assert!(
            elapsed >= i128::from(minimum_ms) * 1_000_000,
            "ms={ms} ns={ns:?}"
        );
        assert_eq!(jni::pending(&e), None);
        assert_eq!(call(&mut e, 37, g.target, g.alive, 0), 1);
    }
    assert_eq!(crate::stdio::captured_stderr(&e), b"");
}

#[test]
fn invalid_join_arguments_and_rounding_overflow_raise_without_parking() {
    let mut e = Engine::new().unwrap();
    e.configure_clock(std::time::Duration::ZERO, std::time::Duration::ZERO)
        .unwrap();
    let g = Guest::new(&mut e);
    let negative = "timeout value is negative";
    let range = "nanosecond timeout value out of range";
    for (ms, ns, message) in [
        (i64::MIN, None, negative),
        (-1, Some(-1), negative),
        (0, Some(-1), range),
        (1, Some(1_000_000), range),
        (i64::MAX, Some(500_000), negative),
    ] {
        let start = crate::stdio::captured_stderr(&e).len();
        let result = g.run(&mut e, ms, ns);
        assert!(
            matches!(result,Err(Error::UncaughtJavaException{object}) if jni::pending(&e)==Some(object))
        );
        assert_eq!(
            e.pending_exception_class(),
            Some("java/lang/IllegalArgumentException")
        );
        let expected = format!("java.lang.IllegalArgumentException: {message}\n");
        assert_eq!(
            &crate::stdio::captured_stderr(&e)[start..],
            expected.as_bytes()
        );
        call(&mut e, 17, 0, 0, 0);
        assert_eq!(jni::pending(&e), None);
    }
    #[cfg(target_os = "linux")]
    assert!(
        matches!(g.run(&mut e, 1, None),Err(Error::Clock(message)) if message.contains("Thread.join"))
    );
}

#[test]
fn unconfigured_join_reads_the_clock_after_nanos_validation_before_millis_validation() {
    let mut e = Engine::new().unwrap();
    let g = Guest::new(&mut e);
    for ms in [-1, 0, 1] {
        assert!(
            matches!(g.run(&mut e, ms, None), Err(Error::Clock(message)) if message.contains("configure_clock"))
        );
        assert_eq!(jni::pending(&e), None);
    }
    assert!(matches!(
        g.run(&mut e, 0, Some(-1)),
        Err(Error::UncaughtJavaException { .. })
    ));
    assert_eq!(
        e.pending_exception_class(),
        Some("java/lang/IllegalArgumentException")
    );
}
