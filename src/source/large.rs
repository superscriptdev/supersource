//! Payloads of more than 64 KiB, kept in chunks of 1 MiB. A chunk stays in the file it came from until somebody reads it, and
//! an edit makes new ones of the chunks it touches alone.

use super::CHUNK;
use crate::Hash;
use crate::file::{Place, Store};
use std::fmt;
use std::sync::{Arc, OnceLock};

/// Why bytes of a file could not be had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lost {
    /// This copy of the file does not hold them.
    NotHeld,
    /// They are not the ones the file says were there.
    Damaged(String),
    /// The system would not read them.
    Unread(String),
}

impl fmt::Display for Lost {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Lost::NotHeld => f.write_str("this copy does not hold it"),
            Lost::Damaged(why) => write!(f, "it is damaged: {why}"),
            Lost::Unread(why) => write!(f, "it could not be read: {why}"),
        }
    }
}

impl std::error::Error for Lost {}

#[derive(Clone)]
enum Lies {
    Memory(Arc<[u8]>),
    File(Arc<Store>, Place),
}

#[derive(Clone)]
pub struct PayloadChunk {
    lies: Lies,
    hash: OnceLock<Hash>,
}

impl PayloadChunk {
    pub fn new(bytes: &[u8]) -> PayloadChunk {
        PayloadChunk { lies: Lies::Memory(bytes.into()), hash: OnceLock::new() }
    }

    pub fn in_file(store: Arc<Store>, place: Place) -> PayloadChunk {
        PayloadChunk { hash: place.hash.into(), lies: Lies::File(store, place) }
    }

    pub fn len(&self) -> u64 {
        match &self.lies {
            Lies::Memory(bytes) => bytes.len() as u64,
            Lies::File(_, place) => place.length,
        }
    }

    pub fn hash(&self) -> Hash {
        match &self.lies {
            Lies::Memory(bytes) => *self.hash.get_or_init(|| Hash::of(bytes)),
            Lies::File(_, place) => place.hash,
        }
    }

    pub fn bytes(&self) -> Result<Arc<[u8]>, Lost> {
        match &self.lies {
            Lies::Memory(bytes) => Ok(bytes.clone()),
            Lies::File(store, place) => Ok(store.read(place)?.into()),
        }
    }
}

#[derive(Clone, Default)]
pub struct Large {
    length: u64,
    chunks: Vec<PayloadChunk>,
}

impl PartialEq for Large {
    fn eq(&self, other: &Large) -> bool {
        let same = |(one, two): (&PayloadChunk, &PayloadChunk)| one.hash() == two.hash();
        self.length == other.length && self.chunks.iter().zip(&other.chunks).all(same)
    }
}

impl Large {
    pub(crate) fn of(bytes: &[u8]) -> Large {
        Large { length: bytes.len() as u64, chunks: bytes.chunks(CHUNK).map(PayloadChunk::new).collect() }
    }

    /// Pieces that are there already, each but the last `PIECE` long.
    pub(crate) fn from_chunks(length: u64, chunks: Vec<PayloadChunk>) -> Large {
        Large { length, chunks }
    }

    pub(crate) fn chunks(&self) -> &[PayloadChunk] {
        &self.chunks
    }

    pub fn len(&self) -> u64 {
        self.length
    }

    pub fn is_empty(&self) -> bool {
        self.length == 0
    }

    /// `count` bytes from `at` on, or as many as there are.
    pub fn read(&self, at: u64, count: u64) -> Result<Vec<u8>, Lost> {
        let end = at.saturating_add(count).min(self.length);
        let mut out = Vec::with_capacity(end.saturating_sub(at) as usize);
        let mut at = at;
        while at < end {
            let bytes = self.chunks[(at / CHUNK as u64) as usize].bytes()?;
            let from = (at % CHUNK as u64) as usize;
            let take = (bytes.len() - from).min((end - at) as usize);
            out.extend_from_slice(&bytes[from..from + take]);
            at += take as u64;
        }
        Ok(out)
    }

    pub(super) fn splice(&mut self, at: u64, count: u64, bytes: &[u8]) -> Result<(), Lost> {
        let first = at as usize / CHUNK;
        let start = first as u64 * CHUNK as u64;
        // The same length changes the chunks the bytes lie in. Another length moves everything after it.
        let end =
            if count == bytes.len() as u64 { (at + count).next_multiple_of(CHUNK as u64).min(self.length) } else { self.length };
        let last = (end as usize).div_ceil(CHUNK);
        let mut run = self.read(start, end - start)?;
        run.splice((at - start) as usize..(at - start + count) as usize, bytes.iter().copied());
        self.chunks.splice(first..last, run.chunks(CHUNK).map(PayloadChunk::new));
        self.length = self.length - count + bytes.len() as u64;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;

    #[test]
    fn a_splice_makes_the_bytes_a_splice_makes() {
        let mut chance = Chance::new(11);
        let mut by_hand = chance.bytes(3 * CHUNK + 1234);
        let mut large = Large::of(&by_hand);
        for turn in 0..40 {
            let at = chance.up_to(by_hand.len() as u64);
            let count = chance.up_to((by_hand.len() as u64 - at).min(3000) + 1);
            let bytes = if turn % 2 == 0 { chance.bytes(count as usize) } else { chance.bytes(chance_length(turn)) };
            large.splice(at, count, &bytes).unwrap();
            by_hand.splice(at as usize..(at + count) as usize, bytes);
            assert_eq!(large.len(), by_hand.len() as u64);
            assert!(large.read(0, u64::MAX).unwrap() == by_hand);
            assert!(large.chunks.iter().rev().skip(1).all(|chunk| chunk.bytes().unwrap().len() == CHUNK));
        }
    }

    fn chance_length(turn: usize) -> usize {
        turn * 997 % 5000
    }

    #[test]
    fn an_edit_of_the_same_length_keeps_the_other_pieces() {
        let mut large = Large::of(&vec![7; 4 * CHUNK]);
        let before: Vec<Hash> = large.chunks.iter().map(PayloadChunk::hash).collect();
        large.splice(CHUNK as u64 + 5, 1, &[8]).unwrap();
        let after: Vec<Hash> = large.chunks.iter().map(PayloadChunk::hash).collect();
        assert_eq!((before[0], before[2], before[3]), (after[0], after[2], after[3]));
        assert_ne!(before[1], after[1]);
    }
}
