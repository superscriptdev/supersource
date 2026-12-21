//! A payload put together from the one before it, by parts. A part keeps bytes of the payload before, wherever they lie in it,
//! brings bytes that weren't there, adds a difference to each of some numbers, or makes a run of bytes many times.
//!
//! The set is closed. Every reader of a source knows it, so a reader without a kind's code can put a change of that kind together,
//! and a format that needs more says its change in a payload of its own or sends it whole.

use super::Change;
use crate::bytes::{Reader, Writer};
use crate::source::Refused;
use crate::{Hash, Id};
use std::fmt;

/// The most bytes a payload that is put together may have. The length is known before the first byte is made, so a list of parts
/// can't ask for more room than this.
pub const MOST: u64 = 1 << 30;

#[derive(Clone, PartialEq)]
pub enum Part {
    /// `count` bytes from `from` in the payload before: what stayed, also where it moved to.
    Keep { from: u64, count: u64 },
    /// Bytes that weren't there.
    New(Box<[u8]>),
    /// Numbers from `from` in the payload before, `width` bytes each (1, 2, 4 or 8, the lowest first), each with a difference
    /// added that wraps. The differences lie in columns, the first byte of each, then the second, so that packing finds what
    /// repeats. A fraction is added as the whole number its bits make, so the result is exact.
    Add { from: u64, width: u8, differences: Box<[u8]> },
    /// `bytes`, `times` times over.
    Fill { times: u64, bytes: Box<[u8]> },
}

impl Part {
    /// How many bytes it makes, or none when that is more than a number holds.
    pub fn makes(&self) -> Option<u64> {
        match self {
            Part::Keep { count, .. } => Some(*count),
            Part::New(bytes) | Part::Add { differences: bytes, .. } => Some(bytes.len() as u64),
            Part::Fill { times, bytes } => times.checked_mul(bytes.len() as u64),
        }
    }

    /// Which bytes of the payload before it reads: from where, and how many.
    pub fn reads(&self) -> Option<(u64, u64)> {
        match self {
            Part::Keep { from, count } => Some((*from, *count)),
            Part::Add { from, differences, .. } => Some((*from, differences.len() as u64)),
            Part::New(_) | Part::Fill { .. } => None,
        }
    }
}

impl fmt::Debug for Part {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let bytes = |bytes: &[u8]| if bytes.len() <= 32 { crate::hex(bytes) } else { format!("{} bytes", bytes.len()) };
        match self {
            Part::Keep { from, count } => write!(f, "keep {count} from {from}"),
            Part::New(new) => write!(f, "new {}", bytes(new)),
            Part::Add { from, width, differences } => {
                let count = differences.len() / (*width).max(1) as usize;
                write!(f, "add to {count} of {width} bytes from {from}: {}", bytes(differences))
            }
            Part::Fill { times, bytes: run } => write!(f, "fill {times} times {}", bytes(run)),
        }
    }
}

fn refuse<T>(why: String) -> Result<T, Refused> {
    Err(Refused(why))
}

/// Whether the parts make `length` bytes, at most `most`, of a payload of `before` bytes, and reach nothing outside it. Nothing is
/// made, so a list that asks for too much costs no more than reading it.
pub fn check(before: u64, length: u64, parts: &[Part], most: u64) -> Result<(), Refused> {
    if length > most {
        return refuse(format!("the parts say {length} bytes, and a payload that is put together has {most} at most"));
    }
    let mut made: u64 = 0;
    for part in parts {
        match part {
            Part::Add { width, differences, .. } if !matches!(width, 1 | 2 | 4 | 8) || differences.len() % *width as usize != 0 => {
                return refuse(format!("{} bytes of differences are no numbers of {width} bytes", differences.len()));
            }
            Part::Fill { times, bytes } if bytes.is_empty() && *times > 0 => return refuse("a fill of no bytes".into()),
            _ => {}
        }
        if let Some((from, count)) = part.reads()
            && from.checked_add(count).is_none_or(|end| end > before)
        {
            return refuse(format!("a part reads {count} bytes from {from} of a payload of {before}"));
        }
        made = match part.makes().and_then(|one| made.checked_add(one)) {
            Some(made) if made <= length => made,
            _ => return refuse(format!("the parts make more than the {length} bytes they say")),
        };
    }
    if made != length {
        return refuse(format!("the parts make {made} bytes and say {length}"));
    }
    Ok(())
}

