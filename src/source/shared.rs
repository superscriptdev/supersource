//! A table that the states of a source share. [`Shared::share`] makes one that holds what this one holds, whatever its size,
//! and each goes on as it was: whichever of them is changed copies the page it changes, and adds elements after the run they
//! share.
//!
//! While nothing else holds it, the table is one run and is read and written as a `Vec` is. Once it is shared, a change to an
//! element copies the page of 32 KiB it lies in, once, and new elements go into a tail of their own. The first change after
//! every other holder is let go of puts the pages and the tail back into the run. A run of elements that something reads as
//! one, such as a node's children, never lies in two pieces: it is written in place only while it is the table's own
//! ([`Shared::owns`]), and copied to the end before that.
//!
//! Sharing takes the table to change, so each table knows by a field of its own whether it was shared, and asks the count of
//! holders only then. Nothing in it changes behind `&self`, so the compiler keeps what it read of a source while it reads on.
//! A clone is a copy of its own.

use std::ops::{Index, IndexMut};
use std::sync::Arc;
use std::sync::atomic::{Ordering, fence};

/// While the table is alone and lies in one run, `room` is the capacity of `base`, `own` the number of elements and `held` 0,
/// and an element is read and written as in a `Vec`. While it is not, `room` and `own` are 0, `held` is the number of
/// elements, and every change goes the long way.
pub(crate) struct Shared<T: Copy> {
    /// Where the elements of `base` lie.
    at: *mut T,
    /// How many elements there are, while the table is alone in one run.
    own: usize,
    /// How many elements there are, while it is not.
    held: usize,
    /// Below this, an element lies in `base` and nowhere else.
    flat: usize,
    /// How many elements `base` has room for, while the table is alone in one run.
    room: usize,
    /// How many of the elements lie in `base`, while `room` is 0.
    base_len: usize,
    /// Whether another table may hold `base`, since it was shared and this one did not find itself alone since.
    shared: bool,
    /// Its length is brought up to date before it is changed, and the table's own says how many there are.
    base: Arc<Vec<T>>,
    /// What the table holds apart from `base`, while it has anything there.
    apart: Option<Box<Apart<T>>>,
}

/// The elements of a table that lie apart from the run it shares.
#[derive(Clone)]
struct Apart<T> {
    /// A bit for each page of `base` that `pages` holds a later copy of.
    dirty: Vec<u64>,
    /// Those copies, by page.
    pages: Vec<(usize, Arc<[T]>)>,
    /// The elements from `base_len` on, while `base` is shared.
    tail: Vec<T>,
}

impl<T> Default for Apart<T> {
    fn default() -> Self {
        Apart { dirty: Vec::new(), pages: Vec::new(), tail: Vec::new() }
    }
}

// The elements lie behind `Arc`s, and are written only while this table alone holds them, through `&mut self`.
unsafe impl<T: Copy + Send + Sync> Send for Shared<T> {}
unsafe impl<T: Copy + Send + Sync> Sync for Shared<T> {}

impl<T: Copy> Shared<T> {
    /// How many elements a page holds: as many as fill 32 KiB, rounded down to a power of two.
    const SHIFT: u32 = {
        let fit = 32768 / if size_of::<T>() == 0 { 1 } else { size_of::<T>() };
        if fit <= 1 { 0 } else { fit.ilog2() }
    };
    const PAGE: usize = 1 << Self::SHIFT;

    pub fn new() -> Self {
        Self::from(Vec::new())
    }

    pub fn with_capacity(capacity: usize) -> Self {
        Self::from(Vec::with_capacity(capacity))
    }

    pub fn from(mut all: Vec<T>) -> Self {
        // A `Vec` with no room is empty, and so is a table with no room.
        let (at, len, room) = (all.as_mut_ptr(), all.len(), all.capacity());
        Shared { at, own: len, held: 0, flat: len, room, base_len: len, shared: false, base: Arc::new(all), apart: None }
    }

    /// The elements from `base_len` on.
    fn tail(&self) -> &[T] {
        self.apart.as_ref().map_or(&[], |apart| &apart.tail)
    }

    fn apart_mut(&mut self) -> &mut Apart<T> {
        self.apart.get_or_insert_with(Default::default)
    }

