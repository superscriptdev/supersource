//! A block of nodes: a chunk of a source as bytes (`FORMAT.md`, "A block of nodes"). It stands alone, so the same bytes are in a file, in
//! a message and an entry in a store.

use super::cut::{Cut, Group};
use crate::bytes::{Read, Reader, Writer};
use crate::kinds::{Identity, Kind, Relation};
use crate::source::{CHUNK, LARGE, Large, MOST_DATA, NO_ROW, Payload, PayloadChunk, Source};
use crate::{Hash, Id, SourceId, corrupt};

const FORM: u8 = 1;
const OPEN: u32 = u32::MAX;

/// What is written of a group, with what the index says of it.
pub struct Written {
    pub bytes: Vec<u8>,
    pub nodes: u64,
    pub kinds: Vec<Kind>,
    pub relations: Vec<Relation>,
}

/// The order in which things are first met.
#[derive(Default)]
struct Met {
    place: Vec<u16>,
    met: Vec<u16>,
}

impl Met {
    #[inline]
    fn at(&mut self, one: u16) -> u16 {
        if self.place.len() <= one as usize {
            self.place.resize(one as usize + 1, u16::MAX);
        }
        if self.place[one as usize] == u16::MAX {
            self.place[one as usize] = self.met.len() as u16;
            self.met.push(one);
        }
        self.place[one as usize]
    }

    fn take(&mut self) -> Vec<u16> {
        self.met.iter().for_each(|&one| self.place[one as usize] = u16::MAX);
        std::mem::take(&mut self.met)
    }
}

/// Writes blocks. What it needs for one it keeps for the next.
#[derive(Default)]
pub struct Encoder {
    kinds: Met,
    relations: Met,
    rows: Vec<u32>,
    /// Each row's place in the block, or `NO_ROW` for a row that is not in it.
    place: Vec<u32>,
    outside: Vec<u64>,
    local: Vec<u16>,
}

impl Encoder {
    pub fn write(&mut self, source: &Source, cut: &Cut, group: &Group) -> Written {
        self.place.resize(source.rows.len(), NO_ROW);
        self.rows.clear();
        group.tops.iter().for_each(|&top| self.rows.extend_from_slice(cut.in_block(top)));
        self.rows.iter().zip(0..).for_each(|(&row, at)| self.place[row as usize] = at);

        // The nodes this block points at and does not hold, each once.
        self.outside.clear();
        for &row in &self.rows {
            for link in source.link_run(row) {
                if link.target.is_some() && self.inside(source, link.target).is_none() {
                    self.outside.push(link.target.number());
                }
            }
        }
        self.outside.sort_unstable();
        self.outside.dedup();

        let (mut ids, mut nodes, mut targets, mut data) = (Writer::new(), Writer::new(), Writer::new(), Writer::new());
        self.local.clear();
        let mut before = 0;
        for &row in &self.rows {
            let id = source.ids[row as usize].number();
            ids.svar(id.wrapping_sub(before) as i64);
            before = id;
            let about = &source.rows[row as usize];
            let kind = self.kinds.at(about.kind.0);
            self.local.push(kind);
            nodes.uvar(kind as u64);
            nodes.uvar(if cut.open[row as usize] { 1 } else { (about.children as u64) << 1 });
            nodes.uvar(about.links as u64);
            for link in source.link_run(row) {
                let bytes = source.data_of(link);
                let relation = self.relations.at(link.relation.0) as u64;
                nodes.uvar(relation << 2 | (!bytes.is_empty() as u64) << 1 | link.target.is_none() as u64);
                if link.target.is_some() {
                    targets.uvar(match self.inside(source, link.target) {
                        Some(place) => (place as u64) << 1,
                        None => (self.outside.partition_point(|&one| one < link.target.number()) as u64) << 1 | 1,
                    });
                }
                if !bytes.is_empty() {
                    data.uvar(bytes.len() as u64);
                    data.raw(bytes);
                }
            }
        }
        self.rows.iter().for_each(|&row| self.place[row as usize] = NO_ROW);

        // A kind's payloads are as long as each other with none of them large, or 0 says that each has a length of its own.
        let (kinds, relations) = (self.kinds.take(), self.relations.take());
        let mut sizes = vec![None; kinds.len()];
        for (&row, &kind) in self.rows.iter().zip(&self.local) {
            let size = match source.payload_at(row) {
                Payload::Small(bytes) => bytes.len() as u64 + 1,
                Payload::Large(_) => 0,
            };
            let all = sizes[kind as usize].get_or_insert(size);
            if *all != size {
                *all = 0;
            }
        }
        let sizes: Vec<u64> = sizes.into_iter().map(Option::unwrap).collect();

        let mut w = Writer::new();
        w.u8(FORM);
        w.svar(source.id_at(group.parent).as_signed());
        w.uvar(group.tops.len() as u64);
        let called: Vec<Identity> = kinds.iter().map(|&kind| source.kinds.kind(Kind(kind)).identity).collect();
        let related: Vec<Identity> = relations.iter().map(|&relation| source.kinds.relation(Relation(relation)).identity).collect();
        let mut libraries: Vec<SourceId> = Vec::new();
        for identity in called.iter().chain(&related) {
            if !libraries.contains(&identity.library) {
                libraries.push(identity.library);
            }
        }
        let library = |identity: &Identity| libraries.iter().position(|&one| one == identity.library).unwrap() as u64;
        w.uvar(libraries.len() as u64);
        libraries.iter().for_each(|one| w.raw(&one.0));
        w.uvar(called.len() as u64);
        for (identity, &size) in called.iter().zip(&sizes) {
            w.uvar(library(identity));
            w.u64(identity.number);
            w.uvar(size);
        }
        w.uvar(related.len() as u64);
        for name in &related {
            w.uvar(library(name));
            w.u64(name.number);
        }
        w.uvar(self.outside.len() as u64);
        let mut before = 0;
        for &one in &self.outside {
            w.uvar(one - before);
            before = one;
        }
        w.uvar(self.rows.len() as u64);
        [ids, nodes, targets, data].iter().for_each(|column| w.raw(&column.bytes));
        for (&row, &kind) in self.rows.iter().zip(&self.local) {
            if sizes[kind as usize] == 0 {
                let payload = source.payload_at(row);
                w.uvar(payload.len() << 1 | matches!(payload, Payload::Large(_)) as u64);
            }
        }
        for at in 0..kinds.len() as u16 {
            if sizes[at as usize] == 1 {
                continue;
            }
            for (&row, _) in self.rows.iter().zip(&self.local).filter(|&(_, &kind)| kind == at) {
                match source.payload_at(row) {
                    Payload::Small(bytes) => w.raw(bytes),
                    Payload::Large(large) => large.chunks().iter().for_each(|payload_chunk| w.raw(&payload_chunk.hash().0)),
                }
            }
        }
        Written {
            bytes: w.bytes,
            nodes: self.rows.len() as u64,
            kinds: kinds.into_iter().map(Kind).collect(),
            relations: relations.into_iter().map(Relation).collect(),
        }
    }