/// The bytes the parts make of the payload before, which `check` has said they fit.
pub(super) fn make(before: &[u8], length: u64, parts: &[Part]) -> Vec<u8> {
    let mut out = Vec::with_capacity(length as usize);
    for part in parts {
        match part {
            Part::Keep { from, count } => out.extend_from_slice(&before[*from as usize..(*from + *count) as usize]),
            Part::New(bytes) => out.extend_from_slice(bytes),
            Part::Add { from, width, differences } => {
                let numbers = &before[*from as usize..*from as usize + differences.len()];
                added(&mut out, numbers, *width as usize, differences);
            }
            Part::Fill { times, bytes } => (0..*times).for_each(|_| out.extend_from_slice(bytes)),
        }
    }
    out
}

/// Each number with its difference added.
fn added(out: &mut Vec<u8>, numbers: &[u8], width: usize, differences: &[u8]) {
    if width == 1 {
        out.extend(numbers.iter().zip(differences).map(|(one, two)| one.wrapping_add(*two)));
        return;
    }
    let count = numbers.len() / width;
    for at in 0..count {
        let sum = number(&numbers[at * width..], width).wrapping_add(column(differences, count, width, at));
        out.extend_from_slice(&sum.to_le_bytes()[..width]);
    }
}

fn number(bytes: &[u8], width: usize) -> u64 {
    let mut all = [0; 8];
    all[..width].copy_from_slice(&bytes[..width]);
    u64::from_le_bytes(all)
}

/// The difference at a place among `count` of them that lie in columns.
fn column(differences: &[u8], count: usize, width: usize, at: usize) -> u64 {
    (0..width).fold(0, |all, byte| all | (differences[byte * count + at] as u64) << (8 * byte))
}

/// The differences of the numbers in `range` taken away again, in columns.
fn negated(differences: &[u8], width: usize, range: std::ops::Range<usize>) -> Box<[u8]> {
    let (count, taken) = (differences.len() / width, range.len());
    let mut out = vec![0; taken * width];
    for (to, at) in range.enumerate() {
        let back = column(differences, count, width, at).wrapping_neg().to_le_bytes();
        (0..width).for_each(|byte| out[byte * taken + to] = back[byte]);
    }
    out.into()
}

/// The parts that make the payload before again of the one they made. What they kept or added to is found again where it went, and
/// the rest comes as new bytes.
pub(super) fn back(before: &[u8], after: &[u8], parts: &[Part]) -> Vec<Part> {
    // Where each part that read the payload before put what it read.
    struct Read {
        from: u64,
        count: u64,
        to: u64,
        part: usize,
    }
    let mut read = Vec::new();
    let mut to = 0;
    for (part, one) in parts.iter().enumerate() {
        if let Some((from, count)) = one.reads().filter(|&(_, count)| count > 0) {
            read.push(Read { from, count, to, part });
        }
        to += one.makes().unwrap();
    }
    debug_assert_eq!(to, after.len() as u64);
    // What was kept comes before what was added to, and a long run before a short one.
    read.sort_by_key(|one| (one.from, matches!(parts[one.part], Part::Add { .. }), std::cmp::Reverse(one.count)));

    let mut back = Vec::new();
    let mut done = 0;
    for one in read {
        let end = one.from + one.count;
        if end <= done {
            continue;
        }
        let mut start = one.from.max(done);
        if let Part::Add { width, differences, .. } = &parts[one.part] {
            let width = *width as u64;
            start = one.from + (start - one.from).next_multiple_of(width);
            if start >= end {
                continue;
            }
            new(&mut back, &before[done as usize..start as usize]);
            let numbers = ((start - one.from) / width) as usize..differences.len() / width as usize;
            let differences = negated(differences, width as usize, numbers);
            back.push(Part::Add { from: one.to + start - one.from, width: width as u8, differences });
        } else {
            new(&mut back, &before[done as usize..start as usize]);
            keep(&mut back, one.to + start - one.from, end - start);
        }
        done = end;
    }
    new(&mut back, &before[done as usize..]);
    back
}

/// Adds kept bytes, as one part with those before when they follow them.
pub(super) fn keep(parts: &mut Vec<Part>, from: u64, count: u64) {
    match parts.last_mut() {
        Some(Part::Keep { from: last, count: before }) if *last + *before == from => *before += count,
        _ if count > 0 => parts.push(Part::Keep { from, count }),
        _ => {}
    }
}

/// Adds new bytes, as one part with new bytes before them.
pub(super) fn new(parts: &mut Vec<Part>, bytes: &[u8]) {
    match parts.last_mut() {
        _ if bytes.is_empty() => {}
        Some(Part::New(last)) => *last = [&last[..], bytes].concat().into(),
        _ => parts.push(Part::New(bytes.into())),
    }
}

/// Bytes this long are looked for where they lie in the payload before, so a run that moved is found once it is twice as long.
const BLOCK: usize = 32;
const MULTIPLY: u64 = 0x100_0000_01B3;

