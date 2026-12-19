//! A tree read again from something that keeps no ids, such as text, or a file that another program changed. [`matched`] finds which
//! of its nodes are the ones that were there, and [`rewrite`] makes the tree what was read, where those keep their ids. So what
//! points at them and what is remembered of them stays theirs.
//!
//! It goes by kinds, payloads, references and children, and nothing here knows what any of them means. A node that could as well be
//! another is left as a new one, since a comment on the wrong node is worse than one whose node is gone.

use super::Made;
use super::compare::{among, whole};
use super::regions::regions;
use crate::kinds::Identity;
use crate::source::{Payload, Refused, Source};
use crate::{Id, kinds::Kinds};
use std::collections::HashMap;

const NONE: u32 = u32::MAX;
/// Trees that read the same are the same one wherever they are when they say at least this much, which is how many nodes they have, with
/// 16 bytes of payload as one more. A smaller one has to be in the same place to be known by, since a name or a number is often there by
/// chance.
const TELLS_ALONE: u32 = 4;
/// How much two trees that differ have to share to be one that changed.
const ALIKE: f32 = 0.35;
/// The most pairs of children that are weighed against each other. Longer runs go by their order.
const WEIGHED: usize = 4096;
/// The most nodes under some children that are looked through for one of the others.
const DEEP: u32 = 4096;

/// What came of a tree that was read again.
#[derive(Clone, Debug, Default)]
pub struct Rewritten {
    pub made: Made,
    /// The id that each node of what was read has in the source.
    pub ids: HashMap<Id, Id>,
}

/// Makes the tree under `top` what the tree under `read_top` says, and answers the step. A node that was there keeps its id, and a new
/// one gets the next the source has. A reference in `read` to one of its own nodes means that node, and any other target is a node of
/// `source`. So that no id means two nodes, those of `read` are numbered from [`Source::next_id`] of `source` on.
pub fn rewrite(source: &mut Source, top: Id, read: &Source, read_top: Id) -> Result<Rewritten, Refused> {
    whole(source, "the source")?;
    whole(read, "what was read")?;
    if source.kind(top).is_none() || read.kind(read_top).is_none() {
        return Err(Refused(format!("there is no {}", if source.kind(top).is_none() { top } else { read_top })));
    }
    let order: Vec<Id> = read.walk(read_top).collect();
    if let Some(id) = order.iter().find(|id| id.number() < source.next_id()) {
        return Err(Refused(format!(
            "{id} is an id of the source, so what was read can't have it. Number it from n{} on",
            source.next_id()
        )));
    }
    for &id in &order {
        let strange = |target: &Id| target.number() >= source.next_id() && read.kind(*target).is_none();
        if let Some(target) = read.references(id).map(|one| one.target).filter(|target| target.is_some()).find(strange) {
            return Err(Refused(format!("{id} points at {target}, which is neither in what was read nor was ever in the source")));
        }
    }
    let mut ids = matched(source, top, read, read_top);
    let mut next = source.next_id();
    for &id in &order {
        ids.entry(id).or_insert_with(|| {
            next += 1;
            Id::new(next - 1)
        });
    }

    let mut after = source.clone();
    let names = after.kinds.adopt(&read.kinds);
    let was: Vec<Id> = source.walk(top).collect();
    let (parent, place) = (source.parent(top), source.place_of(top).unwrap_or(0));
    after.delete(top)?;
    for &id in &order {
        let (parent, place) = if id == read_top { (parent, place) } else { (ids[&read.parent(id)], usize::MAX) };
        after.add_content(ids[&id], parent, place, names.kinds[read.kind(id).unwrap().0 as usize], read.payload(id))?;
    }
    for &id in &order {
        for one in read.references(id) {
            let target = ids.get(&one.target).copied().unwrap_or(one.target);
            after.connect(ids[&id], usize::MAX, names.relations[one.relation.0 as usize], target, one.data)?;
        }
    }
    let stays: Vec<Id> = order.iter().map(|id| ids[id]).collect();
    // Of what goes, the highest node alone, unless the node above it stays.
    let is_gone = |id: &Id| after.kind(*id).is_none();
    let gone: Vec<Id> = was.into_iter().filter(|id| is_gone(id) && !is_gone(&source.parent(*id))).collect();
    let made = among(source, &after, &stays, &gone)?.make(source)?;
    source.number_from(next.max(source.next_id()))?;
    Ok(Rewritten { made, ids })
}

