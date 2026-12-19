//! Android 16 AbstractCursor.java:533–537 and AbstractWindowedCursor.java:138–145.
use crate::java::constructors::throwable;
use crate::{Engine, Error};

// The adjacent literals in AbstractWindowedCursor have no intervening space.
const STALE: &str = concat!(
    "Attempting to access a closed CursorWindow.",
    "Most probable cause: cursor is deactivated prior to calling this method."
);

// The caller supplies getCount() and the window after any lazy fill.
// AbstractCursor tests the two sentinels, not an arbitrary range.
pub(in crate::java) fn check_position(
    e: &mut Engine,
    position: i32,
    count: i32,
    window: u64,
) -> Result<(), Error> {
    let object = if position == -1 || position == count {
        throwable::cursor_bounds(e, position, count)?
    } else if window == 0 {
        let message = e.intern_utf16_string(&STALE.encode_utf16().collect::<Vec<_>>())?;
        throwable::construct_native(
            e,
            throwable::STALE_DATA,
            throwable::Message::Reference(message),
        )?
    } else {
        return Ok(());
    };
    Err(Error::UncaughtJavaException { object })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::java::{assignability, bootstrap::cursor_window, Key};
    fn failure(
        e: &mut Engine,
        pos: i32,
        count: i32,
        window: u64,
        class: &str,
        expected: &str,
    ) -> u64 {
        let Err(Error::UncaughtJavaException { object }) = check_position(e, pos, count, window)
        else {
            panic!("missing cursor error")
        };
        assert_eq!(e.java_instances.values[&object].class, class);
        let message = throwable::message(e, object).unwrap();
        assert_eq!(
            crate::strings::contents(e, message).unwrap().as_ref(),
            expected.encode_utf16().collect::<Vec<_>>()
        );
        assert!(assignability::reference(e, object, "Ljava/lang/RuntimeException;").unwrap());
        assert_eq!(
            assignability::reference(e, object, "Ljava/lang/IndexOutOfBoundsException;").unwrap(),
            class == throwable::CURSOR_BOUNDS
        );
        assert_eq!(crate::jni::pending(e), None);
        message
    }
    #[test]
    fn bounds_precede_stale_window_and_only_match_cursor_sentinels() {
        let mut e = Engine::new().unwrap();
        crate::jni::start_main(&mut e).unwrap();
        let window = cursor_window::new(&mut e, 0, 4096).unwrap();
        for handle in [0, window] {
            failure(
                &mut e,
                -1,
                3,
                handle,
                throwable::CURSOR_BOUNDS,
                "Index -1 requested, with a size of 3",
            );
            failure(
                &mut e,
                0,
                0,
                handle,
                throwable::CURSOR_BOUNDS,
                "Index 0 requested, with a size of 0",
            );
            failure(
                &mut e,
                2,
                2,
                handle,
                throwable::CURSOR_BOUNDS,
                "Index 2 requested, with a size of 2",
            );
        }
        for position in [-2, 0, 1, 3] {
            check_position(&mut e, position, 2, window).unwrap();
        }
        cursor_window::close(&mut e, window).unwrap();
        let expected="Attempting to access a closed CursorWindow.Most probable cause: cursor is deactivated prior to calling this method.";
        let first = failure(&mut e, 0, 2, 0, throwable::STALE_DATA, expected);
        assert_eq!(
            failure(&mut e, 1, 2, 0, throwable::STALE_DATA, expected),
            first
        );
    }
    #[test]
    fn only_stale_data_has_no_argument_constructor() {
        let e = Engine::new().unwrap();
        for class in [throwable::STALE_DATA, throwable::CURSOR_BOUNDS] {
            let mut key = Key {
                class: class.into(),
                name: "<init>".into(),
                descriptor: "()V".into(),
                is_static: false,
            };
            assert_eq!(
                throwable::declared(&e, &key).unwrap(),
                class == throwable::STALE_DATA
            );
            key.descriptor = "(Ljava/lang/String;)V".into();
            assert!(throwable::declared(&e, &key).unwrap());
        }
    }
}
