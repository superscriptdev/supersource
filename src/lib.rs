//! Supersource: a file format for graphs, and a filesystem for what is stored in them.
//!
//! A **source** is nodes with a lasting id, a kind, a payload, ordered children and references to other
//! nodes, with the shapes that say how each kind's bytes read. It keeps a state, and what the nodes mean
//! belongs to whoever defines their kinds.
//!
//! In memory a source is tables (`source`), one for the nodes and one for the values of each kind. On disk
//! it is blocks and an index of them (`file`), as `FORMAT.md` says byte by byte. `DOCS.md` is how to use it.

pub mod build;
pub mod bytes;
pub mod change;
pub mod check;
pub mod cli;
pub mod external;
pub mod file;
pub mod kinds;
pub mod list;
pub mod own;
pub mod records;
pub mod source;
pub mod text;
pub mod tree;

#[cfg(test)]
pub(crate) mod chance;

/// The examples in the reference, which are run as tests.
#[cfg(doctest)]
#[doc = include_str!("../DOCS.md")]
struct Reference;

use std::fmt;

pub use bytes::Corrupt;
pub use kinds::{Kind, Kinds, Relation};
pub use source::{Moment, Payload, Refused, Source};

/// Which source a source is: 16 bytes, made once when it is created.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct SourceId(pub [u8; 16]);

impl SourceId {
    pub const NONE: SourceId = SourceId([0; 16]);

    /// An identity for a new source, which no other has.
    pub fn made() -> SourceId {
        use std::hash::{BuildHasher, RandomState};
        // The system gives each program its random numbers through the keys of its hashers.
        let mut from = Vec::new();
        for one in 0u64..4 {
            from.extend(RandomState::new().hash_one(one).to_le_bytes());
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
        from.extend(now.as_nanos().to_le_bytes());
        from.extend(std::process::id().to_le_bytes());
        SourceId(Hash::of(&from).0[..16].try_into().unwrap())
    }

    /// The identity 32 hexadecimal digits spell.
    pub fn read(text: &str) -> Option<SourceId> {
        Some(SourceId(read_hex(text)?))
    }
}

/// A SHA-256.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Hash(pub [u8; 32]);

impl Hash {
    pub fn of(bytes: &[u8]) -> Hash {
        Hash(bytes::sha256::sha256(bytes))
    }
}

fn read_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    if text.len() != 2 * N || !text.is_ascii() {
        return None;
    }
    let mut out = [0; N];
    for (into, two) in out.iter_mut().zip(text.as_bytes().chunks(2)) {
        *into = u8::from_str_radix(std::str::from_utf8(two).ok()?, 16).ok()?;
    }
    Some(out)
}

/// The bytes that hexadecimal digits spell, two each.
fn read_hex_all(text: &str) -> Option<Vec<u8>> {
    let two = text.as_bytes().chunks(2);
    two.map(|two| u8::from_str_radix(std::str::from_utf8(two).ok().filter(|two| two.len() == 2)?, 16).ok()).collect()
}

/// Bytes as the hexadecimal digits that spell them.
pub fn hex(bytes: &[u8]) -> String {
    use fmt::Write;
    let mut text = String::with_capacity(bytes.len() * 2);
    bytes.iter().for_each(|b| write!(text, "{b:02x}").unwrap());
    text
}

impl fmt::Display for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}

impl fmt::Debug for SourceId {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

impl fmt::Display for Hash {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&hex(&self.0))
    }
}

impl fmt::Debug for Hash {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// A node, for the life of its source. An id is given out once, so it names one node or none, ever.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Id(u64);

impl Id {
    pub const NONE: Id = Id(u64::MAX);
    /// The highest id there can be.
    pub const MOST: u64 = (1 << 63) - 2;

    pub fn new(number: u64) -> Id {
        assert!(number <= Id::MOST, "no node has the id {number}");
        Id(number)
    }

    /// The id a signed number stands for, where -1 is none.
    pub(crate) fn signed(number: i64) -> Option<Id> {
        match number {
            -1 => Some(Id::NONE),
            0.. if number as u64 <= Id::MOST => Some(Id(number as u64)),
            _ => None,
        }
    }

    pub fn number(self) -> u64 {
        self.0
    }

    pub(crate) fn as_signed(self) -> i64 {
        if self.is_none() { -1 } else { self.0 as i64 }
    }

    pub fn is_none(self) -> bool {
        self == Id::NONE
    }

    pub fn is_some(self) -> bool {
        self != Id::NONE
    }
}

impl fmt::Display for Id {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.is_none() { f.write_str("none") } else { write!(f, "n{}", self.0) }
    }
}

impl fmt::Debug for Id {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
