//! Compressing to raw Deflate (RFC 1951), from level 1, the fastest, to 9, the smallest.

use super::inflate::{DISTANCES, LENGTHS, ORDER};

const WINDOW: usize = 1 << 15;
const HASH: u32 = 15;
const NONE: u32 = u32::MAX;
/// How many literals and matches share one set of codes.
const RUN: usize = 1 << 15;

/// How long a chain of places with the same start is followed, and how long a match ends the search.
fn effort(level: u8) -> (usize, usize, bool) {
    match level {
        0 | 1 => (4, 16, false),
        2 => (8, 24, false),
        3 => (16, 32, false),
        4 => (16, 32, true),
        5 => (32, 64, true),
        6 => (96, 128, true),
        7 => (192, 192, true),
        8 => (512, 258, true),
        _ => (2048, 258, true),
    }
}

/// The bytes compressed. A run that comes out larger than it was is stored as it is, so the result is
/// never more than a few bytes longer.
pub fn deflate(bytes: &[u8], level: u8) -> Vec<u8> {
    let mut out = Bits { bytes: Vec::with_capacity(bytes.len() / 2 + 16), held: 0, count: 0 };
    let (depth, enough, lazy) = effort(level);
    let mut find = Find { bytes, head: vec![NONE; 1 << HASH], previous: vec![NONE; WINDOW.min(bytes.len().max(1))], depth, enough };
    let mut items: Vec<u32> = Vec::with_capacity(RUN.min(bytes.len()) + 1);
    let (mut at, mut start) = (0, 0);
    while at < bytes.len() {
        let (mut length, mut distance) = find.longest(at, 0);
        find.add(at);
        if length == 0 {
            items.push(bytes[at] as u32);
            at += 1;
        } else {
            while lazy && length < enough && at + 1 < bytes.len() {
                let (longer, back) = find.longest(at + 1, length);
                if longer <= length {
                    break;
                }
                items.push(bytes[at] as u32);
                at += 1;
                find.add(at);
                (length, distance) = (longer, back);
            }
            items.push((distance as u32) << 16 | length as u32);
            (at + 1..at + length).for_each(|inside| find.add(inside));
            at += length;
        }
        if items.len() >= RUN - 1 || at >= bytes.len() {
            out.run(&items, &bytes[start..at], at >= bytes.len());
            items.clear();
            start = at;
        }
    }
    if bytes.is_empty() {
        out.run(&[], &[], true);
    }
    out.done()
}

struct Find<'a> {
    bytes: &'a [u8],
    /// The newest place that starts with each hash, and for each place the one before it.
    head: Vec<u32>,
    previous: Vec<u32>,
    depth: usize,
    enough: usize,
}

impl Find<'_> {
    #[inline]
    fn hash(&self, at: usize) -> Option<usize> {
        let four = self.bytes.get(at..at + 4)?;
        let value = u32::from_le_bytes(four.try_into().unwrap());
        Some((value.wrapping_mul(0x9E3779B1) >> (32 - HASH)) as usize)
    }

    #[inline]
    fn add(&mut self, at: usize) {
        if let Some(hash) = self.hash(at) {
            let room = self.previous.len();
            self.previous[at % room] = self.head[hash];
            self.head[hash] = at as u32;
        }
    }

    /// The longest earlier run that starts as the bytes at `at` do and is longer than `than`, and how far back.
    fn longest(&self, at: usize, than: usize) -> (usize, usize) {
        let Some(hash) = self.hash(at) else {
            return (0, 0);
        };
        let rest = &self.bytes[at..self.bytes.len().min(at + 258)];
        let (mut best, mut back) = (than.max(3), 0);
        let mut from = self.head[hash];
        for _ in 0..self.depth {
            if from == NONE || from as usize >= at || at - from as usize > WINDOW - 1 || best >= rest.len() {
                break;
            }
            let there = from as usize;
            if self.bytes[there + best] == rest[best] {
                let length = same(&self.bytes[there..], rest);
                if length > best {
                    (best, back) = (length, at - there);
                    if length >= self.enough {
                        break;
                    }
                }
            }
            let before = self.previous[there % self.previous.len()];
            if before != NONE && before >= from {
                break;
            }
            from = before;
        }
        if back == 0 { (0, 0) } else { (best, back) }
    }
}

