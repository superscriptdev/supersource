//! The step that makes one state of a source of another. There is nothing to match: an id names the same node in both.

use super::regions::{Region, regions, rising};
use super::{Change, Step};
use crate::kinds::units::{Body, Units};
use crate::kinds::{Kind, Of, Reads};
use crate::source::{Held, Payload, Refused, Source};
use crate::{Id, kinds::Adopted};
use std::collections::{HashMap, HashSet};

/// Why two sources have no step between them.
pub(super) fn whole(source: &Source, which: &str) -> Result<(), Refused> {
    if source.is_partly_read() {
        return Err(Refused(format!("parts of {which} are not read yet")));
    }
    Ok(())
}

/// A payload longer than this is taken whole when it changed, since looking inside it takes it into memory.
const LONGEST: u64 = 1 << 28;

/// The changes that make `before` read as `after`. `before` learns the kinds that only `after` has, which the step names.
pub fn between(before: &mut Source, after: &Source) -> Result<Step, Refused> {
    whole(before, "the first state")?;
    whole(after, "the second state")?;
    if before.id != after.id {
        return Err(Refused(format!("these are two sources, {} and {}, and no states of one", before.id, after.id)));
    }
    let adopted = before.kinds.adopt(&after.kinds);
    let mut run = Run { now: before.clone(), after, adopted, units: HashMap::new(), changes: Vec::new() };
    run.descriptions(before)?;
    if run.now.root().is_some() && run.now.root() != after.root() {
        run.make(Change::Delete { id: run.now.root() })?;
    }
    if after.root().is_some() {
        if run.now.root().is_none() {
            run.add(after.root(), Id::NONE, 0)?;
        }
        // Each comes after the node it lies in, whose place above it is settled by then, so no move puts a node into itself.
        for id in after.walk(after.root()) {
            run.node(id)?;
            run.children(id)?;
        }
        run.deletes()?;
    }
    Ok(Step { note: None, changes: run.changes })
}

/// The step between two states that differ in some nodes alone. `ids` has each of those after the node it lies in, and `gone` has
/// those the second state has no more, without what was under them.
pub(crate) fn among(before: &mut Source, after: &Source, ids: &[Id], gone: &[Id]) -> Result<Step, Refused> {
    let adopted = before.kinds.adopt(&after.kinds);
    let mut run = Run { now: before.clone(), after, adopted, units: HashMap::new(), changes: Vec::new() };
    run.descriptions(before)?;
    for &id in ids {
        run.node(id)?;
        run.children(id)?;
    }
    gone.iter().try_for_each(|&id| run.make(Change::Delete { id }))?;
    Ok(Step { note: None, changes: run.changes })
}

struct Run<'a> {
    /// The first state with the changes so far made in it.
    now: Source,
    after: &'a Source,
    adopted: Adopted,
    units: HashMap<Kind, Option<Units>>,
    changes: Vec<Change>,
}