    #[inline(always)]
    pub fn len(&self) -> usize {
        self.own + self.held
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline(always)]
    pub fn get(&self, at: usize) -> Option<&T> {
        if at < self.flat {
            // `flat` never passes the elements of `base`.
            return Some(unsafe { &*self.at.add(at) });
        }
        if at >= self.len() {
            return None;
        }
        self.get_apart(at)
    }

    /// An element that lies in the run every table that shares it reads alike, or nothing.
    #[inline(always)]
    pub fn get_flat(&self, at: usize) -> Option<&T> {
        (at < self.flat).then(|| unsafe { &*self.at.add(at) })
    }

    #[cold]
    #[inline(never)]
    fn get_apart(&self, at: usize) -> Option<&T> {
        if at >= self.len() {
            return None;
        }
        if at >= self.base_len {
            return Some(&self.tail()[at - self.base_len]);
        }
        match self.page(at >> Self::SHIFT) {
            Some(page) => Some(&page[at & (Self::PAGE - 1)]),
            // An element of `base` that no page holds a copy of.
            None => Some(unsafe { &*self.at.add(at) }),
        }
    }

    fn is_dirty(&self, page: usize) -> bool {
        let Some(apart) = &self.apart else { return false };
        apart.dirty.get(page / 64).is_some_and(|bits| bits >> (page % 64) & 1 != 0)
    }

    fn page(&self, page: usize) -> Option<&Arc<[T]>> {
        if !self.is_dirty(page) {
            return None;
        }
        let pages = &self.apart.as_ref()?.pages;
        let at = pages.binary_search_by_key(&page, |&(one, _)| one).expect("a dirty page is held");
        Some(&pages[at].1)
    }

    /// `count` elements from `start` on, which lie together.
    #[inline(always)]
    pub fn run(&self, start: usize, count: usize) -> &[T] {
        if start + count <= self.flat {
            return unsafe { std::slice::from_raw_parts(self.at.add(start), count) };
        }
        self.run_apart(start, count)
    }

    #[cold]
    #[inline(never)]
    fn run_apart(&self, start: usize, count: usize) -> &[T] {
        let end = start.checked_add(count).filter(|&end| end <= self.len());
        let Some(end) = end else { out_of_range(start.saturating_add(count), self.len()) };
        if count == 0 {
            return &[];
        }
        if start >= self.base_len {
            return &self.tail()[start - self.base_len..][..count];
        }
        if end <= self.base_len {
            let (first, last) = (start >> Self::SHIFT, (end - 1) >> Self::SHIFT);
            if (first..=last).all(|page| !self.is_dirty(page)) {
                return unsafe { std::slice::from_raw_parts(self.at.add(start), count) };
            }
            if first == last {
                return &self.page(first).unwrap()[start & (Self::PAGE - 1)..][..count];
            }
        }
        panic!("a run of a table lies in two pieces")
    }