#[inline]
fn same(a: &[u8], b: &[u8]) -> usize {
    let most = a.len().min(b.len());
    let mut at = 0;
    while at + 8 <= most {
        let x = u64::from_le_bytes(a[at..at + 8].try_into().unwrap()) ^ u64::from_le_bytes(b[at..at + 8].try_into().unwrap());
        if x != 0 {
            return at + (x.trailing_zeros() / 8) as usize;
        }
        at += 8;
    }
    while at < most && a[at] == b[at] {
        at += 1;
    }
    at
}

struct Bits {
    bytes: Vec<u8>,
    held: u64,
    count: u32,
}

impl Bits {
    #[inline]
    fn put(&mut self, value: u32, count: u32) {
        self.held |= (value as u64) << self.count;
        self.count += count;
        while self.count >= 8 {
            self.bytes.push(self.held as u8);
            self.held >>= 8;
            self.count -= 8;
        }
    }

    fn done(mut self) -> Vec<u8> {
        if self.count > 0 {
            self.bytes.push(self.held as u8);
        }
        self.bytes
    }

    /// Writes one run of literals and matches in the cheapest of its three forms.
    fn run(&mut self, items: &[u32], bytes: &[u8], last: bool) {
        let (mut literals, mut distances) = ([0u32; 286], [0u32; 30]);
        literals[256] = 1;
        let mut extra = 0u64;
        for &item in items {
            if item < 1 << 16 {
                literals[item as usize] += 1;
            } else {
                let (l, d) = (length_code(item as u16), distance_code((item >> 16) as u16));
                literals[257 + l] += 1;
                distances[d] += 1;
                extra += LENGTHS[l].1 as u64 + DISTANCES[d].1 as u64;
            }
        }
        let fixed_literals: [u8; 286] = std::array::from_fn(|s| match s {
            0..=143 => 8,
            144..=255 => 9,
            256..=279 => 7,
            _ => 8,
        });
        let own_literals = lengths::<286>(&literals, 15);
        let own_distances = lengths::<30>(&distances, 15);
        let table = Table::new(&own_literals, &own_distances);
        let cost = |l: &[u8], d: &[u8]| {
            extra
                + literals.iter().zip(l).map(|(&n, &b)| n as u64 * b as u64).sum::<u64>()
                + distances.iter().zip(d).map(|(&n, &b)| n as u64 * b as u64).sum::<u64>()
        };
        let own = table.cost() + cost(&own_literals, &own_distances);
        let fixed = cost(&fixed_literals, &[5; 30]);
        let stored = (bytes.len() as u64 + 5 * (bytes.len() as u64 / 65535 + 1)) * 8;
        if stored <= own.min(fixed) {
            self.stored(bytes, last);
        } else if fixed <= own {
            self.put(last as u32 | 1 << 1, 3);
            self.coded(items, &fixed_literals, &[5; 30], true);
        } else {
            self.put(last as u32 | 2 << 1, 3);
            table.write(self);
            self.coded(items, &own_literals, &own_distances, false);
        }
    }

    fn stored(&mut self, bytes: &[u8], last: bool) {
        let mut parts = bytes.chunks(65535).peekable();
        if bytes.is_empty() {
            self.stored_part(&[], last);
        }
        while let Some(part) = parts.next() {
            self.stored_part(part, last && parts.peek().is_none());
        }
    }

    fn stored_part(&mut self, part: &[u8], last: bool) {
        self.put(last as u32, 3);
        if self.count > 0 {
            self.put(0, 8 - self.count);
        }
        self.put(part.len() as u32, 16);
        self.put(!(part.len() as u32) & 0xFFFF, 16);
        self.bytes.extend_from_slice(part);
    }

    fn coded(&mut self, items: &[u32], literals: &[u8], distances: &[u8], fixed: bool) {
        // The fixed table has two symbols no data uses, and their codes lie between the others.
        let mut whole = [0u8; 288];
        whole[..286].copy_from_slice(literals);
        if fixed {
            whole[286..].fill(8);
        }
        let (l, d) = (codes(&whole), codes(distances));
        for &item in items {
            if item < 1 << 16 {
                self.put(l[item as usize], literals[item as usize] as u32);
                continue;
            }
            let (length, distance) = (item as u16, (item >> 16) as u16);
            let code = length_code(length);
            self.put(l[257 + code], literals[257 + code] as u32);
            self.put((length - LENGTHS[code].0) as u32, LENGTHS[code].1 as u32);
            let code = distance_code(distance);
            self.put(d[code], distances[code] as u32);
            self.put((distance - DISTANCES[code].0) as u32, DISTANCES[code].1 as u32);
        }
        self.put(l[256], literals[256] as u32);
    }
}

