//! Android 16 libs/androidfw/CursorWindow.cpp:32–126,243–436 and
//! CursorWindow.h:34–78. The packed field payload starts at byte 4, and
//! each field reserves 16 bytes. The byte heap grows toward the slot stack.
use crate::sqlite::Column;

const SLOT: usize = 16;
const INLINE: usize = 16_384;

#[derive(Clone, Debug)]
pub(super) struct Window {
    limit: usize,
    data: Vec<u8>,
    heap: usize,
    slots: usize,
    pub(super) rows: u32,
    columns: u32,
}

impl Window {
    pub(super) fn new(limit: usize) -> Self {
        let size = limit.min(INLINE);
        Self {
            limit,
            data: vec![0; size],
            heap: 0,
            slots: size,
            rows: 0,
            columns: 0,
        }
    }

    pub(super) fn clear(&mut self) {
        self.heap = 0;
        self.slots = self.data.len();
        self.rows = 0;
        self.columns = 0;
    }

    fn reserve(&mut self, bytes: usize) -> bool {
        if bytes > self.slots - self.heap && self.data.len() != self.limit {
            let old = self.data.len();
            if self.data.try_reserve_exact(self.limit - old).is_err() {
                return false;
            }
            self.data.resize(self.limit, 0);
            let start = self.slots + self.limit - old;
            self.data.copy_within(self.slots..old, start);
            self.slots = start;
        }
        bytes <= self.slots - self.heap
    }

    pub(super) fn set_columns(&mut self, count: u32) -> bool {
        if (self.columns != 0 || self.rows != 0) && self.columns != count {
            return false;
        }
        self.columns = count;
        true
    }

    pub(super) fn alloc_row(&mut self) -> bool {
        let bytes = self.columns as usize * SLOT;
        if !self.reserve(bytes) {
            return false;
        }
        self.slots -= bytes;
        self.data[self.slots..self.slots + bytes].fill(0);
        self.rows = self.rows.wrapping_add(1);
        true
    }

    pub(super) fn free_last_row(&mut self) {
        let next = self.slots + self.columns as usize * SLOT;
        if next <= self.data.len() {
            self.slots = next;
            self.rows = self.rows.wrapping_sub(1);
        }
    }

    fn slot(&self, row: i32, col: i32) -> Option<usize> {
        let (row, col) = (row as u32, col as u32);
        if row >= self.rows || col >= self.columns {
            return None;
        }
        let index = row as usize * self.columns as usize + col as usize;
        Some(self.data.len() - (index + 1) * SLOT)
    }

    pub(super) fn write(&mut self, row: i32, col: i32, value: Column) -> bool {
        if self.slot(row, col).is_none() {
            return false;
        }
        let (tag, payload): (i32, [u8; 8]) = match value {
            Column::Null => (0, [0; 8]),
            Column::Integer(n) => (1, n.to_le_bytes()),
            Column::Float(n) => (2, n.to_le_bytes()),
            Column::Text(_) | Column::Blob(_) => {
                let (bytes, text) = match value {
                    Column::Text(v) => (v, true),
                    Column::Blob(v) => (v, false),
                    _ => unreachable!(),
                };
                let size = bytes.len() + usize::from(text);
                let aligned = (size + 3) & !3;
                if !self.reserve(aligned) {
                    return false;
                }
                let start = self.heap;
                self.data[start..start + bytes.len()].copy_from_slice(&bytes);
                if text {
                    self.data[start + bytes.len()] = 0;
                }
                self.heap += aligned;
                let mut payload = [0; 8];
                payload[..4].copy_from_slice(&(start as u32).to_le_bytes());
                payload[4..].copy_from_slice(&(size as u32).to_le_bytes());
                (if text { 3 } else { 4 }, payload)
            }
        };
        let offset = self.slot(row, col).unwrap();
        self.data[offset..offset + 4].copy_from_slice(&tag.to_le_bytes());
        self.data[offset + 4..offset + 12].copy_from_slice(&payload);
        true
    }

    pub(super) fn kind(&self, row: i32, col: i32) -> i32 {
        self.slot(row, col)
            .map_or(0, |offset| i32::from(self.data[offset]))
    }
    pub(super) fn read(&self, row: i32, col: i32) -> Option<Column> {
        let slot = self.slot(row, col)?;
        let data = &self.data[slot..slot + SLOT];
        let word = |n| u32::from_le_bytes(data[n..n + 4].try_into().unwrap());
        let payload = data[4..12].try_into().unwrap();
        match word(0) {
            0 => Some(Column::Null),
            1 => Some(Column::Integer(i64::from_le_bytes(payload))),
            2 => Some(Column::Float(f64::from_le_bytes(payload))),
            kind @ (3 | 4) => {
                let start = word(4) as usize;
                let end = start + word(8) as usize;
                Some(if kind == 3 {
                    Column::Text(self.data[start..end - 1].to_vec())
                } else {
                    Column::Blob(self.data[start..end].to_vec())
                })
            }
            _ => unreachable!(),
        }
    }
}
