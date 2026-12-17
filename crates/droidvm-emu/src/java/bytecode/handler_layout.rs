//! DEX exception boundaries for Android 16. See ART `android-16.0.0_r1`
//! `runtime/verifier/method_verifier.cc`, `ScanTryCatchBlocks` and `HandleMoveException`.
//! The DEX parser checks byte offsets. Here PCs are 16-bit code-unit indices.
use super::branches::Layout;
use droidvm_apk::dex::Code;
use std::collections::HashSet;

type Invalid = (usize, &'static str);

pub(super) fn validate(code: &Code, layout: &Layout) -> Result<(), Invalid> {
    let mut exception_entries = HashSet::new();
    if let Some(table) = &code.exceptions {
        if code.tries == 0 || usize::from(code.tries) != table.ranges.len() {
            return Err((0, "try count differs from exception table"));
        }
        let mut previous_end = 0;
        for range in &table.ranges {
            let start = range.start as usize;
            let end = range.end as usize;
            if start < previous_end || start >= end {
                return Err((start, "empty, overlapping or unordered try range"));
            }
            if !layout.is_instruction(start) {
                return Err((start, "try start is not an instruction"));
            }
            // The exclusive end may be the first unit of a payload or the
            // end of the method. Neither can serve as a handler entry.
            if !layout.is_boundary(end) {
                return Err((end, "try end is not a code boundary"));
            }
            if range.handler >= table.handlers.len() {
                return Err((start, "try range refers to missing handler"));
            }
            previous_end = end;
        }

        // Iterate over the table itself. Ranges can share a handler list,
        // and even unreferenced lists must have valid target addresses.
        for handler in &table.handlers {
            if handler.typed.is_empty() && handler.catch_all.is_none() {
                return Err((0, "empty exception handler list"));
            }
            let typed = handler.typed.iter().map(|(_, target)| *target);
            for target in typed.chain(handler.catch_all) {
                let pc = target as usize;
                if !layout.is_instruction(pc) {
                    return Err((pc, "exception handler is not an instruction"));
                }
                match code.units[pc] as u8 {
                    0x0a..=0x0c => return Err((pc, "exception handler begins with move-result")),
                    0x0d => {
                        exception_entries
                            .try_reserve(1)
                            .map_err(|_| (pc, "cannot allocate exception entry set"))?;
                        exception_entries.insert(pc);
                    }
                    _ => {} // A handler may ignore its exception.
                }
            }
        }
    } else if code.tries != 0 {
        return Err((0, "missing exception table"));
    }

    // Only true opcodes count. Both literals and payload data may contain
    // 0x0d. Ordinary branches and actual fallthrough are checked separately.
    for (pc, &unit) in code.units.iter().enumerate() {
        if unit as u8 != 0x0d || !layout.is_instruction(pc) {
            continue;
        }
        if pc == 0 || !exception_entries.contains(&pc) {
            return Err((pc, "move-exception outside exception handler entry"));
        }
        if unit >> 8 >= code.registers {
            return Err((pc, "move-exception destination out of bounds"));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use droidvm_apk::dex::{ExceptionTable, Handler, TryRange};

    fn range(start: u32, end: u32) -> TryRange {
        TryRange {
            start,
            end,
            handler: 0,
        }
    }

    fn method(units: &[u16], ranges: Vec<TryRange>, target: u32) -> Code {
        Code {
            registers: 1,
            incoming: 0,
            outgoing: 0,
            tries: ranges.len() as u16,
            units: units.to_vec(),
            exceptions: Some(ExceptionTable {
                ranges,
                handlers: vec![Handler {
                    typed: Vec::new(),
                    catch_all: Some(target),
                }],
            }),
        }
    }

    fn check(code: &Code) -> Result<(), Invalid> {
        validate(code, &Layout::decode(&code.units)?)
    }

    #[test]
    fn adjacent_ranges_share_handlers_and_can_end_at_method_end() {
        let mut code = method(
            &[0x13, 0x0d, 0x0e, 0x0d, 0x0e],
            vec![range(0, 2), range(2, 3), range(3, 5)],
            3,
        );
        let handler = &mut code.exceptions.as_mut().unwrap().handlers[0];
        handler.typed = vec![
            ("Ljava/lang/RuntimeException;".into(), 3),
            ("Ljava/lang/Exception;".into(), 4),
        ];
        check(&code).unwrap();
        code.exceptions.as_mut().unwrap().handlers[0].catch_all = None;
        check(&code).unwrap();
    }

    #[test]
    fn payload_is_an_exclusive_end_but_not_a_start_or_handler() {
        // return-void; return-void; array payload containing opcode-like bytes.
        let units = [0x0e, 0x0e, 0x0300, 2, 1, 0, 0x0d];
        check(&method(&units, vec![range(0, 2)], 1)).unwrap();
        for target in [2, 3, 6, 7, u32::MAX] {
            let code = method(&units, vec![range(0, 2)], target);
            assert_eq!(check(&code).unwrap_err().0, target as usize);
        }
        assert!(check(&method(&units, vec![range(2, 7)], 1)).is_err());
        assert!(check(&method(&units, vec![range(0, 4)], 1)).is_err());
    }

    #[test]
    fn ranges_must_be_ordered_nonempty_and_whole() {
        let units = [0x13, 0x0d, 0x0e, 0x0e];
        for ranges in [
            vec![range(0, 0)],
            vec![range(2, 1)],
            vec![range(1, 2)],
            vec![range(0, 1)],
            vec![range(0, 5)],
            vec![range(0, 3), range(2, 4)],
            vec![range(3, 4), range(0, 2)],
        ] {
            assert!(check(&method(&units, ranges, 3)).is_err());
        }
    }

    #[test]
    fn every_handler_target_is_checked_including_unused_and_typed_lists() {
        for forbidden in [0x0a, 0x0b, 0x0c] {
            let code = method(&[0x0e, forbidden, 0x0e], vec![range(0, 1)], 1);
            assert_eq!(check(&code).unwrap_err().0, 1);
        }
        let mut code = method(&[0x13, 0, 0x0e], vec![range(0, 2)], 2);
        code.exceptions.as_mut().unwrap().handlers.push(Handler {
            typed: vec![("Ljava/lang/Exception;".into(), 1)],
            catch_all: Some(2),
        });
        assert_eq!(check(&code).unwrap_err().0, 1);
    }

    #[test]
    fn exception_destination_requires_an_actual_entry_and_valid_register() {
        for (units, target, bad) in [
            ([0x0d, 0x0e, 0x0e], 0, 0),
            ([0x0e, 0x0d, 0x0e], 2, 1),
            ([0x0e, 0x010d, 0x0e], 1, 1),
        ] {
            assert_eq!(
                check(&method(&units, vec![range(0, 1)], target))
                    .unwrap_err()
                    .0,
                bad
            );
        }
        let mut code = method(&[0x0e, 0x0d, 0x0e], vec![range(0, 1)], 1);
        code.exceptions = None;
        code.tries = 0;
        assert_eq!(check(&code).unwrap_err().0, 1);
        code.units = vec![0x13, 0x0d, 0x0e];
        check(&code).unwrap();
    }

    #[test]
    fn ordinary_branch_can_enter_a_handler_that_ignores_the_exception() {
        let code = method(&[0x0128, 0x0e], vec![range(0, 1)], 1);
        check(&code).unwrap();
        let code = method(&[0x0128, 0x0d, 0x0e], vec![range(0, 1)], 1);
        assert_eq!(check(&code).unwrap_err().0, 0);
    }

    #[test]
    fn malformed_table_links_are_rejected() {
        let mut code = method(&[0x0e], vec![range(0, 1)], 0);
        code.tries = 0;
        assert!(check(&code).is_err());
        code.tries = 2;
        assert!(check(&code).is_err());
        code.tries = 1;
        code.exceptions.as_mut().unwrap().ranges[0].handler = 1;
        assert!(check(&code).is_err());
        code.exceptions.as_mut().unwrap().ranges[0].handler = 0;
        code.exceptions.as_mut().unwrap().handlers[0].catch_all = None;
        assert!(check(&code).is_err());
        code.exceptions = None;
        assert!(check(&code).is_err());
    }
}