impl Run<'_> {
    fn make(&mut self, change: Change) -> Result<(), Refused> {
        change.apply(&mut self.now)?;
        self.changes.push(change);
        Ok(())
    }

    /// What the second state says of a kind that both have, where it says something else.
    fn descriptions(&mut self, before: &mut Source) -> Result<(), Refused> {
        let kinds = self.adopted.kinds.iter().map(|&kind| Of::Kind(kind)).zip(self.after.kinds.kinds());
        let relations = self.adopted.relations.iter().map(|&one| Of::Relation(one)).zip(self.after.kinds.relations());
        for (of, about) in kinds.chain(relations) {
            if !says_more(&before.kinds, of, &self.after.kinds, about) {
                continue;
            }
            let about = before.kinds.adopt_about(&self.after.kinds, about);
            self.changes.push(Change::Say { of, about: Box::new(about) });
        }
        if !self.changes.is_empty() {
            self.now.kinds = before.kinds.clone();
        }
        self.changes.iter().try_for_each(|change| change.apply(&mut self.now).map(drop))
    }

    fn kind(&self, id: Id) -> Kind {
        self.adopted.kinds[self.after.kind(id).unwrap().0 as usize]
    }

    fn add(&mut self, id: Id, parent: Id, place: usize) -> Result<(), Refused> {
        self.make(Change::Add { id, parent, place, kind: self.kind(id), payload: self.after.payload(id).own() })
    }

    /// The node's own kind, payload and references.
    fn node(&mut self, id: Id) -> Result<(), Refused> {
        let after = self.after;
        let kind = self.kind(id);
        if self.now.kind(id) != Some(kind) {
            self.make(Change::Retype { id, kind })?;
        }
        if self.now.payload(id) != after.payload(id) {
            self.payload(id, kind)?;
        }

        let want: Vec<_> = after.references(id).collect();
        let found = {
            let have: Vec<_> = self.now.references(id).collect();
            let same = |a: usize, b: usize| {
                (have[a].target, have[a].data) == (want[b].target, want[b].data)
                    && have[a].relation == self.adopted.relations[want[b].relation.0 as usize]
            };
            regions(have.len(), want.len(), &same)
        };
        // From the last to the first, so the places of those before stay what they were.
        for region in found.into_iter().rev() {
            for place in (region.at..region.end()).rev() {
                self.make(Change::Disconnect { id, place })?;
            }
            for (at, one) in want[region.from..region.from + region.added].iter().enumerate() {
                let relation = self.adopted.relations[one.relation.0 as usize];
                self.make(Change::Connect { id, place: region.at + at, relation, target: one.target, data: one.data.into() })?;
            }
        }
        Ok(())
    }

    fn payload(&mut self, id: Id, kind: Kind) -> Result<(), Refused> {
        let (was, want) = (self.now.payload(id), self.after.payload(id));
        let set = Change::Set { id, payload: want.own() };
        if was.is_empty() || want.is_empty() || was.len().max(want.len()) > LONGEST {
            return self.make(set);
        }
        let reads = self.now.kinds.kind(kind).reads;
        let units = self.units.entry(kind).or_insert_with(|| Units::of(&self.now.kinds, reads));
        let lost = |why: crate::source::Lost| Refused(why.to_string());
        let (old, new);
        let (was, want) = match (was, want) {
            (Payload::Small(was), Payload::Small(want)) => (was, want),
            _ => {
                (old, new) = (was.to_vec().map_err(lost)?, want.to_vec().map_err(lost)?);
                (&old[..], &new[..])
            }
        };
        let regions = touching(payload_regions(units.as_ref(), was, want));
        // A splice takes some bytes to say where it goes, so many small ones are more than the payload itself.
        if regions.iter().map(|region| 8 + region.added).sum::<usize>() >= want.len() + 8 {
            return self.make(set);
        }
        let splices: Vec<Change> = (regions.iter().rev())
            .map(|one| Change::Splice {
                id,
                at: one.at as u64,
                count: one.removed as u64,
                bytes: want[one.from..one.from + one.added].into(),
            })
            .collect();
        splices.into_iter().try_for_each(|splice| self.make(splice))
    }

    /// The node's children, so the second state's stand in its order. Those that go are still among them.
    fn children(&mut self, parent: Id) -> Result<(), Refused> {
        let after = self.after;
        if self.now.children(parent).eq(after.children(parent)) {
            return Ok(());
        }
        let wanted: Vec<Id> = after.children(parent).collect();
        let kinds: HashMap<Id, Kind> = wanted.iter().map(|&id| (id, self.kind(id))).collect();
        let changes = &mut self.changes;
        arrange(&mut self.now, parent, &wanted, &mut |now, id, place| {
            let change = if now.kind(id).is_some() {
                Change::Move { id, parent, place }
            } else {
                Change::Add { id, parent, place, kind: kinds[&id], payload: after.payload(id).own() }
            };
            change.apply(now)?;
            changes.push(change);
            Ok(())
        })
    }

    /// What the second state does not have. Everything it keeps has been moved out by now.
    fn deletes(&mut self) -> Result<(), Refused> {
        let gone: Vec<Id> = (self.now.ids())
            .filter(|&id| self.after.held(id) == Held::Gone && self.after.held(self.now.parent(id)) == Held::Here)
            .collect();
        gone.into_iter().try_for_each(|id| self.make(Change::Delete { id }))
    }
}

/// Puts the children of a node in an order, with as few of them moved as can be. `put` places one that moves or is not there yet.
/// Children that are not in the order stay among the others.
pub(super) fn arrange(
    now: &mut Source,
    parent: Id,
    wanted: &[Id],
    put: &mut dyn FnMut(&mut Source, Id, usize) -> Result<(), Refused>,
) -> Result<(), Refused> {
    let place: HashMap<Id, usize> = wanted.iter().copied().zip(0..).collect();
    let have: Vec<(Id, usize)> = now.children(parent).filter_map(|id| Some((id, *place.get(&id)?))).collect();
    let order: Vec<usize> = have.iter().map(|&(_, place)| place).collect();
    let stay: HashSet<Id> = rising(&order).into_iter().map(|at| have[at].0).collect();
    // Where the next child goes: right after the one before it.
    let mut next = 0;
    for &id in wanted {
        if stay.contains(&id) {
            next += now.children(parent).skip(next).position(|one| one == id).unwrap() + 1;
            continue;
        }
        if now.parent(id) == parent && now.place_of(id).unwrap() < next {
            next -= 1;
        }
        put(now, id, next)?;
        next += 1;
    }
    Ok(())
}

