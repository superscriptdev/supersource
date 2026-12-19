//! Decompressing raw Deflate (RFC 1951).

use super::Read;
use crate::corrupt;

pub(super) const LENGTHS: [(u16, u8); 29] = [
    (3, 0),
    (4, 0),
    (5, 0),
    (6, 0),
    (7, 0),
    (8, 0),
    (9, 0),
    (10, 0),
    (11, 1),
    (13, 1),
    (15, 1),
    (17, 1),
    (19, 2),
    (23, 2),
    (27, 2),
    (31, 2),
    (35, 3),
    (43, 3),
    (51, 3),
    (59, 3),
    (67, 4),
    (83, 4),
    (99, 4),
    (115, 4),
    (131, 5),
    (163, 5),
    (195, 5),
    (227, 5),
    (258, 0),
];
pub(super) const DISTANCES: [(u16, u8); 30] = [
    (1, 0),
    (2, 0),
    (3, 0),
    (4, 0),
    (5, 1),
    (7, 1),
    (9, 2),
    (13, 2),
    (17, 3),
    (25, 3),
    (33, 4),
    (49, 4),
    (65, 5),
    (97, 5),
    (129, 6),
    (193, 6),
    (257, 7),
    (385, 7),
    (513, 8),
    (769, 8),
    (1025, 9),
    (1537, 9),
    (2049, 10),
    (3073, 10),
    (4097, 11),
    (6145, 11),
    (8193, 12),
    (12289, 12),
    (16385, 13),
    (24577, 13),
];
pub(super) const ORDER: [usize; 19] = [16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];

/// The longest a code may be.
const LONGEST: usize = 15;
/// Codes up to this long are found in one look. A longer one takes a second.
const LOOK: u32 = 10;

struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
    held: u64,
    count: u32,
}

impl Bits<'_> {
    /// Holds 56 bits or more, or all there are.
    #[inline]
    fn fill(&mut self) {
        if let Some(eight) = self.bytes.get(self.at..self.at + 8) {
            self.held |= u64::from_le_bytes(eight.try_into().unwrap()) << self.count;
            let took = (63 - self.count) >> 3;
            self.at += took as usize;
            self.count += took * 8;
            return;
        }
        while self.count <= 56 && self.at < self.bytes.len() {
            self.held |= (self.bytes[self.at] as u64) << self.count;
            self.at += 1;
            self.count += 8;
        }
    }

    #[inline]
    fn take(&mut self, count: u32) -> Read<u32> {
        if self.count < count {
            self.fill();
            if self.count < count {
                return corrupt!("compressed bytes end early");
            }
        }
        let value = (self.held & ((1u64 << count) - 1)) as u32;
        self.held >>= count;
        self.count -= count;
        Ok(value)
    }
}

/// A table of codes. Each entry is a symbol and its length, `symbol << 4 | length`. An entry for codes longer
/// than `LOOK` bits has the length 0 and says where their own table starts and how many bits it looks at.
struct Codes {
    table: Vec<u32>,
}

impl Codes {
    fn new(lengths: &[u8]) -> Read<Codes> {
        let mut count = [0u32; LONGEST + 1];
        lengths.iter().for_each(|&l| count[l as usize] += 1);
        count[0] = 0;
        let (mut code, mut next, mut room) = (0u32, [0u32; LONGEST + 2], 1i64);
        for length in 1..=LONGEST {
            room = (room << 1) - count[length] as i64;
            if room < 0 {
                return corrupt!("a compressed table has more codes than fit");
            }
            next[length] = code;
            code = (code + count[length]) << 1;
        }
        // A table that leaves codes unused is allowed for one symbol alone, as RFC 1951 has it.
        if room > 0 && lengths.iter().filter(|&&l| l > 0).count() > 1 {
            return corrupt!("a compressed table leaves codes without a symbol");
        }
        let mut table = vec![0u32; 1 << LOOK];
        let mut under = [0u32; 1 << LOOK];
        for &length in lengths.iter() {
            if length as u32 > LOOK {
                let front = reversed(next[length as usize], length as u32) & ((1 << LOOK) - 1);
                next[length as usize] += 1;
                under[front as usize] = under[front as usize].max(length as u32 - LOOK);
            }
        }
        for front in 0..1usize << LOOK {
            if under[front] > 0 {
                table[front] = (table.len() as u32) << 8 | under[front] << 4;
                table.resize(table.len() + (1 << under[front]), 0);
            }
        }
        let mut code = 0u32;
        for length in 1..=LONGEST {
            next[length] = code;
            code = (code + count[length]) << 1;
        }
        for (symbol, &length) in lengths.iter().enumerate() {
            let length = length as u32;
            if length == 0 {
                continue;
            }
            let code = reversed(next[length as usize], length);
            next[length as usize] += 1;
            let entry = (symbol as u32) << 4 | length;
            if length <= LOOK {
                (code..1 << LOOK).step_by(1 << length).for_each(|at| table[at as usize] = entry);
            } else {
                let link = table[(code & ((1 << LOOK) - 1)) as usize];
                let (start, bits) = (link >> 8, link >> 4 & 15);
                (code >> LOOK..1 << bits).step_by(1 << (length - LOOK)).for_each(|at| table[(start + at) as usize] = entry);
            }
        }
        Ok(Codes { table })
    }

