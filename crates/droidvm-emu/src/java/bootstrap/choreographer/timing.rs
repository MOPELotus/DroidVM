//! Android 16 Choreographer.java:172–276,334–359,901–905,1280–1286,
//! 1339–1348,1384–1393,1475–1479,1585–1586. Construction only.
use super::{construct, invalid, read, Engine, Error, MemberReference, Operand, OWNER, TY};
use crate::java::{
    arrays,
    bootstrap::{handler, new_default},
    classes,
    constructors::{self, assign},
    instances, system_clock,
    values::Value,
};

const EVENT: &str = "android/view/DisplayEventReceiver$VsyncEventData";
const EVENT_LINE: &str = "android/view/DisplayEventReceiver$VsyncEventData$FrameTimeline";
const FRAME: &str = "android/view/Choreographer$FrameData";
const FRAME_LINE: &str = "android/view/Choreographer$FrameTimeline";
const BUFFER: &str = "android/view/Choreographer$BufferStuffingState";
const HANDLER: &str = "android/view/Choreographer$FrameHandler";
const QUEUE: &str = "android/view/Choreographer$CallbackQueue";
const INFO: &str = "android/graphics/FrameInfo";
const ATOMIC: &str = "Ljava/util/concurrent/atomic/AtomicBoolean;";

impl Engine {
    /// Bind the effective default display rate from `DisplayInfo.getRefreshRate()`
    /// and the resolved `debug.hwui.fps_divisor`. This does not supply vsync events.
    pub fn configure_choreographer_timing(
        &mut self,
        refresh_rate_hz: f32,
        fps_divisor: i32,
    ) -> Result<(), Error> {
        // DisplayInfo.java:766–776 also returns zero if no modes exist.
        if !refresh_rate_hz.is_finite() || refresh_rate_hz.is_sign_negative() {
            return Err(Error::DeviceProfile(
                "invalid Choreographer refresh rate".into(),
            ));
        }
        if self.choreographer_timing.is_some() {
            return Err(Error::DeviceProfile(
                "Choreographer frame timing already bound".into(),
            ));
        }
        self.choreographer_timing = Some((refresh_rate_hz, fps_divisor));
        Ok(())
    }
}

fn reference(e: &mut Engine, id: u64, field: &str, class: &str, value: u64) -> Result<(), Error> {
    assign(
        e,
        id,
        OWNER,
        field,
        &format!("L{class};"),
        Value::Reference(value),
    )
}

fn children(
    e: &mut Engine,
    id: u64,
    owner: &str,
    field: &str,
    class: &str,
    count: i32,
    mut init: impl FnMut(&mut Engine, u64, &str) -> Result<(), Error>,
) -> Result<(), Error> {
    let descriptor = format!("[L{class};");
    let array = arrays::allocate(e, owner, &descriptor, count)?;
    assign(e, id, owner, field, &descriptor, Value::Reference(array))?;
    for i in 0..count {
        let item = construct(e, &[class], &mut init)?;
        arrays::put_reference(e, array, i, item)?;
    }
    Ok(())
}

// DisplayEventReceiver.java:156–217. These initial entries have invalid
// vsync IDs. Their constructor timestamps come from the guest monotonic clock.
fn vsync_data(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[EVENT], |e, id, c| {
        assign(e, id, c, "frameInterval", "J", Value::Long(-1))?;
        assign(e, id, c, "frameTimelinesLength", "I", Value::Int(1))?;
        children(
            e,
            id,
            c,
            "frameTimelines",
            EVENT_LINE,
            7,
            |e, line, owner| {
                let deadline =
                    (system_clock::sample_engine(e, "nanoTime")? as i64).wrapping_add(10_000_000);
                assign(e, line, owner, "vsyncId", "J", Value::Long(-1))?;
                assign(e, line, owner, "deadline", "J", Value::Long(deadline))?;
                assign(
                    e,
                    line,
                    owner,
                    "expectedPresentationTime",
                    "J",
                    Value::Long(deadline.wrapping_add(10_000_000)),
                )
            },
        )
    })
}