/// Which node of the tree under `top` each of the tree under `read_top` is, for those that were there. The tops are one node.
pub fn matched(source: &Source, top: Id, read: &Source, read_top: Id) -> HashMap<Id, Id> {
    let (was, now) = (Tree::of(source, top), Tree::of(read, read_top));
    if was.ids.is_empty() || now.ids.is_empty() {
        return HashMap::new();
    }
    let mut pairs = Pairs { was: &was, now: &now, of_was: vec![NONE; was.ids.len()], of_now: vec![NONE; now.ids.len()] };
    pairs.find();
    (0..now.ids.len()).filter(|&at| pairs.of_now[at] != NONE).map(|at| (now.ids[at], was.ids[pairs.of_now[at] as usize])).collect()
}

/// A tree as runs: each node before its children, so everything under one is the run after it.
struct Tree<'a> {
    source: &'a Source,
    ids: Vec<Id>,
    parent: Vec<u32>,
    /// Where what is under each node ends.
    end: Vec<u32>,
    kind: Vec<u64>,
    /// The node alone: its kind, its payload and what it points at.
    own: Vec<u64>,
    /// The node with everything under it.
    whole: Vec<u64>,
    /// Whether it has a payload or a reference, so that it says more than its kind does.
    tells: Vec<bool>,
    /// The bytes of the payloads in it.
    bytes: Vec<u64>,
}

fn mix(hash: u64, word: u64) -> u64 {
    let product = (hash ^ word).wrapping_add(0x9E37_79B9_7F4A_7C15) as u128 * 0xD6E8_FEB8_6659_FD93u128;
    product as u64 ^ (product >> 64) as u64
}

fn mix_bytes(mut hash: u64, bytes: &[u8]) -> u64 {
    for word in bytes.chunks(8) {
        let mut whole = [0; 8];
        whole[..word.len()].copy_from_slice(word);
        hash = mix(hash, u64::from_le_bytes(whole));
    }
    mix(hash, bytes.len() as u64)
}

fn mix_identity(hash: u64, one: Identity) -> u64 {
    mix(mix_bytes(hash, &one.library.0), one.number)
}

