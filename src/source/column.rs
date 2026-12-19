//! The values of one kind, side by side. While every value is as long as the others they are an array, and a
//! function runs straight down them. One value of another length turns the column into places of their own.

/// Bytes that start at a multiple of 64, so a column of numbers can be read as what it is.
#[derive(Clone, Default)]
pub struct Aligned {
    lines: Vec<Line>,
    length: usize,
}

#[derive(Clone, Copy)]
#[repr(C, align(64))]
struct Line([u8; 64]);

impl Aligned {
    pub fn len(&self) -> usize {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    pub fn as_slice(&self) -> &[u8] {
        // `lines` is whole runs of 64 bytes one after another, and `length` never passes their end.
        unsafe { std::slice::from_raw_parts(self.lines.as_ptr().cast(), self.length) }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        // As above, and the borrow of `self` is the only one.
        unsafe { std::slice::from_raw_parts_mut(self.lines.as_mut_ptr().cast(), self.length) }
    }

    /// Makes it `length` bytes long, with zeros at the end.
    pub fn resize(&mut self, length: usize) {
        self.lines.resize(length.div_ceil(64), Line([0; 64]));
        let before = std::mem::replace(&mut self.length, length);
        if length > before {
            self.as_mut_slice()[before..].fill(0);
        }
    }

    pub fn push(&mut self, bytes: &[u8]) {
        let at = self.length;
        self.lines.resize((at + bytes.len()).div_ceil(64), Line([0; 64]));
        self.length += bytes.len();
        self.as_mut_slice()[at..].copy_from_slice(bytes);
    }
}

/// Where one value of a column of mixed lengths lies: its start in units of 8 bytes, and its length.
#[derive(Clone, Copy, Default)]
struct Span {
    at: u32,
    length: u32,
}

#[derive(Clone)]
enum Lengths {
    /// No value yet, so any length may come first.
    Any,
    Same(u32),
    Mixed(Vec<Span>),
}

/// A column's slots are numbered from 0. A value keeps its slot until the source is put in order again.
#[derive(Clone)]
pub struct Column {
    lengths: Lengths,
    bytes: Aligned,
    /// The row of the node each slot's value is of, or `NO_ROW` for a slot nobody has.
    pub rows: Vec<u32>,
    unused: Vec<u32>,
}

use super::ids::NO_ROW;

impl Default for Column {
    fn default() -> Self {
        Column { lengths: Lengths::Any, bytes: Aligned::default(), rows: Vec::new(), unused: Vec::new() }
    }
}

/// A column holds 32 GiB of values shorter than a chunk, and more of one kind is asked for.
#[derive(Debug)]
pub struct Full;

impl Column {
    pub fn add(&mut self, row: u32, value: &[u8]) -> Result<u32, Full> {
        self.fit(value.len())?;
        let slot = match self.unused.pop() {
            Some(slot) => {
                self.rows[slot as usize] = row;
                slot
            }
            None => {
                self.rows.push(row);
                if let Lengths::Same(size) = self.lengths {
                    self.bytes.resize(self.rows.len() * size as usize);
                } else if let Lengths::Mixed(spans) = &mut self.lengths {
                    spans.push(Span::default());
                }
                self.rows.len() as u32 - 1
            }
        };
        self.write(slot, value)?;
        Ok(slot)
    }

    /// Adds values of one length, one after another, for the rows given.
    pub fn add_all(&mut self, rows: impl Iterator<Item = u32>, size: usize, values: &[u8]) -> Result<u32, Full> {
        self.fit(size)?;
        let first = self.rows.len();
        self.rows.extend(rows);
        match &mut self.lengths {
            Lengths::Same(_) => self.bytes.push(values),
            _ => {
                for slot in first..self.rows.len() {
                    if let Lengths::Mixed(spans) = &mut self.lengths {
                        spans.push(Span::default());
                    }
                    self.write(slot as u32, &values[(slot - first) * size..(slot - first + 1) * size])?;
                }
            }
        }
        Ok(first as u32)
    }

    pub fn remove(&mut self, slot: u32) {
        self.rows[slot as usize] = NO_ROW;
        self.unused.push(slot);
        if let Lengths::Mixed(spans) = &mut self.lengths {
            spans[slot as usize] = Span::default();
        }
    }

    #[inline]
    pub fn value(&self, slot: u32) -> &[u8] {
        match &self.lengths {
            Lengths::Any => &[],
            Lengths::Same(size) => {
                let size = *size as usize;
                &self.bytes.as_slice()[slot as usize * size..][..size]
            }
            Lengths::Mixed(spans) => {
                let span = spans[slot as usize];
                &self.bytes.as_slice()[span.at as usize * 8..][..span.length as usize]
            }
        }
    }

    pub fn set(&mut self, slot: u32, value: &[u8]) -> Result<(), Full> {
        self.fit(value.len())?;
        self.write(slot, value)
    }