    #[inline]
    fn inside(&self, source: &Source, id: Id) -> Option<u32> {
        let row = source.row(id);
        (row != NO_ROW).then(|| self.place[row as usize]).filter(|&place| place != NO_ROW)
    }
}

/// A block's columns, read and found to hold together.
pub struct Nodes<'a> {
    pub parent: Id,
    tops: usize,
    pub ids: Vec<Id>,
    kinds: Vec<(Identity, u64)>,
    relations: Vec<Identity>,
    kind: Vec<u16>,
    /// How many children each has here, or `OPEN`.
    children: Vec<u32>,
    links: Vec<u32>,
    references: Vec<(u16, Id, &'a [u8])>,
    /// For each kind whose payloads have lengths of their own, the lengths and which are large.
    lengths: Vec<Vec<(u64, bool)>>,
    /// The bytes of each kind's payloads.
    payloads: Vec<&'a [u8]>,
}

/// Things are listed in the order they are met, so one that is new is the next in its list.
#[inline]
fn met(count: &mut usize, one: u64, all: usize, what: &str) -> Read<u16> {
    if one >= all as u64 || one as usize > *count {
        return corrupt!("a block names {what} {one} where {count} of its {all} were met");
    }
    *count += (one as usize == *count) as usize;
    Ok(one as u16)
}

/// The bytes a payload takes in its block.
#[inline]
fn takes(length: u64, large: bool) -> u64 {
    if large { 32 * length.div_ceil(CHUNK as u64) } else { length }
}