impl Tree<'_> {
    fn of(source: &Source, top: Id) -> Tree<'_> {
        let ids: Vec<Id> = source.walk(top).collect();
        let place: HashMap<Id, u32> = ids.iter().copied().zip(0..).collect();
        let kinds: &Kinds = &source.kinds;
        let of_kind: Vec<u64> = kinds.kinds().iter().map(|about| mix_identity(1, about.identity)).collect();
        let of_relation: Vec<u64> = kinds.relations().iter().map(|about| mix_identity(2, about.identity)).collect();
        let kind: Vec<u64> = ids.iter().map(|&id| of_kind[source.kind(id).unwrap().0 as usize]).collect();
        // What a node says by itself, which is also what a reference to it inside the tree is known by.
        let said: Vec<u64> = (ids.iter().zip(&kind))
            .map(|(&id, &kind)| match source.payload(id) {
                Payload::Small(bytes) => mix_bytes(kind, bytes),
                Payload::Large(large) => large.chunks().iter().fold(kind, |hash, chunk| mix_bytes(hash, &chunk.hash().0)),
            })
            .collect();
        let mut tree = Tree {
            parent: ids.iter().map(|&id| if id == top { NONE } else { place[&source.parent(id)] }).collect(),
            end: (1..=ids.len() as u32).collect(),
            own: Vec::with_capacity(ids.len()),
            whole: Vec::new(),
            tells: Vec::with_capacity(ids.len()),
            bytes: ids.iter().map(|&id| source.payload(id).len()).collect(),
            kind,
            source,
            ids,
        };
        for (at, &id) in tree.ids.iter().enumerate() {
            let mut own = said[at];
            for one in source.references(id) {
                own = mix(own, of_relation[one.relation.0 as usize]);
                own = mix(own, place.get(&one.target).map_or(one.target.number() << 1, |&at| said[at as usize] | 1));
                own = mix_bytes(own, one.data);
            }
            tree.own.push(own);
            tree.tells.push(!source.payload(id).is_empty() || source.references(id).len() > 0);
        }
        tree.whole = tree.own.clone();
        // From the last on, so each has all that is under it when it is added to the one above.
        for at in (1..tree.ids.len()).rev() {
            let parent = tree.parent[at] as usize;
            tree.end[parent] = tree.end[parent].max(tree.end[at]);
            tree.bytes[parent] += tree.bytes[at];
        }
        for at in (0..tree.ids.len() as u32).rev() {
            let mut whole = tree.own[at as usize];
            for child in tree.children(at) {
                whole = mix(whole, tree.whole[child as usize]);
            }
            tree.whole[at as usize] = mix(whole, 3);
        }
        tree
    }

    fn size(&self, at: u32) -> u32 {
        self.end[at as usize] - at
    }

    /// Whether it says enough to be known by wherever it is.
    fn tells_alone(&self, at: u32) -> bool {
        self.size(at) as u64 + self.bytes[at as usize] / 16 >= TELLS_ALONE as u64
    }

    fn children(&self, at: u32) -> impl Iterator<Item = u32> + '_ {
        let end = self.end[at as usize];
        let first = (at + 1 < end).then_some(at + 1);
        std::iter::successors(first, move |&child| Some(self.end[child as usize]).filter(|&next| next < end))
    }

    /// How much a tree says, and what its nodes are with how often each is there. A node that has a kind alone says little.
    fn says(&self, at: u32) -> (f32, HashMap<u64, u32>) {
        let mut each = HashMap::new();
        let mut weight = 0.0;
        for one in at..self.end[at as usize] {
            weight += self.weight(one);
            *each.entry(self.own[one as usize]).or_insert(0) += 1;
        }
        (weight, each)
    }

    fn weight(&self, at: u32) -> f32 {
        if self.tells[at as usize] { 1.0 } else { 0.2 }
    }
}

/// How much of two texts is the same words, whatever their order. Two short ones share nothing, since a word or two is there by chance.
fn words_shared(was: Payload, now: Payload) -> f32 {
    let (Payload::Small(was), Payload::Small(now)) = (was, now) else { return 0.0 };
    if was.len().min(now.len()) < 16 {
        return 0.0;
    }
    let mut left: HashMap<&[u8], u32> = HashMap::new();
    was.split(|byte| byte.is_ascii_whitespace()).for_each(|word| *left.entry(word).or_insert(0) += 1);
    let mut common = 0;
    for word in now.split(|byte| byte.is_ascii_whitespace()) {
        if let Some(times) = left.get_mut(word).filter(|times| **times > 0) {
            *times -= 1;
            common += word.len() + 1;
        }
    }
    2.0 * common as f32 / (was.len() + now.len() + 2) as f32
}

struct Pairs<'a> {
    was: &'a Tree<'a>,
    now: &'a Tree<'a>,
    /// The place of the node that each is in the other tree.
    of_was: Vec<u32>,
    of_now: Vec<u32>,
}