    /// Every element, as the runs they lie in.
    pub fn pieces(&self) -> impl Iterator<Item = &[T]> + '_ {
        let len = self.len();
        let base_len = if self.room != 0 { self.own } else { self.base_len };
        let in_base = len.min(base_len);
        let flat = unsafe { std::slice::from_raw_parts(self.at, self.flat.min(in_base)) };
        let pages = (self.flat.min(in_base)..in_base).step_by(Self::PAGE).map(move |start| {
            let end = (start + Self::PAGE).min(in_base);
            match self.page(start >> Self::SHIFT) {
                Some(page) => &page[..end - start],
                None => unsafe { std::slice::from_raw_parts(self.at.add(start), end - start) },
            }
        });
        let tail = &self.tail()[..len.saturating_sub(base_len)];
        std::iter::once(flat).chain(pages).chain(std::iter::once(tail)).filter(|piece| !piece.is_empty())
    }

    pub fn iter(&self) -> impl Iterator<Item = &T> + '_ {
        self.pieces().flatten()
    }

    /// The elements as one run, while they lie in one.
    pub fn as_slice(&self) -> Option<&[T]> {
        let len = self.len();
        (self.flat == len).then(|| unsafe { std::slice::from_raw_parts(self.at, len) })
    }

    // ---- changes ---------------------------------------------------------------------------------------

    /// Whether nothing else holds the table. Then it lies in one run.
    #[inline]
    fn alone(&mut self) -> bool {
        if self.room != 0 {
            return true;
        }
        self.alone_again()
    }

    #[cold]
    #[inline(never)]
    fn alone_again(&mut self) -> bool {
        if self.shared {
            // There are no weak pointers, so a count of one is this table's own.
            if Arc::strong_count(&self.base) != 1 {
                return false;
            }
            // What the tables that were let go of read happened before this.
            fence(Ordering::Acquire);
            self.shared = false;
        }
        if !self.is_plain() {
            self.flatten();
        } else if self.base.capacity() > 0 {
            (self.own, self.held, self.flat, self.room) = (self.held, 0, self.held, self.base.capacity());
        }
        if self.room == 0 {
            // Room for one, so that `room` says the table is alone.
            self.base_mut().reserve(1);
            self.sync();
        }
        true
    }

    /// `base`, to change, with its length brought up to date. Only while the table is alone.
    fn base_mut(&mut self) -> &mut Vec<T> {
        debug_assert!(Arc::strong_count(&self.base) == 1);
        self.settle();
        let base = unsafe { &mut *(Arc::as_ptr(&self.base) as *mut Vec<T>) };
        // The elements up to `base_len` were written.
        unsafe { base.set_len(self.base_len) };
        base
    }

    /// Brings `base_len` up to date, which elements added while the table lay in one run leave behind.
    fn settle(&mut self) {
        if self.room != 0 {
            self.base_len = self.own;
        }
    }

    /// Takes what `base` is after it was changed, alone.
    fn sync(&mut self) {
        let base = unsafe { &mut *(Arc::as_ptr(&self.base) as *mut Vec<T>) };
        let (at, len, room) = (base.as_mut_ptr(), base.len(), base.capacity());
        // With no room, it has no element either.
        (self.at, self.own, self.held, self.base_len, self.flat, self.room) = (at, len, 0, len, len, room);
    }

    /// Puts the pages and the tail into `base`. Only while the table is alone.
    fn flatten(&mut self) {
        let (apart, len) = (self.apart.take().unwrap_or_default(), self.len());
        let base = self.base_mut();
        for (page, copy) in apart.pages {
            let start = page << Self::SHIFT;
            let count = copy.len().min(base.len().saturating_sub(start));
            base[start..start + count].copy_from_slice(&copy[..count]);
        }
        base.truncate(len);
        base.extend_from_slice(&apart.tail);
        self.sync();
    }

    /// Whether every element lies in `base` as it stands, while the table is not alone in one run.
    fn is_plain(&self) -> bool {
        self.apart.as_ref().is_none_or(|apart| apart.pages.is_empty() && apart.tail.is_empty()) && self.held == self.base_len
    }

    #[inline]
    pub fn at_mut(&mut self, at: usize) -> &mut T {
        if at < self.own {
            return unsafe { &mut *self.at.add(at) };
        }
        self.at_mut_apart(at)
    }

    #[cold]
    #[inline(never)]
    fn at_mut_apart(&mut self, at: usize) -> &mut T {
        if at >= self.len() {
            out_of_range(at, self.len());
        }
        if self.alone() {
            return unsafe { &mut *self.at.add(at) };
        }
        if at >= self.base_len {
            let base_len = self.base_len;
            return &mut self.apart_mut().tail[at - base_len];
        }
        &mut self.own_page(at >> Self::SHIFT)[at & (Self::PAGE - 1)]
    }

    /// A page of `base` as this table's own copy, while another table shares `base`.
    fn own_page(&mut self, page: usize) -> &mut [T] {
        let (start, base, base_len) = (page << Self::SHIFT, self.at, self.base_len);
        let apart = self.apart.get_or_insert_with(Default::default);
        let at = match apart.pages.binary_search_by_key(&page, |&(one, _)| one) {
            Ok(at) => at,
            Err(at) => {
                let end = (start + Self::PAGE).min(base_len);
                let copy: Arc<[T]> = unsafe { std::slice::from_raw_parts(base.add(start), end - start) }.into();
                apart.pages.insert(at, (page, copy));
                if apart.dirty.len() <= page / 64 {
                    apart.dirty.resize(page / 64 + 1, 0);
                }
                apart.dirty[page / 64] |= 1 << (page % 64);
                self.flat = self.flat.min(start);
                at
            }
        };
        let copy = &mut self.apart.as_mut().unwrap().pages[at].1;
        if Arc::get_mut(copy).is_none() {
            *copy = Arc::from(&copy[..]);
        }
        Arc::get_mut(copy).unwrap()
    }

    /// Whether a run from `start` on may be written in place, since no other table holds it.
    #[inline]
    pub fn owns(&mut self, start: usize) -> bool {
        self.room != 0 || start >= self.base_len || self.alone_again()
    }

    /// Where the elements begin that a run may be added after, so that it is the table's own.
    #[inline]
    pub fn owned_from(&mut self) -> usize {
        if self.alone() { 0 } else { self.base_len }
    }

    /// The same run to change, which the table owns.
    #[inline]
    pub fn run_mut(&mut self, start: usize, count: usize) -> &mut [T] {
        if start.checked_add(count).is_some_and(|end| end <= self.own) {
            return unsafe { std::slice::from_raw_parts_mut(self.at.add(start), count) };
        }
        self.run_mut_apart(start, count)
    }

    #[cold]
    #[inline(never)]
    fn run_mut_apart(&mut self, start: usize, count: usize) -> &mut [T] {
        if start.checked_add(count).is_none_or(|end| end > self.len()) {
            out_of_range(start.saturating_add(count), self.len());
        }
        if self.alone() {
            return unsafe { std::slice::from_raw_parts_mut(self.at.add(start), count) };
        }
        assert!(start >= self.base_len || count == 0, "a run that another table holds is written in place");
        if count == 0 {
            return &mut [];
        }
        let from = start - self.base_len;
        &mut self.apart_mut().tail[from..][..count]
    }

    /// Every element in one run to change, copied first while another table holds any of them.
    #[inline]
    pub fn whole_mut(&mut self) -> &mut [T] {
        if !self.alone() {
            self.copied();
        }
        unsafe { std::slice::from_raw_parts_mut(self.at, self.own) }
    }

    /// Takes a copy of its own of every element, in one run.
    #[cold]
    #[inline(never)]
    fn copied(&mut self) {
        let mut all = Vec::with_capacity(self.len().max(1));
        self.pieces().for_each(|piece| all.extend_from_slice(piece));
        *self = Shared::from(all);
    }

    /// Takes `more` elements that were written after the others in `base`, while the table lies in one run. `base` takes its
    /// length when it is changed next, and `base_len` when the table stops lying in one run.
    #[inline(always)]
    fn grew(&mut self, more: usize) {
        self.own += more;
        self.flat = self.own;
    }

    /// Every element in one run to change, while the table is alone.
    pub fn alone_mut(&mut self) -> Option<&mut [T]> {
        self.alone().then(|| unsafe { std::slice::from_raw_parts_mut(self.at, self.own) })
    }

    #[inline]
    pub fn push(&mut self, value: T) {
        if self.own < self.room {
            // Within its capacity.
            unsafe { self.at.add(self.own).write(value) };
            self.grew(1);
            return;
        }
        self.push_apart(value);
    }

    #[cold]
    #[inline(never)]
    fn push_apart(&mut self, value: T) {
        if self.alone() {
            self.base_mut().push(value);
            self.sync();
        } else if self.held < self.base_len {
            self.held += 1;
            *self.at_mut(self.held - 1) = value;
        } else {
            self.apart_mut().tail.push(value);
            self.held += 1;
        }
    }

    #[inline]
    pub fn pop(&mut self) -> Option<T> {
        if self.own > 0 {
            self.own -= 1;
            self.flat = self.own;
            return Some(unsafe { *self.at.add(self.own) });
        }
        if self.held == 0 {
            return None;
        }
        self.pop_apart()
    }

    #[cold]
    #[inline(never)]
    fn pop_apart(&mut self) -> Option<T> {
        let last = *self.get(self.len() - 1)?;
        self.truncate(self.len() - 1);
        Some(last)
    }

    #[inline]
    pub fn truncate(&mut self, len: usize) {
        if len >= self.len() {
            return;
        }
        if self.room != 0 {
            // `base` takes its length when it is changed next.
            (self.own, self.flat) = (len, len);
            return;
        }
        self.truncate_apart(len);
    }

    #[cold]
    #[inline(never)]
    fn truncate_apart(&mut self, len: usize) {
        if self.alone() {
            self.base_mut().truncate(len);
            self.sync();
            return;
        }
        let keep = len.saturating_sub(self.base_len);
        if let Some(apart) = &mut self.apart {
            apart.tail.truncate(keep);
        }
        self.held = len;
        self.flat = self.flat.min(len);
    }

    #[inline]
    pub fn extend_from_slice(&mut self, values: &[T]) {
        if values.is_empty() {
            return;
        }
        if self.own + values.len() <= self.room {
            // Within its capacity, and `values` lies elsewhere, since `self` is borrowed whole.
            unsafe { std::ptr::copy_nonoverlapping(values.as_ptr(), self.at.add(self.own), values.len()) };
            self.grew(values.len());
            return;
        }
        self.extend_apart(values);
    }

    #[cold]
    #[inline(never)]
    fn extend_apart(&mut self, values: &[T]) {
        if self.alone() {
            self.base_mut().extend_from_slice(values);
            self.sync();
        } else if self.held >= self.base_len {
            self.apart_mut().tail.extend_from_slice(values);
            self.held += values.len();
        } else {
            values.iter().for_each(|&value| self.push(value));
        }
    }

    /// Adds a copy of a run at the end.
    pub fn extend_from_within(&mut self, start: usize, count: usize) {
        if count == 0 {
            return;
        }
        if start + count <= self.own && self.own + count <= self.room {
            // From the elements there are to the room after them.
            unsafe { std::ptr::copy_nonoverlapping(self.at.add(start), self.at.add(self.own), count) };
            self.grew(count);
        } else if self.alone() {
            self.base_mut().extend_from_within(start..start + count);
            self.sync();
        } else if start >= self.base_len && self.held >= self.base_len {
            let from = start - self.base_len;
            self.apart_mut().tail.extend_from_within(from..from + count);
            self.held += count;
        } else {
            let run: Vec<T> = (start..start + count).map(|at| self[at]).collect();
            self.extend_from_slice(&run);
        }
    }

    #[inline]
    pub fn resize(&mut self, len: usize, value: T) {
        if len > self.own && len <= self.room {
            (self.own..len).for_each(|at| unsafe { self.at.add(at).write(value) });
            self.grew(len - self.own);
            return;
        }
        if len != self.len() {
            self.resize_apart(len, value);
        }
    }

    #[cold]
    #[inline(never)]
    fn resize_apart(&mut self, len: usize, value: T) {
        let now = self.len();
        if len <= now {
            return self.truncate(len);
        }
        if self.alone() {
            self.base_mut().resize(len, value);
            self.sync();
        } else if self.held >= self.base_len {
            let base_len = self.base_len;
            self.apart_mut().tail.resize(len - base_len, value);
            self.held = len;
        } else {
            (now..len).for_each(|_| self.push(value));
        }
    }

    pub fn reserve(&mut self, more: usize) {
        if self.alone() {
            self.base_mut().reserve(more);
            self.sync();
        } else if self.held >= self.base_len {
            self.apart_mut().tail.reserve(more);
        }
    }

    /// The bytes it takes, with what it shares.
    pub fn memory(&self) -> usize {
        let apart = self.apart.as_ref().map_or(0, |apart| {
            let pages: usize = apart.pages.iter().map(|(_, page)| page.len()).sum();
            (pages + apart.tail.capacity()) * size_of::<T>() + apart.dirty.capacity() * 8
        });
        self.base.capacity() * size_of::<T>() + apart
    }

    /// A table that holds what this one holds now, and goes on apart from it. Both are marked shared, and each copies what it
    /// changes of what the other holds too.
    pub fn share(&mut self) -> Self {
        self.settle();
        let len = self.len();
        (self.own, self.held, self.room, self.shared) = (0, len, 0, true);
        Shared {
            at: self.at,
            own: 0,
            held: len,
            flat: self.flat,
            room: 0,
            base_len: self.base_len,
            shared: true,
            base: self.base.clone(),
            apart: self.apart.clone(),
        }
    }
}