/// Whether another source says something else of a kind, and no less: one that knows the hash of its layout alone adds nothing to
/// the shape that has it.
pub(super) fn says_more(here: &crate::Kinds, of: Of, there: &crate::Kinds, about: &crate::kinds::About) -> bool {
    let mine = here.about(of);
    let less = !matches!(about.reads, Reads::Shape(_))
        && (about.reads == Reads::Unknown || there.layout(about) == here.layout(mine))
        && (&about.label, about.facts) == (&mine.label, mine.facts);
    !less && !here.same(mine, there, about)
}

/// What differs between two payloads of one kind, in bytes. Each part that changed is a region, and text differs by words.
pub(super) fn payload_regions(units: Option<&Units>, was: &[u8], now: &[u8]) -> Vec<Region> {
    let bytes = |was: &[u8], now: &[u8]| one_region(was, now);
    let Some(units) = units.filter(|units| units.fits(was.len() as u64) && units.fits(now.len() as u64)) else {
        return bytes(was, now);
    };
    let head = units.size as usize;
    let parts = units.head.iter().map(|unit| (unit.at, unit.size)).chain(units.masks.iter().copied());
    let mut found: Vec<Region> = parts
        .map(|(at, size)| (at as usize, size as usize))
        .filter(|&(at, size)| was[at..at + size] != now[at..at + size])
        .map(|(at, size)| Region { at, removed: size, from: at, added: size })
        .collect();
    found.sort_by_key(|region| region.at);
    // Bytes between the fields belong to none of them, and have to come out the same too.
    let mut made = was[..head].to_vec();
    found.iter().for_each(|region| made[region.at..region.end()].copy_from_slice(&now[region.from..region.from + region.added]));
    if made != now[..head] {
        found = bytes(&was[..head], &now[..head]);
    }
    let (was, now) = (&was[head..], &now[head..]);
    let body = match units.body {
        Body::None => Vec::new(),
        Body::Bytes => bytes(was, now),
        Body::Text => match (std::str::from_utf8(was), std::str::from_utf8(now)) {
            (Ok(was), Ok(now)) => text_regions(was, now),
            _ => bytes(was, now),
        },
        Body::Items(size) => item_regions(was, now, size as usize),
    };
    found.extend(body.into_iter().map(|one| Region { at: one.at + head, from: one.from + head, ..one }));
    found
}

fn one_region(was: &[u8], now: &[u8]) -> Vec<Region> {
    let all = was.len().min(now.len());
    let before = was.iter().zip(now).take_while(|(one, two)| one == two).count();
    let after = was.iter().rev().zip(now.iter().rev()).take(all - before).take_while(|(one, two)| one == two).count();
    if before == was.len() && before == now.len() {
        return Vec::new();
    }
    vec![Region { at: before, removed: was.len() - before - after, from: before, added: now.len() - before - after }]
}

/// Where each word of a text begins, and its end. A run of letters and digits is a word, and any other character is one alone.
fn words(text: &str) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut in_word = false;
    for (at, letter) in text.char_indices() {
        let of_word = letter.is_alphanumeric();
        if !(of_word && in_word) {
            starts.push(at);
        }
        in_word = of_word;
    }
    starts.push(text.len());
    starts
}

pub(super) fn text_regions(was: &str, now: &str) -> Vec<Region> {
    let (one, two) = (words(was), words(now));
    let same = |a: usize, b: usize| was[one[a]..one[a + 1]] == now[two[b]..two[b + 1]];
    regions(one.len() - 1, two.len() - 1, &same)
        .into_iter()
        .map(|region| Region {
            at: one[region.at],
            removed: one[region.end()] - one[region.at],
            from: two[region.from],
            added: two[region.from + region.added] - two[region.from],
        })
        .collect()
}

/// Lists of one length differ item by item, as pictures do, and others by what came and went.
pub(super) fn item_regions(was: &[u8], now: &[u8], size: usize) -> Vec<Region> {
    let same = |a: usize, b: usize| was[a * size..(a + 1) * size] == now[b * size..(b + 1) * size];
    let found = if was.len() == now.len() {
        let differ = (0..was.len() / size).filter(|&at| !same(at, at));
        differ.map(|at| Region { at, removed: 1, from: at, added: 1 }).collect()
    } else {
        regions(was.len() / size, now.len() / size, &same)
    };
    let bytes =
        |one: Region| Region { at: one.at * size, removed: one.removed * size, from: one.from * size, added: one.added * size };
    found.into_iter().map(bytes).collect()
}

/// Puts regions that touch into one.
fn touching(regions: Vec<Region>) -> Vec<Region> {
    let mut made: Vec<Region> = Vec::with_capacity(regions.len());
    for region in regions {
        match made.last_mut() {
            Some(last) if last.end() == region.at && last.from + last.added == region.from => {
                last.removed += region.removed;
                last.added += region.added;
            }
            _ => made.push(region),
        }
    }
    made
}
