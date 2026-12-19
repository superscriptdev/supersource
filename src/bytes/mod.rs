//! Bytes: reading and writing the numbers and text a file is made of, hashing and compressing.
//! `FORMAT.md`, "Numbers and text", has the encodings.

pub mod deflate;
pub mod inflate;
pub mod sha256;

use std::fmt;

/// Why some bytes are no source, or no part of one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Corrupt(pub String);

impl fmt::Display for Corrupt {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Corrupt {}

pub type Read<T> = Result<T, Corrupt>;

/// A refusal, as `return corrupt!("a block holds {n} nodes")`.
#[macro_export]
macro_rules! corrupt {
    ($($say:tt)*) => { Err($crate::bytes::Corrupt(format!($($say)*))) };
}

/// Reads bytes from the front. Every read checks what is left, so no bytes can make it run past them.
#[derive(Clone)]
pub struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Reader { bytes, at: 0 }
    }

    pub fn at(&self) -> usize {
        self.at
    }

    pub fn left(&self) -> usize {
        self.bytes.len() - self.at
    }

    #[inline]
    pub fn take(&mut self, count: usize) -> Read<&'a [u8]> {
        if count > self.left() {
            return corrupt!("{count} bytes are wanted at {} and {} are left", self.at, self.left());
        }
        let taken = &self.bytes[self.at..self.at + count];
        self.at += count;
        Ok(taken)
    }

    #[inline]
    pub fn u8(&mut self) -> Read<u8> {
        match self.bytes.get(self.at) {
            Some(&byte) => {
                self.at += 1;
                Ok(byte)
            }
            None => corrupt!("the bytes end at {}", self.at),
        }
    }

    pub fn u16(&mut self) -> Read<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    pub fn u32(&mut self) -> Read<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }

    pub fn u64(&mut self) -> Read<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }

    #[inline]
    pub fn uvar(&mut self) -> Read<u64> {
        let first = self.u8()?;
        if first < 0x80 {
            return Ok(first as u64);
        }
        let mut value = (first & 0x7F) as u64;
        let mut shift = 7;
        loop {
            let byte = self.u8()?;
            if shift == 63 && byte > 1 {
                return corrupt!("a number at {} runs past 64 bits", self.at);
            }
            value |= ((byte & 0x7F) as u64) << shift;
            if byte < 0x80 {
                if byte == 0 {
                    return corrupt!("a number at {} is written in more bytes than it takes", self.at);
                }
                return Ok(value);
            }
            shift += 7;
        }
    }

    #[inline]
    pub fn svar(&mut self) -> Read<i64> {
        let raw = self.uvar()?;
        Ok((raw >> 1) as i64 ^ -((raw & 1) as i64))
    }

    /// A count of things that take `least` bytes each at the fewest, checked against the bytes left, so
    /// a few bytes can't claim the memory of a billion things.
    #[inline]
    pub fn count(&mut self, least: usize, what: &str) -> Read<usize> {
        let count = self.uvar()?;
        if count > (self.left() / least.max(1)) as u64 {
            return corrupt!("{what} claims {count}, and {} bytes are left", self.left());
        }
        Ok(count as usize)
    }

    pub fn text(&mut self) -> Read<&'a str> {
        let length = self.count(1, "a text")?;
        match std::str::from_utf8(self.take(length)?) {
            Ok(text) => Ok(text),
            Err(_) => corrupt!("the text before {} is not UTF-8", self.at),
        }
    }

    pub fn hash(&mut self) -> Read<crate::Hash> {
        Ok(crate::Hash(self.take(32)?.try_into().unwrap()))
    }

    pub fn source_id(&mut self) -> Read<crate::SourceId> {
        Ok(crate::SourceId(self.take(16)?.try_into().unwrap()))
    }

    /// Every byte was read. Bytes left over are a sign of something this reader did not understand.
    pub fn end(&self, what: &str) -> Read<()> {
        if self.left() > 0 {
            return corrupt!("{what} has {} bytes after its end", self.left());
        }
        Ok(())
    }
}

/// Writes bytes at the end of a buffer.
#[derive(Default, Clone)]
pub struct Writer {
    pub bytes: Vec<u8>,
}

impl Writer {
    pub fn new() -> Self {
        Writer::default()
    }

    pub fn len(&self) -> usize {
        self.bytes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.bytes.is_empty()
    }

    #[inline]
    pub fn u8(&mut self, value: u8) {
        self.bytes.push(value);
    }

    pub fn u16(&mut self, value: u16) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn u32(&mut self, value: u32) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn u64(&mut self, value: u64) {
        self.bytes.extend_from_slice(&value.to_le_bytes());
    }

    pub fn raw(&mut self, bytes: &[u8]) {
        self.bytes.extend_from_slice(bytes);
    }

    #[inline]
    pub fn uvar(&mut self, mut value: u64) {
        while value >= 0x80 {
            self.bytes.push(value as u8 | 0x80);
            value >>= 7;
        }
        self.bytes.push(value as u8);
    }

    #[inline]
    pub fn svar(&mut self, value: i64) {
        self.uvar(((value << 1) ^ (value >> 63)) as u64);
    }

    pub fn text(&mut self, text: &str) {
        self.uvar(text.len() as u64);
        self.raw(text.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_come_back_as_they_were_written() {
        let values = [0, 1, 127, 128, 300, u32::MAX as u64, 1 << 62, u64::MAX];
        let mut w = Writer::new();
        values.iter().for_each(|&v| w.uvar(v));
        let signed = [0, -1, 1, -2, 63, -64, 64, i64::MAX, i64::MIN];
        signed.iter().for_each(|&v| w.svar(v));
        let mut r = Reader::new(&w.bytes);
        values.iter().for_each(|&v| assert_eq!(r.uvar().unwrap(), v));
        signed.iter().for_each(|&v| assert_eq!(r.svar().unwrap(), v));
        r.end("the numbers").unwrap();
    }

    #[test]
    fn a_number_in_more_bytes_than_it_takes_is_refused() {
        assert!(Reader::new(&[0x80, 0x00]).uvar().is_err());
        assert!(Reader::new(&[0xFF; 11]).uvar().is_err());
        assert!(Reader::new(&[0x80]).uvar().is_err());
    }

    #[test]
    fn a_count_the_bytes_cannot_hold_is_refused() {
        let mut w = Writer::new();
        w.uvar(1 << 40);
        w.raw(&[0; 100]);
        assert!(Reader::new(&w.bytes).count(4, "nodes").is_err());
    }
}
