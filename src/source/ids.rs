//! Which row a node's id is in. Ids lie in runs with large gaps between them, since a source never gives one
//! out twice, so the table is pages of 64 ids. A list says where the pages of the lower ids are, for as far as it stays
//! smaller than the pages themselves, and the pages past it are found by hash. So the table takes memory for the nodes there
//! are, whatever their ids.

pub const NO_ROW: u32 = u32::MAX;

const PAGE: u64 = 64;
const EMPTY: u64 = u64::MAX;

#[derive(Clone)]
pub struct Ids {
    /// Where each of the first pages is, or `NO_ROW`.
    near: Vec<u32>,
    /// The pages past those: which one each place holds, and where it is.
    keys: Vec<u64>,
    at: Vec<u32>,
    far: usize,
    pages: Vec<[u32; PAGE as usize]>,
}

impl Default for Ids {
    fn default() -> Self {
        Ids { near: Vec::new(), keys: vec![EMPTY; 16], at: vec![0; 16], far: 0, pages: Vec::new() }
    }
}

impl Ids {
    #[inline]
    fn place(&self, key: u64) -> usize {
        let mask = self.keys.len() - 1;
        let mut at = (key.wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 32) as usize & mask;
        while self.keys[at] != key && self.keys[at] != EMPTY {
            at = (at + 1) & mask;
        }
        at
    }

    /// The row of an id, or `NO_ROW`.
    #[inline]
    pub fn row(&self, id: u64) -> u32 {
        let page = self.page(id / PAGE);
        if page == NO_ROW { NO_ROW } else { self.pages[page as usize][(id % PAGE) as usize] }
    }

    #[inline]
    fn page(&self, key: u64) -> u32 {
        if key < self.near.len() as u64 {
            return self.near[key as usize];
        }
        let place = self.place(key);
        if self.keys[place] == EMPTY { NO_ROW } else { self.at[place] }
    }

    #[inline]
    pub fn set(&mut self, id: u64, row: u32) {
        let mut page = self.page(id / PAGE);
        if page == NO_ROW {
            if row == NO_ROW {
                return;
            }
            page = self.add_page(id / PAGE);
        }
        self.pages[page as usize][(id % PAGE) as usize] = row;
    }

    #[cold]
    fn add_page(&mut self, key: u64) -> u32 {
        let page = self.pages.len() as u32;
        self.pages.push([NO_ROW; PAGE as usize]);
        // The near list may grow to four bytes for each 64 of the pages.
        let most = (self.pages.len() as u64 * 16).max(256);
        if key >= self.near.len() as u64 && key < most {
            let before = self.near.len() as u64;
            self.near.resize((key as usize + 1).next_power_of_two().min(most as usize), NO_ROW);
            let here = before..self.near.len() as u64;
            if self.keys.iter().any(|key| here.contains(key)) {
                self.hash_again(self.keys.len());
            }
        }
        if key < self.near.len() as u64 {
            self.near[key as usize] = page;
        } else {
            if (self.far + 1) * 2 > self.keys.len() {
                self.hash_again(self.keys.len() * 2);
            }
            self.put_far(key, page);
        }
        page
    }

    fn put_far(&mut self, key: u64, page: u32) {
        let place = self.place(key);
        (self.keys[place], self.at[place]) = (key, page);
        self.far += 1;
    }

    /// Puts every page where it is found now: in the near list, or in a hashed one of this size.
    fn hash_again(&mut self, size: usize) {
        let keys = std::mem::replace(&mut self.keys, vec![EMPTY; size]);
        let at = std::mem::replace(&mut self.at, vec![0; size]);
        self.far = 0;
        for (key, page) in keys.into_iter().zip(at) {
            if key < self.near.len() as u64 {
                self.near[key as usize] = page;
            } else if key != EMPTY {
                self.put_far(key, page);
            }
        }
    }

    /// Every id and its row, the lowest id first.
    pub fn in_order(&self) -> impl Iterator<Item = (u64, u32)> + '_ {
        let near = self.near.iter().zip(0..).filter(|&(&page, _)| page != NO_ROW).map(|(&page, key)| (key, page));
        let mut far: Vec<(u64, u32)> =
            self.keys.iter().zip(&self.at).filter(|&(&key, _)| key != EMPTY).map(|(&key, &at)| (key, at)).collect();
        far.sort_unstable();
        near.chain(far).flat_map(move |(key, at)| {
            self.pages[at as usize]
                .iter()
                .enumerate()
                .filter(|&(_, &row)| row != NO_ROW)
                .map(move |(i, &row)| (key * PAGE + i as u64, row))
        })
    }

    pub fn memory(&self) -> usize {
        self.keys.capacity() * 8 + (self.near.capacity() + self.at.capacity()) * 4 + self.pages.capacity() * PAGE as usize * 4
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;
    use std::collections::BTreeMap;

    #[test]
    fn ids_anywhere_are_found_and_listed_in_order() {
        let (mut ids, mut by_hand, mut chance) = (Ids::default(), BTreeMap::new(), Chance::new(1));
        for row in 0..20_000u32 {
            let id = match chance.up_to(3) {
                0 => chance.up_to(5_000),
                1 => (1 << 40) + chance.up_to(100_000),
                _ => chance.up_to(crate::Id::MOST),
            };
            if chance.up_to(4) == 0 {
                ids.set(id, NO_ROW);
                by_hand.remove(&id);
            } else {
                ids.set(id, row);
                by_hand.insert(id, row);
            }
        }
        by_hand.iter().for_each(|(&id, &row)| assert_eq!(ids.row(id), row));
        assert!(ids.in_order().eq(by_hand.iter().map(|(&id, &row)| (id, row))));
        assert_eq!(ids.row(crate::Id::MOST), NO_ROW);
    }
}