impl<'a> Nodes<'a> {
    pub fn read(bytes: &'a [u8]) -> Read<Nodes<'a>> {
        let r = &mut Reader::new(bytes);
        let form = r.u8()?;
        if form != FORM {
            return corrupt!("a block of nodes begins with {form}");
        }
        let Some(parent) = Id::signed(r.svar()?) else {
            return corrupt!("a block lies under an id there can't be");
        };
        let tops = r.uvar()? as usize;
        let (kinds, relations) = read_identities(r)?;
        let count = r.count(1, "the nodes a block points at")?;
        let mut outside: Vec<Id> = Vec::with_capacity(count);
        for _ in 0..count {
            let step = r.uvar()?;
            let one = step.saturating_add(outside.last().map_or(0, |id| id.number()));
            if one > Id::MOST || step == 0 && !outside.is_empty() {
                return corrupt!("a block points at {one}, out of order or an id there can't be");
            }
            outside.push(Id(one));
        }

        let count = r.count(4, "a block")?;
        let mut ids = Vec::with_capacity(count);
        let (mut before, mut rising) = (0u64, true);
        for at in 0..count {
            let id = before.wrapping_add(r.svar()? as u64);
            if id > Id::MOST {
                return corrupt!("a node has the id {id}, which there can't be");
            }
            rising &= at == 0 || id > before;
            before = id;
            ids.push(Id(id));
        }
        once_each(&ids, rising, &outside)?;

        let (mut kind, mut children, mut links) = (Vec::with_capacity(count), Vec::with_capacity(count), Vec::with_capacity(count));
        let mut heads: Vec<(u16, u8)> = Vec::new();
        let (mut kinds_met, mut relations_met) = (0, 0);
        // How many children the nodes so far still wait for. None is where the next top comes.
        let (mut tops_met, mut waiting) = (0, 0u64);
        for _ in 0..count {
            kind.push(met(&mut kinds_met, r.uvar()?, kinds.len(), "kind")?);
            let top = waiting == 0;
            tops_met += top as usize;
            waiting -= !top as u64;
            let under = r.uvar()?;
            if under == 1 {
                // Only the children of an open node lie in a chunk apart from it, and those are tops.
                if !top {
                    return corrupt!("a node that is not a top of its block is open");
                }
                children.push(OPEN);
            } else if under & 1 == 1 || under >> 1 >= count as u64 {
                return corrupt!("a node claims {} children in a block of {count}", under >> 1);
            } else {
                children.push((under >> 1) as u32);
                waiting += under >> 1;
            }
            let count = r.count(1, "the references of a node")?;
            links.push(count as u32);
            for _ in 0..count {
                let head = r.uvar()?;
                heads.push((met(&mut relations_met, head >> 2, relations.len(), "relation")?, (head & 3) as u8));
            }
        }
        if tops_met != tops || waiting > 0 || tops == 0 {
            return corrupt!("a block says it has {tops} tops and has {tops_met}");
        }
        if kinds_met != kinds.len() || relations_met != relations.len() {
            return corrupt!("a block names kinds or relations that nothing in it has");
        }

        let mut references: Vec<(u16, Id, &[u8])> = Vec::with_capacity(heads.len());
        let mut used = vec![false; outside.len()];
        for &(relation, says) in &heads {
            let mut target = Id::NONE;
            if says & 1 == 0 {
                let at = r.uvar()?;
                let place = (at >> 1) as usize;
                let found = if at & 1 == 0 { ids.get(place) } else { outside.get(place) };
                let Some(&id) = found else {
                    return corrupt!("a reference names place {place}, which there is none of");
                };
                if at & 1 == 1 {
                    used[place] = true;
                }
                target = id;
            }
            references.push((relation, target, &[]));
        }
        if used.contains(&false) {
            return corrupt!("a block names a node it points at, and no reference does");
        }
        for (reference, &(_, says)) in references.iter_mut().zip(&heads) {
            if says & 2 != 0 {
                let length = r.count(1, "a reference's data")?;
                if length == 0 || length > MOST_DATA {
                    return corrupt!("a reference says it has data and has {length} bytes of it");
                }
                reference.2 = r.take(length)?;
            }
        }

        let mut totals = vec![0u64; kinds.len()];
        let mut lengths: Vec<Vec<(u64, bool)>> = vec![Vec::new(); kinds.len()];
        for &kind in &kind {
            let kind = kind as usize;
            let (length, large) = if kinds[kind].1 > 0 {
                (kinds[kind].1 - 1, false)
            } else {
                let head = r.uvar()?;
                lengths[kind].push((head >> 1, head & 1 == 1));
                (head >> 1, head & 1 == 1)
            };
            if large != (length > LARGE as u64) {
                return corrupt!("a payload of {length} bytes is {} large", if large { "called" } else { "not called" });
            }
            totals[kind] = totals[kind].saturating_add(takes(length, large));
        }
        let mut payloads = Vec::with_capacity(kinds.len());
        for (at, &total) in totals.iter().enumerate() {
            let of_own = &lengths[at];
            if kinds[at].1 == 0 && of_own.iter().all(|&one| one == of_own[0] && !one.1) {
                return corrupt!("a block gives a length to each payload of a kind whose payloads are as long as each other");
            }
            if total > r.left() as u64 {
                return corrupt!("a block claims {total} bytes of payloads, and {} are left", r.left());
            }
            payloads.push(r.take(total as usize)?);
        }
        r.end("a block of nodes")?;
        Ok(Nodes { parent, tops, ids, kinds, relations, kind, children, links, references, lengths, payloads })
    }

    /// Its tops, as places in its nodes.
    fn tops(&self) -> Vec<usize> {
        let mut tops = Vec::with_capacity(self.tops.min(self.ids.len()));
        let mut waiting = 0u64;
        for (at, &children) in self.children.iter().enumerate() {
            if waiting == 0 {
                tops.push(at);
                waiting = 1;
            }
            waiting += if children == OPEN { 0 } else { children as u64 };
            waiting -= 1;
        }
        tops
    }

    /// Puts the nodes into a source that has each top as a node that is not read yet. `chunk` finds a chunk of a large payload by
    /// its hash and length. Everything is looked at before the source changes, so a block that is refused leaves it as it was.
    /// `runs` is where its ids may be, so no block takes one that another holds.
    pub fn put(
        &self,
        source: &mut Source,
        runs: &[(u64, u64)],
        payload_chunk: &dyn Fn(Hash, u64) -> Option<PayloadChunk>,
    ) -> Read<()> {
        let mut kinds = Vec::with_capacity(self.kinds.len());
        for (name, _) in &self.kinds {
            match source.kinds.find(*name) {
                Some(kind) => kinds.push(kind),
                None => {
                    return corrupt!("a block holds kind {} of {}, which the file does not name", name.number, name.library);
                }
            }
        }
        let mut relations = Vec::with_capacity(self.relations.len());
        for name in &self.relations {
            match source.kinds.find_relation(*name) {
                Some(relation) => relations.push(relation),
                None => {
                    return corrupt!("a block holds relation {} of {}, which the file does not name", name.number, name.library);
                }
            }
        }
        self.check(source, runs, &kinds)?;
        let mut large = self.large(payload_chunk)?.into_iter();

        let refused = |why: crate::Refused| crate::Corrupt(why.0);
        let top_row = source.row(self.parent);
        let mut rows: Vec<u32> = Vec::with_capacity(self.ids.len());
        // Every node but the tops is a child here. Each parent's lie together, in the order the parents come.
        let mut child_rows = vec![0u32; self.ids.len() - self.tops];
        let mut starts = Vec::with_capacity(self.ids.len());
        let mut next_start = 0u32;
        // The nodes on the way down that still wait for children: the row, where the next child goes, and where they end.
        let mut above: Vec<(u32, u32, u32)> = Vec::new();
        for (at, (&id, &kind)) in self.ids.iter().zip(&self.kind).enumerate() {
            let parent = above.last().map_or(top_row, |&(row, ..)| row);
            let row = source.arrived(id, kinds[kind as usize], parent).map_err(refused)?;
            if let Some((_, next, _)) = above.last_mut() {
                child_rows[*next as usize] = row;
                *next += 1;
            }
            rows.push(row);
            starts.push(next_start);
            if self.children[at] != OPEN && self.children[at] > 0 {
                above.push((row, next_start, next_start + self.children[at]));
                next_start += self.children[at];
            }
            while above.last().is_some_and(|&(_, next, end)| next == end) {
                above.pop();
            }
        }
        let base = source.add_children(&child_rows).map_err(refused)?;
        let mut references = self.references.iter();
        for (at, &row) in rows.iter().enumerate() {
            if self.children[at] != OPEN {
                source.give_children(row, base + starts[at], self.children[at]);
            }
            source.start_links(row, self.links[at]).map_err(refused)?;
            for &(relation, target, data) in references.by_ref().take(self.links[at] as usize) {
                source.push_link(relations[relation as usize], target, data).map_err(refused)?;
            }
        }

        let mut of_kind: Vec<Vec<u32>> = vec![Vec::new(); kinds.len()];
        rows.iter().zip(&self.kind).for_each(|(&row, &kind)| of_kind[kind as usize].push(row));
        for (at, rows) in of_kind.iter().enumerate() {
            let (kind, size, mut values) = (kinds[at], self.kinds[at].1, self.payloads[at]);
            if size > 0 {
                source.set_values(kind, rows, size as usize - 1, values).map_err(refused)?;
                continue;
            }
            for (&row, &(length, is_large)) in rows.iter().zip(&self.lengths[at]) {
                let (value, rest) = values.split_at(takes(length, is_large) as usize);
                if is_large {
                    source.set_large(kind, row, large.next().unwrap()).map_err(refused)?;
                } else {
                    source.set_value(kind, row, value).map_err(refused)?;
                }
                values = rest;
            }
        }
        Ok(())
    }

    /// Its tops are those the index has here, and no other node of it is in the source.
    fn check(&self, source: &Source, runs: &[(u64, u64)], kinds: &[Kind]) -> Read<()> {
        let mut tops = self.tops().into_iter().peekable();
        let mut run = (0, 0);
        for (at, &id) in self.ids.iter().enumerate() {
            let number = id.number();
            if number < run.0 || number >= run.1 {
                let after = runs.partition_point(|&(start, _)| start <= number);
                run = after.checked_sub(1).map_or((0, 0), |at| runs[at]);
                if number >= run.1 {
                    return corrupt!("{id} is in a block that the index does not say it is in");
                }
            }
            if id.number() >= source.next {
                return corrupt!("{id} is at or past the next id, {}", source.next);
            }
            let row = source.row(id);
            if tops.next_if(|&top| top == at).is_none() {
                if row != NO_ROW {
                    return corrupt!("{id} is in the source twice");
                }
            } else if row == NO_ROW || !source.is_apart(row) || source.parent(id) != self.parent {
                return corrupt!("{id} is no top that the index says lies here");
            } else if source.rows[row as usize].kind != kinds[self.kind[at] as usize] {
                return corrupt!("{id} is of another kind than the index says");
            } else if (self.children[at] == OPEN) != (source.rows[row as usize].children > 0) {
                return corrupt!("{id} has its children in another place than the index says");
            }
        }
        Ok(())
    }

    /// Its large payloads, kind by kind as their hashes lie.
    fn large(&self, payload_chunk: &dyn Fn(Hash, u64) -> Option<PayloadChunk>) -> Read<Vec<Large>> {
        let mut all = Vec::new();
        for (lengths, payloads) in self.lengths.iter().zip(&self.payloads) {
            if !lengths.iter().any(|&(_, large)| large) {
                continue;
            }
            let mut r = Reader::new(payloads);
            for &(length, large) in lengths {
                if !large {
                    r.take(length as usize)?;
                    continue;
                }
                let mut payload_chunks = Vec::new();
                for start in (0..length).step_by(CHUNK) {
                    let hash = r.hash()?;
                    match payload_chunk(hash, (length - start).min(CHUNK as u64)) {
                        Some(payload_chunk) => payload_chunks.push(payload_chunk),
                        None => {
                            return corrupt!("a large payload has a chunk {hash} that the index does not list");
                        }
                    }
                }
                all.push(Large::from_chunks(length, payload_chunks));
            }
        }
        Ok(all)
    }
}

/// No id comes twice, and none that the block holds is in the list of those it does not.
fn once_each(ids: &[Id], rising: bool, outside: &[Id]) -> Read<()> {
    let mut sorted = Vec::new();
    let ids = if rising {
        ids
    } else {
        sorted.extend_from_slice(ids);
        sorted.sort_unstable();
        &sorted
    };
    if let Some(two) = ids.windows(2).find(|two| two[0] == two[1]) {
        return corrupt!("{} is in a block twice", two[0]);
    }
    let mut at = 0;
    for &one in outside {
        while at < ids.len() && ids[at] < one {
            at += 1;
        }
        if ids.get(at) == Some(&one) {
            return corrupt!("a block says {one} lies outside it, and holds it");
        }
    }
    Ok(())
}

#[allow(clippy::type_complexity)]
fn read_identities(r: &mut Reader) -> Read<(Vec<(Identity, u64)>, Vec<Identity>)> {
    let count = r.count(16, "the libraries of a block")?;
    let mut libraries = Vec::with_capacity(count);
    for _ in 0..count {
        let library = r.source_id()?;
        if libraries.contains(&library) {
            return corrupt!("a block names library {library} twice");
        }
        libraries.push(library);
    }
    let mut seen = 0;
    let mut identity = |r: &mut Reader| -> Read<Identity> {
        let library = met(&mut seen, r.uvar()?, libraries.len(), "library")?;
        Ok(Identity::new(libraries[library as usize], r.u64()?))
    };
    let count = r.count(10, "the kinds of a block")?;
    let mut kinds = Vec::with_capacity(count);
    for _ in 0..count {
        kinds.push((identity(r)?, r.uvar()?));
    }
    let count = r.count(9, "the relations of a block")?;
    let mut relations = Vec::with_capacity(count);
    for _ in 0..count {
        relations.push(identity(r)?);
    }
    if seen != libraries.len() || kinds.len() > u16::MAX as usize || relations.len() > u16::MAX as usize {
        return corrupt!("a block names libraries that none of its kinds is of");
    }
    Ok((kinds, relations))
}