fn hash_of(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |hash, &byte| hash.wrapping_mul(MULTIPLY).wrapping_add(byte as u64 + 1))
}

/// Parts that keep what `after` has of `before`, wherever it lies there, and bring the rest as new bytes. Each block of the payload
/// before is known by a hash of its bytes, and a hash that rolls along `after` finds them. It takes the time of reading both.
pub fn found(before: &[u8], after: &[u8]) -> Vec<Part> {
    let mut parts = Vec::new();
    if before.len() < BLOCK || after.len() < BLOCK || before.len() / BLOCK > u32::MAX as usize {
        new(&mut parts, after);
        return parts;
    }
    let blocks = before.len() / BLOCK;
    let bits = (blocks * 2).next_power_of_two().trailing_zeros().max(4);
    let slot = |hash: u64| (hash.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> (64 - bits)) as usize;
    // The first of the blocks that share a slot is kept.
    let mut table = vec![u32::MAX; 1 << bits];
    for block in (0..blocks).rev() {
        table[slot(hash_of(&before[block * BLOCK..][..BLOCK]))] = block as u32;
    }
    let top = (1..BLOCK).fold(1u64, |all, _| all.wrapping_mul(MULTIPLY));
    // What comes before `said` is in the parts, and `at` is where the block looked for begins.
    let (mut said, mut at) = (0, 0);
    let mut hash = hash_of(&after[..BLOCK]);
    while at + BLOCK <= after.len() {
        let block = table[slot(hash)];
        let from = block as usize * BLOCK;
        if block != u32::MAX && before[from..from + BLOCK] == after[at..at + BLOCK] {
            let back = before[..from].iter().rev().zip(after[said..at].iter().rev()).take_while(|(one, two)| one == two).count();
            let forth = before[from + BLOCK..].iter().zip(&after[at + BLOCK..]).take_while(|(one, two)| one == two).count();
            new(&mut parts, &after[said..at - back]);
            keep(&mut parts, (from - back) as u64, (back + BLOCK + forth) as u64);
            (said, at) = (at + BLOCK + forth, at + BLOCK + forth);
            if at + BLOCK <= after.len() {
                hash = hash_of(&after[at..at + BLOCK]);
            }
            continue;
        }
        if at + BLOCK < after.len() {
            let gone = (after[at] as u64 + 1).wrapping_mul(top);
            hash = hash.wrapping_sub(gone).wrapping_mul(MULTIPLY).wrapping_add(after[at + BLOCK] as u64 + 1);
        }
        at += 1;
    }
    new(&mut parts, &after[said..]);
    parts
}

/// The change that makes `after` of a node's payload `before` by these parts, or none when they make something else.
pub fn arranged(id: Id, before: &[u8], after: &[u8], parts: Vec<Part>) -> Option<Change> {
    let length = after.len() as u64;
    check(before.len() as u64, length, &parts, u64::MAX).ok()?;
    let made = make(before, length, &parts);
    (made == after).then(|| Change::Arrange { id, length, from: Hash::of(before), parts })
}

/// How many bytes the parts make, or none when that is more than a number holds.
pub fn makes(parts: &[Part]) -> Option<u64> {
    parts.iter().try_fold(0u64, |all, part| all.checked_add(part.makes()?))
}

/// What parts as `write` writes them put together of some bytes, which are any run of them, such as a file. Parts that start from
/// other bytes, reach outside them, make another length or more than `MOST` are refused.
pub fn put_together(before: &[u8], written: &[u8]) -> Result<Vec<u8>, Refused> {
    let (length, from, parts) = read(written)?;
    check(before.len() as u64, length, &parts, MOST)?;
    if Hash::of(before) != from {
        return refuse("the parts start from other bytes".into());
    }
    Ok(make(before, length, &parts))
}

const KEEP: u8 = 0;
const NEW: u8 = 1;
const ADD: u8 = 2;
const FILL: u8 = 3;

/// The parts as bytes, after the hash of the payload they start from and the length they make. A part is a byte that says which it
/// is and its numbers, each in as few bytes as it takes, seven bits to a byte: where it reads from and how many for `Keep`, how many
/// bytes and the bytes for `New`, the width, where it reads from, how many numbers and their differences for `Add`, and how many
/// times, how many bytes and the bytes for `Fill`.
pub fn write(length: u64, from: Hash, parts: &[Part]) -> Vec<u8> {
    let mut w = Writer::new();
    w.raw(&from.0);
    w.uvar(length);
    for part in parts {
        match part {
            Part::Keep { from, count } => {
                w.u8(KEEP);
                w.uvar(*from);
                w.uvar(*count);
            }
            Part::New(bytes) => {
                w.u8(NEW);
                w.uvar(bytes.len() as u64);
                w.raw(bytes);
            }
            Part::Add { from, width, differences } => {
                w.u8(ADD);
                w.u8(*width);
                w.uvar(*from);
                w.uvar((differences.len() / (*width).max(1) as usize) as u64);
                w.raw(differences);
            }
            Part::Fill { times, bytes } => {
                w.u8(FILL);
                w.uvar(*times);
                w.uvar(bytes.len() as u64);
                w.raw(bytes);
            }
        }
    }
    w.bytes
}