fn frame_data(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[FRAME], |e, id, c| {
        children(
            e,
            id,
            c,
            "mFrameTimelines",
            FRAME_LINE,
            7,
            |e, line, owner| {
                for name in [
                    "mVsyncId",
                    "mExpectedPresentationTimeNanos",
                    "mDeadlineNanos",
                ] {
                    assign(e, line, owner, name, "J", Value::Long(-1))?;
                }
                Ok(())
            },
        )
    })
}

fn buffer_state(e: &mut Engine) -> Result<u64, Error> {
    construct(e, &[BUFFER], |e, id, c| {
        let flag = instances::allocate(e, c, ATOMIC)?;
        let ctor = MemberReference {
            owner: ATOMIC.into(),
            name: "<init>".into(),
            descriptor: "(Z)V".into(),
        };
        if !constructors::invoke_with_boolean(e, &ctor, flag, Some(false))? {
            return Err(invalid());
        }
        assign(e, id, c, "isStuffed", ATOMIC, Value::Reference(flag))
    })
}

fn init_fields(e: &mut Engine, id: u64) -> Result<(), Error> {
    let lock = new_default(e, OWNER, "Ljava/lang/Object;")?;
    reference(e, id, "mLock", "java/lang/Object", lock)?;
    assign(e, id, OWNER, "mFPSDivisor", "I", Value::Int(1))?;
    let event = vsync_data(e)?;
    reference(e, id, "mLastVsyncEventData", EVENT, event)?;
    let frame = frame_data(e)?;
    reference(e, id, "mFrameData", FRAME, frame)?;
    let state = buffer_state(e)?;
    reference(e, id, "mBufferStuffingState", BUFFER, state)?;
    // FrameInfo.java:42–44,98–102.
    let info = construct(e, &[INFO], |e, info, c| {
        let array = arrays::allocate(e, c, "[J", 13)?;
        assign(e, info, c, "frameInfo", "[J", Value::Reference(array))
    })?;
    reference(e, id, "mFrameInfo", INFO, info)
}

pub(super) fn new_instance(e: &mut Engine, looper: u64) -> Result<u64, Error> {
    match read(e, "USE_VSYNC", "Z", 3)? {
        Operand::Word(1) => {
            return Err(Error::JavaLinkingUnavailable(
                "Choreographer requires DisplayEventReceiver for vsync".into(),
            ))
        }
        Operand::Word(0) => {}
        _ => return Err(invalid()),
    }
    let (hz, divisor) = e
        .choreographer_timing
        .ok_or_else(|| Error::DeviceProfile("missing Choreographer frame timing".into()))?;
    if e.guest_clock.is_none() {
        return Err(Error::Clock(
            "Choreographer requires the guest monotonic clock".into(),
        ));
    }
    construct(e, &[OWNER], |e, id, c| {
        init_fields(e, id)?;
        reference(e, id, "mLooper", "android/os/Looper", looper)?;
        let handler = construct(e, &["android/os/Handler", HANDLER], |e, h, class| {
            if class == HANDLER {
                assign(e, h, class, "this$0", TY, Value::Reference(id))
            } else {
                handler::init_handler(e, h, looper, false)
            }
        })?;
        reference(e, id, "mHandler", HANDLER, handler)?;
        assign(e, id, c, "mLastFrameTimeNanos", "J", Value::Long(i64::MIN))?;
        // Java promotes the numerator to float before narrowing to long.
        let interval = (1_000_000_000.0_f32 / hz) as i64;
        assign(e, id, c, "mFrameIntervalNanos", "J", Value::Long(interval))?;
        children(e, id, c, "mCallbackQueues", QUEUE, 5, |e, q, owner| {
            assign(e, q, owner, "this$0", TY, Value::Reference(id))
        })?;
        let divisor = divisor.max(1);
        assign(e, id, c, "mFPSDivisor", "I", Value::Int(divisor))?;
        // HardwareRenderer.java:1060–1062, android_graphics_HardwareRenderer.cpp:
        // 870–873, RenderProxy.cpp:509–515. No RenderThread exists in this VM.
        classes::initialize_engine(e, "android/graphics/HardwareRenderer", e.current_tid)?;
        e.rt_animations_enabled = Some(divisor <= 1);
        Ok(())
    })
}