    #[inline]
    fn next(&self, bits: &mut Bits) -> Read<u32> {
        if bits.count < LONGEST as u32 {
            bits.fill();
        }
        let mut entry = self.table[(bits.held & ((1 << LOOK) - 1)) as usize];
        if entry & 15 == 0 {
            if entry == 0 {
                return corrupt!("compressed bytes hold a code with no symbol");
            }
            let more = bits.held >> LOOK & ((1 << (entry >> 4 & 15)) - 1);
            entry = self.table[(entry >> 8) as usize + more as usize];
            if entry & 15 == 0 {
                return corrupt!("compressed bytes hold a code with no symbol");
            }
        }
        let length = entry & 15;
        if bits.count < length {
            return corrupt!("compressed bytes end early");
        }
        bits.held >>= length;
        bits.count -= length;
        Ok(entry >> 4)
    }
}

fn reversed(code: u32, length: u32) -> u32 {
    code.reverse_bits() >> (32 - length)
}

/// The bytes that `packed` stands for, which are `length` long. Any other length is refused, so what a
/// block claims bounds the memory it takes.
pub fn inflate(packed: &[u8], length: usize) -> Read<Vec<u8>> {
    let mut out: Vec<u8> = Vec::with_capacity(length);
    let mut bits = Bits { bytes: packed, at: 0, held: 0, count: 0 };
    loop {
        let last = bits.take(1)? == 1;
        match bits.take(2)? {
            0 => stored(&mut bits, &mut out, length)?,
            1 => {
                let mut lengths = [8u8; 288];
                lengths[144..256].fill(9);
                lengths[256..280].fill(7);
                coded(&mut bits, &mut out, length, &Codes::new(&lengths)?, &Codes::new(&[5; 32])?)?;
            }
            2 => {
                let (literals, distances) = tables(&mut bits)?;
                coded(&mut bits, &mut out, length, &literals, &distances)?;
            }
            _ => return corrupt!("compressed bytes hold a run of a kind Deflate has none of"),
        }
        if last {
            break;
        }
    }
    let unread = bits.bytes.len() - bits.at + (bits.count / 8) as usize;
    if unread > 0 {
        return corrupt!("{unread} bytes follow the end of compressed ones");
    }
    if out.len() != length {
        return corrupt!("compressed bytes come to {} and claim {length}", out.len());
    }
    Ok(out)
}

fn stored(bits: &mut Bits, out: &mut Vec<u8>, limit: usize) -> Read<()> {
    let rest = bits.count % 8;
    bits.take(rest)?;
    let count = bits.take(16)? as usize;
    if bits.take(16)? as usize != !count & 0xFFFF {
        return corrupt!("a stored run in compressed bytes is damaged");
    }
    if out.len() + count > limit {
        return corrupt!("compressed bytes come to more than the {limit} they claim");
    }
    for _ in 0..count {
        out.push(bits.take(8)? as u8);
    }
    Ok(())
}

fn tables(bits: &mut Bits) -> Read<(Codes, Codes)> {
    let literals = bits.take(5)? as usize + 257;
    let distances = bits.take(5)? as usize + 1;
    let counts = bits.take(4)? as usize + 4;
    if literals > 286 || distances > 30 {
        return corrupt!("a compressed table names more symbols than Deflate has");
    }
    let mut short = [0u8; 19];
    for &at in &ORDER[..counts] {
        short[at] = bits.take(3)? as u8;
    }
    let codes = Codes::new(&short)?;
    let mut lengths = [0u8; 286 + 30];
    let (mut at, all) = (0, literals + distances);
    while at < all {
        let symbol = codes.next(bits)?;
        let (value, times) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 if at == 0 => {
                return corrupt!("a compressed table repeats a length before its first");
            }
            16 => (lengths[at - 1], 3 + bits.take(2)? as usize),
            17 => (0, 3 + bits.take(3)? as usize),
            _ => (0, 11 + bits.take(7)? as usize),
        };
        if at + times > all {
            return corrupt!("a compressed table has more lengths than symbols");
        }
        lengths[at..at + times].fill(value);
        at += times;
    }
    if lengths[256] == 0 {
        return corrupt!("a compressed table has no code for the end");
    }
    Ok((Codes::new(&lengths[..literals])?, Codes::new(&lengths[literals..all])?))
}

fn coded(bits: &mut Bits, out: &mut Vec<u8>, limit: usize, literals: &Codes, distances: &Codes) -> Read<()> {
    loop {
        let symbol = literals.next(bits)? as usize;
        if symbol < 256 {
            if out.len() == limit {
                return corrupt!("compressed bytes come to more than the {limit} they claim");
            }
            out.push(symbol as u8);
            continue;
        }
        if symbol == 256 {
            return Ok(());
        }
        let Some(&(base, extra)) = LENGTHS.get(symbol - 257) else {
            return corrupt!("compressed bytes hold a length Deflate has none of");
        };
        let length = base as usize + bits.take(extra as u32)? as usize;
        let Some(&(base, extra)) = DISTANCES.get(distances.next(bits)? as usize) else {
            return corrupt!("compressed bytes hold a distance Deflate has none of");
        };
        let distance = base as usize + bits.take(extra as u32)? as usize;
        if distance > out.len() {
            return corrupt!("compressed bytes point before their start");
        }
        if out.len() + length > limit {
            return corrupt!("compressed bytes come to more than the {limit} they claim");
        }
        let from = out.len() - distance;
        if distance >= length {
            out.extend_from_within(from..from + length);
        } else {
            (from..from + length).for_each(|at| out.push(out[at]));
        }
    }
}