impl Pairs<'_> {
    fn find(&mut self) {
        self.link(0, 0);
        self.alone();
        self.down(0..self.now.ids.len() as u32);
        // What is found makes more known about what is around it.
        for _ in 0..4 {
            let before = self.of_now.iter().filter(|&&one| one != NONE).count();
            self.near();
            self.up();
            self.down(0..self.now.ids.len() as u32);
            if before == self.of_now.iter().filter(|&&one| one != NONE).count() {
                break;
            }
        }
        self.anywhere();
    }

    fn link(&mut self, was: u32, now: u32) {
        self.of_was[was as usize] = now;
        self.of_now[now as usize] = was;
    }

    fn is_free(&self, was: u32, now: u32) -> bool {
        self.of_was[was as usize] == NONE && self.of_now[now as usize] == NONE
    }

    /// Two trees that read the same, node by node. What is in them may be known to be somewhere else already.
    fn link_all(&mut self, was: u32, now: u32) {
        for at in 0..self.was.size(was) {
            if self.is_free(was + at, now + at) {
                self.link(was + at, now + at);
            }
        }
    }

    /// Trees that are there once in each are the same one.
    fn alone(&mut self) {
        let once = |tree: &Tree| {
            let mut once: HashMap<u64, u32> = HashMap::new();
            for at in (0..tree.ids.len() as u32).filter(|&at| tree.tells_alone(at)) {
                once.entry(tree.whole[at as usize]).and_modify(|one| *one = NONE).or_insert(at);
            }
            once
        };
        let (was, now) = (once(self.was), once(self.now));
        let mut at = 1;
        while at < self.now.ids.len() as u32 {
            let hash = self.now.whole[at as usize];
            let found = now.get(&hash).filter(|&&one| one == at).and_then(|_| was.get(&hash)).filter(|&&one| one != NONE);
            match found {
                Some(&one) if self.of_was[one as usize] == NONE => {
                    self.link_all(one, at);
                    at = self.now.end[at as usize];
                }
                _ => at += 1,
            }
        }
    }

    /// Goes from each node that is known to its children.
    fn down(&mut self, all: std::ops::Range<u32>) {
        for at in all {
            let was = self.of_now[at as usize];
            if was != NONE && self.was.size(was) > 1 && self.now.size(at) > 1 {
                self.children(was, at);
            }
        }
    }

    /// Finds which children of a node are which.
    fn children(&mut self, was: u32, now: u32) {
        let old: Vec<u32> = self.was.children(was).collect();
        let new: Vec<u32> = self.now.children(now).collect();
        if new.iter().all(|&one| self.of_now[one as usize] != NONE) || old.iter().all(|&one| self.of_was[one as usize] != NONE) {
            return;
        }
        // Those that read the same, in their order.
        let same = |a: usize, b: usize| {
            let (a, b) = (old[a], new[b]);
            self.of_was[a as usize] == b || self.is_free(a, b) && self.was.whole[a as usize] == self.now.whole[b as usize]
        };
        let found = regions(old.len(), new.len(), &same);
        let (mut a, mut b) = (0, 0);
        for region in found.iter().map(|one| (one.at, one.from, one.removed, one.added)).chain([(old.len(), new.len(), 0, 0)]) {
            while a < region.0 && b < region.1 {
                if self.is_free(old[a], new[b]) {
                    self.link_all(old[a], new[b]);
                }
                (a, b) = (a + 1, b + 1);
            }
            (a, b) = (region.0 + region.2, region.1 + region.3);
        }
        // Those that say the same by themselves, wherever they are among the others: a function by its name.
        self.by_key(&old, &new, &|tree, at| tree.tells[at as usize].then_some(tree.own[at as usize]));
        // What is left between two that are known, by what it holds.
        let is_known = |pairs: &Self, a: u32, b: u32| pairs.of_was[a as usize] == b;
        let found = regions(old.len(), new.len(), &|a, b| is_known(self, old[a], new[b]));
        for one in found {
            let old = old[one.at..one.at + one.removed].iter().copied();
            let old: Vec<u32> = old.filter(|&at| self.of_was[at as usize] == NONE).collect();
            let new = new[one.from..one.from + one.added].iter().copied();
            let new: Vec<u32> = new.filter(|&at| self.of_now[at as usize] == NONE).collect();
            self.inside(&old, &new);
            let old = old.into_iter().filter(|&at| self.of_was[at as usize] == NONE).collect();
            let new = new.into_iter().filter(|&at| self.of_now[at as usize] == NONE).collect();
            self.between(old, new);
        }
    }

    /// What was put into something else in its place, and what stands there without what was around it. It reads as it did, so it is
    /// not what is around it now that it was.
    fn inside(&mut self, old: &[u32], new: &[u32]) {
        let size = |tree: &Tree, all: &[u32]| all.iter().map(|&at| tree.size(at)).sum::<u32>();
        if old.is_empty() || new.is_empty() || size(self.was, old) + size(self.now, new) > DEEP {
            return;
        }
        let under = |tree: &Tree, all: &[u32]| all.iter().flat_map(|&at| at + 1..tree.end[at as usize]).collect::<Vec<u32>>();
        let (under_old, under_new) = (under(self.was, old), under(self.now, new));
        for &was in old {
            let is_it = |now: &u32| self.is_free(was, *now) && self.was.whole[was as usize] == self.now.whole[*now as usize];
            if self.was.tells[was as usize] || self.was.size(was) > 1 {
                under_new.iter().copied().find(is_it).into_iter().for_each(|now| self.link_all(was, now));
            }
        }
        for &now in new {
            let is_it = |was: &u32| self.is_free(*was, now) && self.was.whole[*was as usize] == self.now.whole[now as usize];
            if self.now.tells[now as usize] || self.now.size(now) > 1 {
                under_old.iter().copied().find(is_it).into_iter().for_each(|was| self.link_all(was, now));
            }
        }
    }

    /// Links what one key is of on each side and of nothing else there.
    fn by_key(&mut self, old: &[u32], new: &[u32], key: &dyn Fn(&Tree, u32) -> Option<u64>) {
        let mut found: HashMap<u64, (u32, u32)> = HashMap::new();
        const TWICE: u32 = NONE - 1;
        for &at in old.iter().filter(|&&at| self.of_was[at as usize] == NONE) {
            if let Some(key) = key(self.was, at) {
                let one = found.entry(key).or_insert((NONE, NONE));
                one.0 = if one.0 == NONE { at } else { TWICE };
            }
        }
        for &at in new.iter().filter(|&&at| self.of_now[at as usize] == NONE) {
            if let Some(one) = key(self.now, at).and_then(|key| found.get_mut(&key)) {
                one.1 = if one.1 == NONE { at } else { TWICE };
            }
        }
        let mut all: Vec<(u32, u32)> = found.into_values().filter(|one| one.0 < TWICE && one.1 < TWICE).collect();
        all.sort_unstable();
        all.into_iter().for_each(|(was, now)| self.link(was, now));
    }

    /// Two runs that stand in the same place and have nothing in them that reads the same.
    fn between(&mut self, old: Vec<u32>, new: Vec<u32>) {
        if old.is_empty() || new.is_empty() {
            return;
        }
        let count = |tree: &Tree, all: &[u32], kind: u64| all.iter().filter(|&&at| tree.kind[at as usize] == kind).count();
        let is_one_for_one = |kind: u64| count(self.was, &old, kind) == count(self.now, &new, kind);
        if old.len() * new.len() > WEIGHED {
            // Too many to weigh, so those of a kind are taken in their order where there are as many of them on both sides.
            let mut left: HashMap<u64, std::vec::IntoIter<u32>> = HashMap::new();
            for &at in &new {
                let kind = self.now.kind[at as usize];
                if let std::collections::hash_map::Entry::Vacant(entry) = left.entry(kind)
                    && is_one_for_one(kind)
                {
                    let these: Vec<u32> = old.iter().copied().filter(|&at| self.was.kind[at as usize] == kind).collect();
                    entry.insert(these.into_iter());
                }
            }
            for at in new {
                if let Some(was) = left.get_mut(&self.now.kind[at as usize]).and_then(Iterator::next) {
                    self.link(was, at);
                }
            }
            return;
        }
        let was: Vec<_> = old.iter().map(|&at| self.was.says(at)).collect();
        let now: Vec<_> = new.iter().map(|&at| self.now.says(at)).collect();
        let score = |a: usize, b: usize| -> f32 {
            let (x, y) = (old[a], new[b]);
            let kind = self.was.kind[x as usize];
            if kind != self.now.kind[y as usize] {
                return 0.0;
            }
            // A node with nothing in it has one value, and another value in its place is a change of it.
            if self.was.size(x) == 1 && self.now.size(y) == 1 {
                let share = words_shared(
                    self.was.source.payload(self.was.ids[x as usize]),
                    self.now.source.payload(self.now.ids[y as usize]),
                );
                return if share >= ALIKE {
                    0.5 + share / 2.0
                } else if is_one_for_one(kind) {
                    0.5
                } else {
                    0.0
                };
            }
            let (many, tree, at) =
                if self.was.size(x) < self.now.size(y) { (&now[b].1, self.was, x) } else { (&was[a].1, self.now, y) };
            let mut common = 0.0;
            let mut met: HashMap<u64, u32> = HashMap::new();
            for one in at..tree.end[at as usize] {
                let own = tree.own[one as usize];
                let times = met.entry(own).or_insert(0);
                *times += 1;
                if *times <= many.get(&own).copied().unwrap_or(0) {
                    common += tree.weight(one);
                }
            }
            let alike = 2.0 * common / (was[a].0 + now[b].0);
            // Where no other can be the one that was there, less is enough, and so are other values in the very same nodes.
            let is_only = is_one_for_one(kind) && old.len() == 1 && new.len() == 1;
            let run = |tree: &Tree, at: u32| tree.kind[at as usize..tree.end[at as usize] as usize].to_vec();
            let is_it = alike >= ALIKE || is_only && (alike >= ALIKE / 2.0 || run(self.was, x) == run(self.now, y));
            if is_it { alike.max(0.1) } else { 0.0 }
        };
        // The pairs in order that are most alike together.
        let wide = new.len() + 1;
        let mut best = vec![0.0f32; (old.len() + 1) * wide];
        let mut scores = vec![0.0f32; old.len() * new.len()];
        for a in (0..old.len()).rev() {
            for b in (0..new.len()).rev() {
                let one = score(a, b);
                scores[a * new.len() + b] = one;
                let with = if one > 0.0 { one + best[(a + 1) * wide + b + 1] } else { 0.0 };
                best[a * wide + b] = with.max(best[(a + 1) * wide + b]).max(best[a * wide + b + 1]);
            }
        }
        let (mut a, mut b) = (0, 0);
        while a < old.len() && b < new.len() {
            let one = scores[a * new.len() + b];
            if one > 0.0 && best[a * wide + b] == one + best[(a + 1) * wide + b + 1] {
                self.link(old[a], new[b]);
                (a, b) = (a + 1, b + 1);
            } else if best[a * wide + b] == best[(a + 1) * wide + b] {
                a += 1;
            } else {
                b += 1;
            }
        }
    }

    /// The nearest node above each that is known, by its place in the first tree.
    fn above(&self) -> (Vec<u32>, Vec<u32>) {
        let mut was = vec![0; self.was.ids.len()];
        for at in 1..was.len() {
            let parent = self.was.parent[at];
            was[at] = if self.of_was[parent as usize] != NONE { parent } else { was[parent as usize] };
        }
        let mut now = vec![0; self.now.ids.len()];
        for at in 1..now.len() {
            let parent = self.now.parent[at] as usize;
            now[at] = if self.of_now[parent] != NONE { self.of_now[parent] } else { now[parent] };
        }
        (was, now)
    }

    /// A tree that lies deeper or less deep than it did, inside a node that is known: what was put into something else there, and what
    /// was taken out of it.
    fn near(&mut self) {
        let (was, now) = self.above();
        for whole in [true, false] {
            let key = |tree: &Tree, above: &[u32], at: u32| {
                let hash = if whole { tree.whole[at as usize] } else { tree.own[at as usize] };
                tree.tells[at as usize].then(|| mix(hash, above[at as usize] as u64))
            };
            let mut found: HashMap<u64, (u32, u32)> = HashMap::new();
            const TWICE: u32 = NONE - 1;
            let one = |slot: &mut u32, at: u32| *slot = if *slot == NONE { at } else { TWICE };
            for at in (0..self.was.ids.len() as u32).filter(|&at| self.of_was[at as usize] == NONE) {
                if let Some(key) = key(self.was, &was, at) {
                    one(&mut found.entry(key).or_insert((NONE, NONE)).0, at);
                }
            }
            for at in (0..self.now.ids.len() as u32).filter(|&at| self.of_now[at as usize] == NONE) {
                if let Some(found) = key(self.now, &now, at).and_then(|key| found.get_mut(&key)) {
                    one(&mut found.1, at);
                }
            }
            let mut all: Vec<(u32, u32)> = found.into_values().filter(|one| one.0 < TWICE && one.1 < TWICE).collect();
            all.sort_unstable();
            for (a, b) in all {
                if self.is_free(a, b) {
                    if whole { self.link_all(a, b) } else { self.link(a, b) }
                }
            }
        }
    }

    /// A node whose children are known is the one that had most of what it holds.
    fn up(&mut self) {
        for at in (1..self.now.ids.len() as u32).rev() {
            if self.of_now[at as usize] != NONE || self.now.size(at) == 1 {
                continue;
            }
            let mut votes: HashMap<u32, u32> = HashMap::new();
            for child in self.now.children(at) {
                let was = self.of_now[child as usize];
                if was != NONE && self.was.parent[was as usize] != NONE {
                    *votes.entry(self.was.parent[was as usize]).or_insert(0) += self.now.size(child);
                }
            }
            let best = votes.into_iter().max_by_key(|&(one, votes)| (votes, std::cmp::Reverse(one)));
            if let Some((was, votes)) = best
                && self.of_was[was as usize] == NONE
                && self.was.kind[was as usize] == self.now.kind[at as usize]
                && votes * 2 >= self.was.size(was).max(self.now.size(at)) - 1
            {
                self.link(was, at);
            }
        }
    }

    /// Trees that read the same and are there more than once, in their order. One of them is as good as another.
    fn anywhere(&mut self) {
        let mut left: HashMap<u64, std::collections::VecDeque<u32>> = HashMap::new();
        for at in 0..self.was.ids.len() as u32 {
            if self.of_was[at as usize] == NONE && self.was.tells_alone(at) {
                left.entry(self.was.whole[at as usize]).or_default().push_back(at);
            }
        }
        for at in 0..self.now.ids.len() as u32 {
            if self.of_now[at as usize] != NONE || !self.now.tells_alone(at) {
                continue;
            }
            let Some(all) = left.get_mut(&self.now.whole[at as usize]) else { continue };
            while let Some(was) = all.pop_front() {
                if self.of_was[was as usize] == NONE {
                    self.link_all(was, at);
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hash_tells_apart_what_differs_by_a_byte() {
        let all: Vec<u64> = (0..2000u32).map(|at| mix_bytes(7, &at.to_le_bytes())).collect();
        let each: std::collections::HashSet<u64> = all.iter().copied().collect();
        assert_eq!(each.len(), all.len());
        assert_ne!(mix_bytes(7, &[0]), mix_bytes(7, &[0, 0]));
    }
}