    /// All values as one run, in the order of `rows`, while they are as long as each other and no slot is unused.
    pub fn all(&self) -> Option<(usize, &[u8])> {
        match self.lengths {
            Lengths::Same(size) if self.unused.is_empty() => Some((size as usize, self.bytes.as_slice())),
            _ => None,
        }
    }

    pub fn all_mut(&mut self) -> Option<(usize, &mut [u8])> {
        match self.lengths {
            Lengths::Same(size) if self.unused.is_empty() => Some((size as usize, self.bytes.as_mut_slice())),
            _ => None,
        }
    }

    pub fn memory(&self) -> usize {
        let spans = if let Lengths::Mixed(spans) = &self.lengths { spans.capacity() * 8 } else { 0 };
        self.bytes.lines.capacity() * 64 + spans + (self.rows.capacity() + self.unused.capacity()) * 4
    }

    /// Makes the column one that can hold a value this long.
    fn fit(&mut self, length: usize) -> Result<(), Full> {
        match self.lengths {
            Lengths::Any => {
                self.bytes.resize(self.rows.len() * length);
                self.lengths = Lengths::Same(length as u32);
            }
            Lengths::Same(size) if size as usize != length => {
                let mut bytes = Aligned::default();
                let mut spans = Vec::with_capacity(self.rows.len() + 1);
                for slot in 0..self.rows.len() {
                    let span = place(&mut bytes, size as usize)?;
                    bytes.as_mut_slice()[span.at as usize * 8..][..size as usize]
                        .copy_from_slice(&self.bytes.as_slice()[slot * size as usize..][..size as usize]);
                    spans.push(span);
                }
                self.bytes = bytes;
                self.lengths = Lengths::Mixed(spans);
            }
            _ => {}
        }
        Ok(())
    }

    fn write(&mut self, slot: u32, value: &[u8]) -> Result<(), Full> {
        let at = match &mut self.lengths {
            Lengths::Any => return Ok(()),
            Lengths::Same(size) => slot as usize * *size as usize,
            Lengths::Mixed(spans) => {
                let span = &mut spans[slot as usize];
                // A value that fits where the last one lay stays there.
                if value.len() > (span.length as usize).next_multiple_of(8) {
                    *span = place(&mut self.bytes, value.len())?;
                }
                span.length = value.len() as u32;
                span.at as usize * 8
            }
        };
        self.bytes.as_mut_slice()[at..][..value.len()].copy_from_slice(value);
        Ok(())
    }
}

fn place(bytes: &mut Aligned, length: usize) -> Result<Span, Full> {
    if length == 0 {
        return Ok(Span::default());
    }
    let at = bytes.len().next_multiple_of(8);
    if (at + length) / 8 > u32::MAX as usize {
        return Err(Full);
    }
    // Up to the next 8, which a longer value may take later.
    bytes.resize((at + length).next_multiple_of(8));
    Ok(Span { at: (at / 8) as u32, length: length as u32 })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;

    #[test]
    fn values_stay_what_they_are_through_any_run_of_changes() {
        let mut chance = Chance::new(5);
        for mixed in [false, true] {
            let mut column = Column::default();
            let mut by_hand: Vec<Option<Vec<u8>>> = Vec::new();
            for step in 0..5_000 {
                let length = if mixed && step > 500 { chance.up_to(40) as usize } else { 12 };
                let value = chance.bytes(length);
                match chance.up_to(5) {
                    0 if !by_hand.is_empty() => {
                        let slot = chance.up_to(by_hand.len() as u64) as usize;
                        if by_hand[slot].take().is_some() {
                            column.remove(slot as u32);
                        }
                    }
                    1 if !by_hand.is_empty() => {
                        let slot = chance.up_to(by_hand.len() as u64) as usize;
                        if by_hand[slot].is_some() {
                            column.set(slot as u32, &value).unwrap();
                            by_hand[slot] = Some(value);
                        }
                    }
                    _ => {
                        let slot = column.add(step, &value).unwrap() as usize;
                        by_hand.resize(by_hand.len().max(slot + 1), None);
                        assert!(by_hand[slot].replace(value).is_none());
                    }
                }
            }
            for (slot, value) in by_hand.iter().enumerate() {
                if let Some(value) = value {
                    assert_eq!(column.value(slot as u32), value);
                }
            }
        }
    }

    #[test]
    fn values_of_one_length_are_one_run() {
        let mut column = Column::default();
        (0..100u32).for_each(|i| assert_eq!(column.add(i, &i.to_le_bytes()).unwrap(), i));
        let (size, all) = column.all().unwrap();
        assert_eq!((size, all.len(), all.as_ptr() as usize % 64), (4, 400, 0));
        column.remove(3);
        assert!(column.all().is_none());
        assert_eq!(column.add(100, &[9; 4]).unwrap(), 3);
        assert!(column.all().is_some());
        column.set(5, &[1, 2]).unwrap();
        assert!(column.all().is_none());
        assert_eq!((column.value(4), column.value(5)), (&4u32.to_le_bytes()[..], &[1, 2][..]));
    }
}