/// What `write` wrote: the length, the hash of the payload the parts start from, and the parts.
pub fn read(bytes: &[u8]) -> Result<(u64, Hash, Vec<Part>), Refused> {
    let refused = |why: crate::bytes::Corrupt| Refused(format!("these are no parts: {}", why.0));
    let mut r = Reader::new(bytes);
    let from = r.hash().map_err(refused)?;
    let length = r.uvar().map_err(refused)?;
    let mut parts = Vec::new();
    while r.left() > 0 {
        let part = match r.u8().map_err(refused)? {
            KEEP => Part::Keep { from: r.uvar().map_err(refused)?, count: r.uvar().map_err(refused)? },
            NEW => {
                let count = r.count(1, "new bytes").map_err(refused)?;
                Part::New(r.take(count).map_err(refused)?.into())
            }
            ADD => {
                let width = r.u8().map_err(refused)?;
                if !matches!(width, 1 | 2 | 4 | 8) {
                    return refuse(format!("a number of {width} bytes"));
                }
                let from = r.uvar().map_err(refused)?;
                let count = r.count(width as usize, "differences").map_err(refused)?;
                Part::Add { from, width, differences: r.take(count * width as usize).map_err(refused)?.into() }
            }
            FILL => {
                let times = r.uvar().map_err(refused)?;
                let count = r.count(1, "a fill").map_err(refused)?;
                Part::Fill { times, bytes: r.take(count).map_err(refused)?.into() }
            }
            other => return refuse(format!("there is no part {other}")),
        };
        parts.push(part);
    }
    Ok((length, from, parts))
}

/// How many bytes `write` makes of them.
pub fn size(length: u64, parts: &[Part]) -> u64 {
    let var = |number: u64| (64 - number.max(1).leading_zeros()).div_ceil(7) as u64;
    let one = |part: &Part| match part {
        Part::Keep { from, count } => 1 + var(*from) + var(*count),
        Part::New(bytes) => 1 + var(bytes.len() as u64) + bytes.len() as u64,
        Part::Add { from, width, differences } => {
            2 + var(*from) + var((differences.len() / (*width).max(1) as usize) as u64) + differences.len() as u64
        }
        Part::Fill { times, bytes } => 1 + var(*times) + var(bytes.len() as u64) + bytes.len() as u64,
    };
    32 + var(length) + parts.iter().map(one).sum::<u64>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_parts_read_as_they_were_and_size_says_how_long() {
        let parts = vec![
            Part::Keep { from: 300, count: 1 << 20 },
            Part::New(vec![1, 2, 3].into()),
            Part::Add { from: 0, width: 2, differences: vec![1, 2, 3, 4].into() },
            Part::Fill { times: 1000, bytes: vec![0; 4].into() },
            Part::New(Box::new([])),
        ];
        let bytes = write(77, Hash([9; 32]), &parts);
        assert_eq!(bytes.len() as u64, size(77, &parts));
        assert_eq!(read(&bytes).unwrap(), (77, Hash([9; 32]), parts));
        assert!(read(&bytes[..bytes.len() - 1]).is_err());
        assert!(read(&[bytes.as_slice(), &[9]].concat()).is_err());
    }

    #[test]
    fn numbers_add_with_their_differences_in_columns_and_wrap() {
        let before = [0xFF, 0x00, 0x01, 0x00, 0xFE, 0xFF, 0xFF, 0xFF];
        // Two numbers of 2 bytes, 0x00FF and 0x0001, plus 1 and plus 0x0100: columns 01 00, then 00 01.
        let differences: Box<[u8]> = vec![0x01, 0x00, 0x00, 0x01].into();
        let parts = vec![
            Part::Add { from: 0, width: 2, differences },
            Part::Add { from: 4, width: 4, differences: vec![3, 0, 0, 0].into() },
        ];
        check(8, 8, &parts, MOST).unwrap();
        assert_eq!(make(&before, 8, &parts), [0x00, 0x01, 0x01, 0x01, 0x01, 0x00, 0x00, 0x00]);
    }
}
