//! Standard DEX `debug_info_item` positions used by Android 16 stack traces.
use super::{exceptions::sleb, invalid, ApkError, Dex, MemberKind};

impl Dex<'_> {
    /// Look up a DEX PC (in 16-bit code units) in a method of e.g. `Ltest/Example;`.
    /// Missing declarations, code or line mappings return `None`. A line may
    /// have no source file. An out-of-range PC in a concrete method is invalid.
    pub fn source_position(
        &self,
        owner: &str,
        name: &str,
        descriptor: &str,
        pc: u32,
    ) -> Result<Option<(Option<String>, i32)>, ApkError> {
        for index in 0..self.class_count() {
            let (class, owner_id, class_name) = self.class_header(index)?;
            if class_name != owner {
                continue;
            }
            let mut code = None;
            let data = self.u32(class + 24)? as usize;
            self.visit_members(owner_id, data, |entry, _, kind| {
                if let MemberKind::Method { code_offset } = kind {
                    if self.string(self.u32(entry + 4)? as usize)? == name
                        && self.prototype(self.u16(entry + 2)? as usize)? == descriptor
                    {
                        if code.is_some() {
                            return Err(invalid());
                        }
                        code = Some(code_offset);
                    }
                }
                Ok(())
            })?;
            let Some(offset) = code.filter(|&n| n != 0) else {
                return Ok(None);
            };
            // ART Thread::CreateStackTraceElement uses the declaring class,
            // even if a DBG_SET_FILE changes the debugger's current file.
            let file = self.u32(class + 16)?;
            let source = (file != u32::MAX)
                .then(|| self.string(file as usize))
                .transpose()?;
            let units = self.code_bytes(offset)?.len() / 2;
            if pc as usize >= units {
                return Err(invalid());
            }
            let debug = self.u32(offset + 8)? as usize;
            if debug == 0 {
                return Ok(None);
            }
            if debug < 112 || (offset..offset + 16 + units * 2).contains(&debug) {
                return Err(invalid());
            }
            let line = self.debug_line(debug, self.u16(offset)?, units as u32, pc)?;
            return Ok(line.map(|n| (source, n)));
        }
        Ok(None)
    }

    fn debug_line(
        &self,
        mut cursor: usize,
        registers: u16,
        units: u32,
        pc: u32,
    ) -> Result<Option<i32>, ApkError> {
        // Debug names and types use uleb128p1. Zero is NO_INDEX.
        let read_index = |at: &mut usize, table: usize| -> Result<(), ApkError> {
            if self.uleb(at)? as usize > self.tables[table].0 {
                return Err(invalid());
            }
            Ok(())
        };
        let mut line = i32::try_from(self.uleb(&mut cursor)?).map_err(|_| invalid())?;
        let params = self.uleb(&mut cursor)?;
        if params > 65_536 {
            return Err(invalid());
        }
        for _ in 0..params {
            read_index(&mut cursor, 0)?;
        }
        let mut address = 0_u32;
        let mut result = None;
        let mut exact = false;
        loop {
            let opcode = self.slice(cursor, 1)?[0];
            cursor += 1;
            match opcode {
                0 => return Ok(result.filter(|&n| n != -1)), // ART no-line sentinel.
                1 => {
                    address = address
                        .checked_add(self.uleb(&mut cursor)?)
                        .ok_or_else(invalid)?;
                    // Locals can end just beyond the final instruction.
                    if address > units {
                        return Err(invalid());
                    }
                }
                2 => {
                    line = line
                        .checked_add(sleb(self, &mut cursor)?)
                        .ok_or_else(invalid)?;
                }
                3..=6 => {
                    if self.uleb(&mut cursor)? >= u32::from(registers) {
                        return Err(invalid());
                    }
                    if opcode <= 4 {
                        // DBG_START_LOCAL[_EXTENDED]
                        read_index(&mut cursor, 0)?;
                        read_index(&mut cursor, 1)?;
                        if opcode == 4 {
                            read_index(&mut cursor, 0)?;
                        }
                    }
                }
                7 | 8 => {}                       // prologue end / epilogue begin
                9 => read_index(&mut cursor, 0)?, // DBG_SET_FILE
                special => {
                    const FIRST_SPECIAL: u8 = 0x0a;
                    const LINE_RANGE: u8 = 15;
                    const LINE_BASE: i32 = -4;
                    let adjusted = special - FIRST_SPECIAL;
                    address = address
                        .checked_add(u32::from(adjusted / LINE_RANGE))
                        .ok_or_else(invalid)?;
                    if address >= units {
                        return Err(invalid());
                    }
                    let delta = LINE_BASE + i32::from(adjusted % LINE_RANGE);
                    line = line.checked_add(delta).ok_or_else(invalid)?;
                    // CodeItemDebugInfoAccessor::GetLineNumForPc stops on
                    // the first exact row. Validate the rest without replacing it.
                    if address <= pc && !exact {
                        result = Some(line);
                        exact = address == pc;
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CLASS: usize = 192;
    const CODE: usize = 240;

    fn put(data: &mut [u8], offset: usize, value: u32) {
        data[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
    }

    // LTest; has a static native m()V and a virtual m(I)V with eight code units.
    fn fixture(debug: &[u8]) -> Vec<u8> {
        let mut data = vec![0; 280];
        data[..8].copy_from_slice(b"dex\n039\0");
        put(&mut data, 36, 112);
        put(&mut data, 40, 0x1234_5678);
        for (table, count, start) in [
            (0, 7, 112),
            (1, 3, 140),
            (2, 2, 152),
            (4, 2, 176),
            (5, 1, CLASS as u32),
        ] {
            put(&mut data, 56 + 8 * table, count);
            put(&mut data, 60 + 8 * table, start);
        }
        for (id, text) in ["I", "LTest;", "Other.java", "Test.java", "V", "VI", "m"]
            .into_iter()
            .enumerate()
        {
            let at = data.len() as u32;
            put(&mut data, 112 + 4 * id, at);
            data.push(text.len() as u8);
            data.extend_from_slice(text.as_bytes());
            data.push(0);
        }
        put(&mut data, 144, 1); // type 1 = LTest;
        put(&mut data, 148, 4); // type 2 = V
        put(&mut data, 152, 4);
        put(&mut data, 156, 2);
        put(&mut data, 164, 5);
        put(&mut data, 168, 2);
        put(&mut data, 172, 272);
        put(&mut data, 272, 1); // parameters = [I]
        data[176..192].copy_from_slice(&[1, 0, 0, 0, 6, 0, 0, 0, 1, 0, 1, 0, 6, 0, 0, 0]);
        put(&mut data, CLASS, 1);
        put(&mut data, CLASS + 8, u32::MAX);
        put(&mut data, CLASS + 16, 3); // Test.java
        put(&mut data, CLASS + 24, 224);
        data[224..236].copy_from_slice(&[0, 0, 1, 1, 0, 0x89, 2, 0, 1, 1, 0xf0, 1]);
        data[CODE] = 2;
        data[CODE + 2] = 2;
        put(&mut data, CODE + 12, 8);
        data[CODE + 30] = 0x0e;
        let offset = data.len() as u32;
        put(&mut data, CODE + 8, offset);
        data.extend_from_slice(debug);
        let size = data.len() as u32;
        put(&mut data, 32, size);
        data
    }

    fn at(data: &[u8], pc: u32) -> Result<Option<(Option<String>, i32)>, ApkError> {
        Dex::parse(data)?.source_position("LTest;", "m", "(I)V", pc)
    }

    #[test]
    fn exact_pc_takes_first_row_and_between_pcs_take_the_last_preceding_row() {
        let data = fixture(&[
            40, 1, 0, 1, 1, 0x0e, 0x10, // two rows at PC 1, lines 40 and 42
            1, 1, 2, 0x7b, 0x2d, // advance PC 1, line -5, emit PC +2, line +1
            0,
        ]);
        assert_eq!(at(&data, 0).unwrap(), None);
        for (pc, line) in [(1, 40), (2, 42), (3, 42), (4, 38), (7, 38)] {
            assert_eq!(
                at(&data, pc).unwrap(),
                Some((Some("Test.java".into()), line))
            );
        }
        assert!(at(&data, 8).is_err());
        let dex = Dex::parse(&data).unwrap();
        for (owner, name, sig) in [
            ("LOther;", "m", "(I)V"),
            ("LTest;", "n", "(I)V"),
            ("LTest;", "m", "()V"),
            ("LTest;", "m", "(J)V"),
        ] {
            assert_eq!(dex.source_position(owner, name, sig, 0).unwrap(), None);
        }
    }

    #[test]
    fn local_and_file_events_do_not_replace_the_declaring_class_source() {
        let mut data = fixture(&[
            0xc8, 1, 1, 7, // line 200, one named parameter
            3, 1, 7, 1, 5, 1, 6, 1, // start, end and restart local
            4, 0, 0, 0, 7, 7, 8, // extended local, prologue and epilogue
            9, 3, 0x0e, 1, 8, 5, 1, 0, // SET_FILE Other.java, row, end local at size
        ]);
        assert_eq!(at(&data, 0).unwrap(), Some((Some("Test.java".into()), 200)));
        put(&mut data, CLASS + 16, u32::MAX);
        assert_eq!(at(&data, 0).unwrap(), Some((None, 200)));
    }

    #[test]
    fn absent_stream_no_rows_and_art_unknown_line_have_no_mapping() {
        let mut data = fixture(&[40, 1, 0, 2, 1, 1, 8, 0]);
        assert_eq!(at(&data, 7).unwrap(), None);
        put(&mut data, CODE + 8, 0);
        assert_eq!(at(&data, 0).unwrap(), None);
        assert_eq!(at(&fixture(&[0, 1, 0, 0x0d, 0]), 0).unwrap(), None);
    }

    #[test]
    fn bad_offsets_indices_and_truncated_or_overflowing_streams_fail_closed() {
        for (offset, value) in [
            (CLASS + 16, 7),
            (CODE + 8, u32::MAX),
            (CODE + 8, CODE as u32),
            (CODE + 12, u32::MAX),
        ] {
            let mut data = fixture(&[40, 1, 0, 0x0e, 0]);
            put(&mut data, offset, value);
            assert!(at(&data, 0).is_err());
        }
        for stream in [
            &[][..],
            &[40, 1, 8, 0],
            &[40, 1, 0, 0x0e], // exact row but missing END_SEQUENCE
            &[40, 1, 0, 1, 9, 0],
            &[40, 1, 0, 1, 8, 0x0e, 0],
            &[40, 1, 0, 2, 0x80],
            &[40, 1, 0, 3, 0, 0, 4, 0],
            &[40, 1, 0, 4, 0, 0, 0, 8, 0],
            &[40, 1, 0, 5, 2, 0],
            &[40, 1, 0, 9, 8, 0],
            &[0xff, 0xff, 0xff, 0xff, 7, 1, 0, 0x0f, 0],
            &[40, 1, 0, 1, 1, 1, 0xff, 0xff, 0xff, 0xff, 15, 0],
        ] {
            assert!(at(&fixture(stream), 0).is_err(), "{stream:?}");
        }
    }
}