fn length_code(length: u16) -> usize {
    if length == 258 { 28 } else { LENGTHS[..28].partition_point(|&(base, _)| base <= length) - 1 }
}

fn distance_code(distance: u16) -> usize {
    if distance <= 4 {
        return distance as usize - 1;
    }
    let (value, bits) = (distance as usize - 1, (distance - 1).ilog2() as usize);
    2 * bits + (value >> (bits - 1) & 1)
}

/// How long each symbol's code is, no longer than `most`, by how often it comes.
fn lengths<const N: usize>(counts: &[u32; N], most: usize) -> [u8; N] {
    let mut out = [0u8; N];
    let mut used: Vec<(u64, usize)> = counts.iter().enumerate().filter(|&(_, &n)| n > 0).map(|(s, &n)| (n as u64, s)).collect();
    if used.len() < 2 {
        // A table of one code is one bit long. One with none has a code all the same, for readers that want one.
        out[used.first().map_or(0, |&(_, s)| s)] = 1;
        return out;
    }
    used.sort_unstable();
    // The two rarest are joined until one is left, with joined ones kept in the order they were made.
    let n = used.len();
    let mut weight: Vec<u64> = used.iter().map(|&(w, _)| w).collect();
    let mut parent = vec![0usize; 2 * n - 1];
    let (mut leaf, mut joined) = (0, n);
    for made in n..2 * n - 1 {
        let mut sum = 0;
        for _ in 0..2 {
            let take_leaf = leaf < n && (joined >= made || weight[leaf] <= weight[joined]);
            let one = if take_leaf { &mut leaf } else { &mut joined };
            sum += weight[*one];
            parent[*one] = made;
            *one += 1;
        }
        weight.push(sum);
    }
    let mut depth = vec![0usize; 2 * n - 1];
    let mut of_length = vec![0u32; most + 1];
    for at in (0..2 * n - 2).rev() {
        depth[at] = depth[parent[at]] + 1;
        if at < n {
            of_length[depth[at].min(most)] += 1;
        }
    }
    // Codes cut to `most` take more room than there is, so shorter ones are made longer until all fit.
    let mut room: i64 = of_length.iter().enumerate().skip(1).map(|(l, &c)| (c as i64) << (most - l)).sum::<i64>() - (1 << most);
    while room > 0 {
        let longer = (1..most).rev().find(|&l| of_length[l] > 0).unwrap();
        of_length[longer] -= 1;
        of_length[longer + 1] += 1;
        room -= 1 << (most - longer - 1);
    }
    while room < 0 {
        // Making room may overshoot, and the longest codes take what is left.
        let shorter = (2..=most).rev().find(|&l| of_length[l] > 0 && 1i64 << (most - l) <= -room).unwrap();
        of_length[shorter] -= 1;
        of_length[shorter - 1] += 1;
        room += 1 << (most - shorter);
    }
    let mut symbols = used.iter();
    for length in (1..=most).rev() {
        for _ in 0..of_length[length] {
            out[symbols.next().unwrap().1] = length as u8;
        }
    }
    out
}

/// Each symbol's code, its bits turned round, as they are written lowest first.
fn codes(lengths: &[u8]) -> Vec<u32> {
    let mut count = [0u32; 17];
    lengths.iter().for_each(|&l| count[l as usize] += 1);
    count[0] = 0;
    let (mut code, mut next) = (0, [0u32; 17]);
    for length in 1..16 {
        next[length] = code;
        code = (code + count[length]) << 1;
    }
    lengths
        .iter()
        .map(|&length| {
            if length == 0 {
                return 0;
            }
            let code = next[length as usize];
            next[length as usize] += 1;
            code.reverse_bits() >> (32 - length as u32)
        })
        .collect()
}

/// The lengths of a run's own codes, as Deflate writes them before it.
struct Table {
    literals: usize,
    distances: usize,
    /// A symbol of the short table, with what follows it and in how many bits.
    items: Vec<(u8, u8, u8)>,
    short: [u8; 19],
    counts: usize,
}