#[cold]
#[track_caller]
fn out_of_range(at: usize, len: usize) -> ! {
    panic!("element {at} of a table of {len}")
}

/// A copy of its own, in one run.
impl<T: Copy> Clone for Shared<T> {
    fn clone(&self) -> Self {
        let mut all = Vec::with_capacity(self.len());
        self.pieces().for_each(|piece| all.extend_from_slice(piece));
        Shared::from(all)
    }
}

impl<T: Copy> Default for Shared<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Copy> Index<usize> for Shared<T> {
    type Output = T;

    #[inline(always)]
    fn index(&self, at: usize) -> &T {
        if at < self.flat {
            return unsafe { &*self.at.add(at) };
        }
        self.index_apart(at)
    }
}

impl<T: Copy> Shared<T> {
    #[cold]
    #[inline(never)]
    fn index_apart(&self, at: usize) -> &T {
        match self.get_apart(at) {
            Some(value) => value,
            None => out_of_range(at, self.len()),
        }
    }
}

impl<T: Copy> IndexMut<usize> for Shared<T> {
    #[inline]
    fn index_mut(&mut self, at: usize) -> &mut T {
        self.at_mut(at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;

    /// A table, the tables that share it and its clones, each changed by chance and compared with a `Vec` kept beside it.
    #[test]
    fn each_table_keeps_what_it_held_while_the_others_change() {
        let mut chance = Chance::new(3);
        let mut tables: Vec<(Shared<u32>, Vec<u32>)> = vec![(Shared::new(), Vec::new())];
        for step in 0..60_000u32 {
            let which = chance.up_to(tables.len() as u64) as usize;
            let what = chance.up_to(12);
            if what == 0 && tables.len() < 6 {
                // A state shares the table, and a clone is a copy of its own.
                let table = if step % 2 == 0 { tables[which].0.share() } else { tables[which].0.clone() };
                let copy = (table, tables[which].1.clone());
                tables.push(copy);
            } else if what == 1 && tables.len() > 1 {
                tables.swap_remove(which);
            }
            let which = which.min(tables.len() - 1);
            let (table, hand) = &mut tables[which];
            match what {
                0 | 1 => {}
                2 if !hand.is_empty() => {
                    assert_eq!(table.pop(), hand.pop());
                }
                3..6 if !hand.is_empty() => {
                    let at = chance.up_to(hand.len() as u64) as usize;
                    table[at] = step;
                    hand[at] = step;
                }
                6 if hand.len() < 50_000 => {
                    let count = chance.up_to(3000) as usize;
                    table.resize(table.len() + count, step);
                    hand.resize(hand.len() + count, step);
                }
                6 => {
                    let count = chance.up_to(hand.len() as u64) as usize;
                    table.truncate(count);
                    hand.truncate(count);
                }
                7 if !hand.is_empty() => {
                    let start = chance.up_to(hand.len() as u64) as usize;
                    let count = chance.up_to((hand.len() - start).min(500) as u64 + 1) as usize;
                    if table.owns(start) {
                        table.run_mut(start, count).iter_mut().for_each(|one| *one = step);
                        hand[start..start + count].iter_mut().for_each(|one| *one = step);
                    } else {
                        // As a source moves a run that a state holds before it writes it. Its runs never shrink, so they
                        // are added after what the states hold.
                        let at = table.len();
                        let after = at >= table.base_len;
                        table.extend_from_within(start, count);
                        hand.extend_from_within(start..start + count);
                        if after || table.owns(at) {
                            assert!(table.owns(at));
                            table.run_mut(at, count).iter_mut().for_each(|one| *one = step);
                            hand[at..].iter_mut().for_each(|one| *one = step);
                        }
                    }
                }
                _ => {
                    table.push(step);
                    hand.push(step);
                }
            }
            if step % 500 == 0 {
                for (table, hand) in &tables {
                    assert_eq!(table.len(), hand.len());
                    assert!(table.iter().eq(hand.iter()));
                    assert!((0..hand.len()).step_by(97).all(|at| table[at] == hand[at]));
                }
            }
        }
    }

    #[test]
    fn a_shared_table_is_copied_a_page_at_a_time() {
        let mut table = Shared::from((0..1_000_000u32).collect());
        let held = table.share();
        table[10] = 7;
        table.push(5);
        assert_eq!((held[10], held.len()), (10, 1_000_000));
        assert_eq!((table[10], table[1_000_000], table[500_000]), (7, 5, 500_000));
        // A page, and nothing more, is the table's own.
        assert_eq!(table.apart.as_ref().map(|apart| (apart.pages.len(), apart.tail.len())), Some((1, 1)));
        assert!(table.as_slice().is_none() && held.as_slice().is_some());
        drop(held);
        table[11] = 8;
        assert!(table.as_slice().is_some_and(|all| all[10..12] == [7, 8] && all.len() == 1_000_001));
    }

    #[test]
    fn a_shared_table_is_read_on_another_thread_while_the_other_changes() {
        let mut table = Shared::from(vec![1u64; 200_000]);
        let held = table.share();
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| (0..50).all(|_| held.iter().all(|&one| one == 1) && held.len() == 200_000));
            for at in (0..200_000).step_by(7) {
                table[at] = 2;
                table.push(3);
            }
            assert!(reader.join().unwrap());
        });
    }
}