impl Table {
    fn new(literal: &[u8; 286], distance: &[u8; 30]) -> Table {
        let literals = literal.iter().rposition(|&l| l > 0).unwrap().max(256) + 1;
        let distances = distance.iter().rposition(|&l| l > 0).unwrap_or(0) + 1;
        let all: Vec<u8> = literal[..literals].iter().chain(&distance[..distances]).copied().collect();
        let mut items = Vec::new();
        let mut at = 0;
        while at < all.len() {
            let run = all[at..].iter().take_while(|&&l| l == all[at]).count();
            let used = match (all[at], run) {
                (0, 11..) => {
                    let n = run.min(138);
                    items.push((18, n as u8 - 11, 7));
                    n
                }
                (0, 3..) => {
                    items.push((17, run as u8 - 3, 3));
                    run
                }
                (length, 4..) => {
                    let n = (run - 1).min(6);
                    items.push((length, 0, 0));
                    items.push((16, n as u8 - 3, 2));
                    n + 1
                }
                (length, _) => {
                    items.push((length, 0, 0));
                    1
                }
            };
            at += used;
        }
        let mut counts = [0u32; 19];
        items.iter().for_each(|&(symbol, ..)| counts[symbol as usize] += 1);
        let short = lengths::<19>(&counts, 7);
        let counts = ORDER.iter().rposition(|&s| short[s] > 0).unwrap().max(3) + 1;
        Table { literals, distances, items, short, counts }
    }

    fn cost(&self) -> u64 {
        14 + 3 * self.counts as u64
            + self.items.iter().map(|&(s, _, bits)| self.short[s as usize] as u64 + bits as u64).sum::<u64>()
    }

    fn write(&self, into: &mut Bits) {
        into.put(self.literals as u32 - 257, 5);
        into.put(self.distances as u32 - 1, 5);
        into.put(self.counts as u32 - 4, 4);
        ORDER[..self.counts].iter().for_each(|&s| into.put(self.short[s] as u32, 3));
        let codes = codes(&self.short);
        for &(symbol, value, bits) in &self.items {
            into.put(codes[symbol as usize], self.short[symbol as usize] as u32);
            into.put(value as u32, bits as u32);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::inflate::inflate;
    use super::*;
    use crate::chance::Chance;

    fn both_ways(bytes: &[u8]) {
        for level in [1, 3, 6, 9] {
            let packed = deflate(bytes, level);
            assert!(inflate(&packed, bytes.len()).unwrap() == bytes, "{} bytes at level {level}", bytes.len());
            assert!(packed.len() <= bytes.len() + 5 * (bytes.len() / (RUN - 1) + 2));
        }
    }

    #[test]
    fn bytes_come_back_whatever_they_hold() {
        let mut chance = Chance::new(7);
        both_ways(&[]);
        both_ways(b"a");
        both_ways(&vec![0; 300_000]);
        for length in [2usize, 3, 4, 5, 63, 258, 259, 70_000, 200_000] {
            both_ways(&(0..length).map(|_| chance.up_to(256) as u8).collect::<Vec<_>>());
            both_ways(&(0..length).map(|_| b'a' + chance.up_to(3) as u8).collect::<Vec<_>>());
            both_ways(&(0..length).map(|i| (i * i / 997) as u8).collect::<Vec<_>>());
        }
        // Symbols as rare as one another twice over ask for codes longer than Deflate has.
        let mut steep = Vec::new();
        (0..22).for_each(|s| steep.extend(std::iter::repeat_n(s as u8, 1 << s.min(17))));
        both_ways(&steep);
    }

    #[test]
    fn damaged_bytes_are_refused_or_read_as_something_of_the_right_length() {
        let mut chance = Chance::new(3);
        let text: Vec<u8> = (0..5000).map(|i| b"the quick brown fox"[i * 7 % 19 + i % 1]).collect();
        let packed = deflate(&text, 6);
        for _ in 0..3000 {
            let mut bad = packed.clone();
            let at = chance.up_to(bad.len() as u64) as usize;
            bad[at] ^= 1 << chance.up_to(8);
            if let Ok(read) = inflate(&bad, text.len()) {
                assert_eq!(read.len(), text.len());
            }
            assert!(inflate(&packed[..at], text.len()).is_err());
        }
    }
}
