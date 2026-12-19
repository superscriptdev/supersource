//! The index of a file: its header, its head, its pages and its kinds (`FORMAT.md` from "The header" to "The kinds").

use super::Described;
use super::cut::ends;
use super::store::Place;
use crate::bytes::{Read, Reader, Writer};
use crate::kinds::shape::{Shape, ShapeWriter, reached, read_shapes};
use crate::kinds::{About, Identity, Kind, Kinds, Reads, Relation, facts};
use crate::{Hash, Id, SourceId, corrupt};

pub const MAGIC: [u8; 8] = *b"\x8FSSRC\r\n\x1A";
pub const MAJOR: u16 = 1;
pub const MINOR: u16 = 0;
/// The header, with its two slots.
pub const HEADER: usize = 144;
const SLOTS: [usize; 2] = [16, 80];
const SLOT: usize = 64;

/// A page ends when it is this long, or a quarter of it where an id says so.
const PAGE: usize = 1 << 15;
/// The longest name a page holds.
pub const NAME: usize = 256;

/// Which head is the newest.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slot {
    pub generation: u64,
    pub offset: u64,
    pub length: u64,
    pub hash: Hash,
}

impl Slot {
    pub fn write(&self) -> [u8; SLOT] {
        let mut w = Writer::new();
        [self.generation, self.offset, self.length].into_iter().for_each(|number| w.u64(number));
        w.raw(&self.hash.0);
        let check = Hash::of(&w.bytes);
        w.raw(&check.0[..8]);
        w.bytes.try_into().unwrap()
    }

    fn read(bytes: &[u8]) -> Option<Slot> {
        let mut r = Reader::new(bytes);
        let slot = Slot { generation: r.u64().ok()?, offset: r.u64().ok()?, length: r.u64().ok()?, hash: r.hash().ok()? };
        (slot.generation > 0 && Hash::of(&bytes[..56]).0[..8] == bytes[56..64]).then_some(slot)
    }

    /// Where the slot for a generation lies. Each takes the place of the one before the last.
    pub fn place(generation: u64) -> u64 {
        SLOTS[(generation % 2) as usize] as u64
    }
}

pub fn header() -> [u8; HEADER] {
    let mut bytes = [0; HEADER];
    bytes[..8].copy_from_slice(&MAGIC);
    bytes[8..10].copy_from_slice(&MAJOR.to_le_bytes());
    bytes[10..12].copy_from_slice(&MINOR.to_le_bytes());
    bytes
}

/// The slots of a header that check, the newest first.
pub fn slots(header: &[u8]) -> Vec<Slot> {
    let mut slots: Vec<Slot> = SLOTS.iter().filter_map(|&at| Slot::read(&header[at..at + SLOT])).collect();
    slots.sort_by_key(|slot| std::cmp::Reverse(slot.generation));
    slots
}

#[derive(Clone, Debug)]
pub struct Head {
    pub source: SourceId,
    pub root: Id,
    pub next: u64,
    pub described: Described,
    pub state: Hash,
    pub kinds: Place,
    pub pages: Vec<Place>,
    /// Blocks of types this version doesn't know.
    pub others: Vec<(u64, Place)>,
}

impl Head {
    pub fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(3);
        w.raw(&self.source.0);
        w.svar(self.root.as_signed());
        w.uvar(self.next);
        w.u8(self.described as u8);
        w.raw(&self.state.0);
        self.kinds.write(&mut w);
        w.uvar(self.pages.len() as u64);
        self.pages.iter().for_each(|page| page.write(&mut w));
        w.uvar(self.others.len() as u64);
        for (what, place) in &self.others {
            w.uvar(*what);
            place.write(&mut w);
        }
        w.bytes
    }

    pub fn read(bytes: &[u8]) -> Read<Head> {
        let r = &mut Reader::new(bytes);
        let form = r.u8()?;
        if form != 3 {
            return corrupt!("a head begins with {form}");
        }
        let source = r.source_id()?;
        let Some(root) = Id::signed(r.svar()?) else {
            return corrupt!("the root has an id there can't be");
        };
        let next = r.uvar()?;
        if next > Id::MOST + 1 || root.is_some() && root.number() >= next {
            return corrupt!("the root is {root} and the next id {next}");
        }
        let code = r.u8()?;
        let Some(described) = Described::from_code(code) else {
            return corrupt!("a file says it is described as {code}");
        };
        let (state, kinds) = (r.hash()?, Place::read(r)?);
        let mut pages = Vec::new();
        for _ in 0..r.count(35, "the pages")? {
            pages.push(Place::read(r)?);
        }
        let mut others = Vec::new();
        for _ in 0..r.count(36, "the other blocks")? {
            others.push((r.uvar()?, Place::read(r)?));
        }
        r.end("the head")?;
        Ok(Head { source, root, next, described, state, kinds, pages, others })
    }
}

/// The kinds and relations a file names: those that a node or a reference of the source has. Each of the source's is at a place in
/// the file's list, or at none.
pub struct Named {
    kinds: Vec<Option<u16>>,
    relations: Vec<Option<u16>>,
}

impl Named {
    pub fn by(chunks: &[Chunk], kinds: &Kinds) -> Named {
        let (mut of_kinds, mut relations) = (vec![false; kinds.kinds().len()], vec![false; kinds.relations().len()]);
        for chunk in chunks {
            chunk.kinds.iter().for_each(|&Kind(at)| of_kinds[at as usize] = true);
            chunk.relations.iter().for_each(|&Relation(at)| relations[at as usize] = true);
        }
        Named { kinds: placed(&of_kinds), relations: placed(&relations) }
    }

    pub fn all(kinds: &Kinds) -> Named {
        Named { kinds: placed(&vec![true; kinds.kinds().len()]), relations: placed(&vec![true; kinds.relations().len()]) }
    }

    pub fn kinds<'a>(&'a self, kinds: &'a Kinds) -> impl Iterator<Item = &'a About> {
        kinds.kinds().iter().zip(&self.kinds).filter(|(_, at)| at.is_some()).map(|(about, _)| about)
    }

    pub fn relations<'a>(&'a self, kinds: &'a Kinds) -> impl Iterator<Item = &'a About> {
        kinds.relations().iter().zip(&self.relations).filter(|(_, at)| at.is_some()).map(|(about, _)| about)
    }

    fn kind(&self, kind: Kind) -> u16 {
        self.kinds[kind.0 as usize].unwrap()
    }
}

fn placed(used: &[bool]) -> Vec<Option<u16>> {
    let mut places = 0..;
    used.iter().map(|&used| if used { places.next() } else { None }).collect()
}

/// A block of nodes as the index has it: what it holds, so far as that can be said without reading it.
#[derive(Clone, Debug, PartialEq)]
pub struct Chunk {
    pub place: Place,
    /// The node its tops lie under, or none for the root's.
    pub parent: Id,
    pub tops: Vec<Top>,
    pub nodes: u64,
    pub kinds: Vec<Kind>,
    pub relations: Vec<Relation>,
    /// The first id of each run, and one past its last.
    pub runs: Vec<(u64, u64)>,
    /// The chunks of the large payloads in it, in the order of its nodes, each once.
    pub payload_chunks: Vec<Place>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Top {
    pub id: Id,
    pub kind: Kind,
    pub weight: u64,
    pub name: Option<Box<str>>,
}

impl Chunk {
    fn write(&self, w: &mut Writer, named: &Named) {
        self.place.write(w);
        w.svar(self.parent.as_signed());
        w.uvar(self.tops.len() as u64);
        let mut before = 0;
        for top in &self.tops {
            w.svar(top.id.number().wrapping_sub(before) as i64);
            before = top.id.number();
            w.uvar(named.kind(top.kind) as u64);
            w.uvar(top.weight);
            w.u8(top.name.is_some() as u8);
            if let Some(name) = &top.name {
                w.text(name);
            }
        }
        w.uvar(self.nodes);
        rising(w, self.kinds.iter().map(|&kind| named.kind(kind)));
        rising(w, self.relations.iter().map(|relation| named.relations[relation.0 as usize].unwrap()));
        w.uvar(self.runs.len() as u64);
        let mut before = 0;
        for &(start, end) in &self.runs {
            w.uvar(start - before);
            w.uvar(end - start);
            before = end;
        }
        w.uvar(self.payload_chunks.len() as u64);
        self.payload_chunks.iter().for_each(|payload_chunk| payload_chunk.write(w));
    }

    fn read(r: &mut Reader, kinds: &Kinds) -> Read<Chunk> {
        let place = Place::read(r)?;
        let Some(parent) = Id::signed(r.svar()?) else {
            return corrupt!("a chunk lies under an id there can't be");
        };
        let count = r.count(4, "the tops of a block")?;
        let mut tops = Vec::with_capacity(count);
        let mut before = 0u64;
        for _ in 0..count {
            before = before.wrapping_add(r.svar()? as u64);
            if before > Id::MOST {
                return corrupt!("the index names {before}, an id there can't be");
            }
            let (kind, weight) = (r.uvar()?, r.uvar()?);
            if kind >= kinds.kinds().len() as u64 {
                return corrupt!("the index names kind {kind} of {}", kinds.kinds().len());
            }
            let name = match r.u8()? {
                0 => None,
                1 => Some(r.text()?.into()),
                other => return corrupt!("a chunk says {other} of its name"),
            };
            tops.push(Top { id: Id(before), kind: Kind(kind as u16), weight, name });
        }
        let nodes = r.uvar()?;
        if tops.is_empty() || nodes < tops.len() as u64 || nodes > place.length {
            return corrupt!("a block is said to hold {nodes} nodes and {} tops in {} bytes", tops.len(), place.length);
        }
        let of_kinds = read_rising(r, kinds.kinds().len(), "kind")?.into_iter().map(Kind).collect();
        let relations = read_rising(r, kinds.relations().len(), "relation")?.into_iter().map(Relation).collect();
        let count = r.count(2, "the runs of ids")?;
        let mut runs = Vec::with_capacity(count);
        let mut before = 0u64;
        for _ in 0..count {
            let start = before.checked_add(r.uvar()?);
            let end = start.and_then(|start| start.checked_add(r.uvar().ok()?));
            let (Some(start), Some(end)) = (start, end) else {
                return corrupt!("a run of ids has no end");
            };
            if end <= start || end > Id::MOST + 1 {
                return corrupt!("a run of ids goes from {start} to {end}");
            }
            runs.push((start, end));
            before = end;
        }
        let mut payload_chunks = Vec::new();
        for _ in 0..r.count(35, "the payload chunks of a chunk")? {
            payload_chunks.push(Place::read(r)?);
        }
        Ok(Chunk { place, parent, tops, nodes, kinds: of_kinds, relations, runs, payload_chunks })
    }
}

fn rising(w: &mut Writer, numbers: impl ExactSizeIterator<Item = u16>) {
    w.uvar(numbers.len() as u64);
    let mut before = 0;
    for number in numbers {
        w.uvar((number - before) as u64);
        before = number;
    }
}

fn read_rising(r: &mut Reader, all: usize, what: &str) -> Read<Vec<u16>> {
    let count = r.count(1, what)?;
    let mut numbers: Vec<u16> = Vec::with_capacity(count);
    for _ in 0..count {
        let step = r.uvar()?;
        let before = numbers.last().copied();
        let number = step.saturating_add(before.unwrap_or(0) as u64);
        if number >= all as u64 || before.is_some() && step == 0 {
            return corrupt!("the index names {what} {number} of {all}");
        }
        numbers.push(number as u16);
    }
    Ok(numbers)
}

/// The chunks as the bytes of pages.
pub fn write_pages(chunks: &[Chunk], named: &Named) -> Vec<Vec<u8>> {
    let mut pages = Vec::new();
    let (mut body, mut count) = (Writer::new(), 0);
    let finish = |body: &mut Writer, count: &mut u64| {
        let mut page = Writer::new();
        page.u8(2);
        page.uvar(std::mem::take(count));
        page.raw(&std::mem::take(body).bytes);
        page.bytes
    };
    for chunk in chunks {
        if count > 0 && (body.len() >= PAGE || body.len() >= PAGE / 4 && ends(chunk.tops[0].id)) {
            pages.push(finish(&mut body, &mut count));
        }
        chunk.write(&mut body, named);
        count += 1;
    }
    if count > 0 {
        pages.push(finish(&mut body, &mut count));
    }
    pages
}

pub fn read_page(bytes: &[u8], kinds: &Kinds, into: &mut Vec<Chunk>) -> Read<()> {
    let r = &mut Reader::new(bytes);
    let form = r.u8()?;
    if form != 2 {
        return corrupt!("a page of the index begins with {form}");
    }
    let count = r.count(40, "a page of the index")?;
    into.reserve(count);
    for _ in 0..count {
        into.push(Chunk::read(r, kinds)?);
    }
    r.end("a page of the index")
}

// ---- the kinds ----------------------------------------------------------------------------------------------

/// Every library the kinds name, in the order they are first named.
fn libraries(kinds: &Kinds, of_kinds: &[&About], shapes: &[bool]) -> Vec<SourceId> {
    let mut libraries = Vec::new();
    let mut named = |identity: Identity| {
        if !libraries.contains(&identity.library) {
            libraries.push(identity.library);
        }
    };
    of_kinds.iter().for_each(|about| named(about.identity));
    for (shape, _) in kinds.shapes().iter().zip(shapes).filter(|&(_, &used)| used) {
        match shape {
            Shape::Record(record) => {
                record.identity.into_iter().chain(record.fields.iter().filter_map(|field| field.identity)).for_each(&mut named)
            }
            Shape::Enum(enum_) => {
                enum_.identity.into_iter().chain(enum_.cases.iter().filter_map(|case| case.identity)).for_each(&mut named)
            }
        }
    }
    libraries
}

pub fn write_kinds_as(kinds: &Kinds, named: &Named, described: Described) -> Vec<u8> {
    let of_kinds: Vec<&About> = named.kinds(kinds).collect();
    let relations: Vec<&About> = named.relations(kinds).collect();
    let both = [&of_kinds[..], &relations[..]].concat();
    // A kind says the hash of its layout where a reader can have its shape from elsewhere.
    let by_hash = |about: &About| match described {
        Described::Sealed => true,
        Described::ByReference => kinds.pins.contains_key(&about.identity.library),
        Described::Shapes | Described::Everything => false,
    };
    // The shapes that kinds written with one reach, in the order they have.
    let mut used = vec![false; kinds.shapes().len()];
    for about in &both {
        if let Reads::Shape(at) = about.reads
            && !by_hash(about)
        {
            reached(kinds.shapes(), at).into_iter().for_each(|at| used[at as usize] = true);
        }
    }
    let libraries = libraries(kinds, &both, &used);
    let library = |one: SourceId| libraries.iter().position(|&other| other == one).unwrap() as u64;
    let mut w = Writer::new();
    w.u8(4);
    w.uvar(libraries.len() as u64);
    for one in &libraries {
        w.raw(&one.0);
        w.u8(kinds.pins.contains_key(one) as u8);
        if let Some(pin) = kinds.pins.get(one) {
            w.raw(&pin.0);
        }
    }
    let mut place = vec![0u32; used.len()];
    let mut count = 0;
    for (at, &used) in used.iter().enumerate() {
        place[at] = count;
        count += used as u32;
    }
    w.uvar(count as u64);
    let writer = ShapeWriter { library: &library, place: &place, notes: described == Described::Everything };
    kinds.shapes().iter().zip(&used).filter(|&(_, &used)| used).for_each(|(shape, _)| writer.write(&mut w, shape));
    for (list, of_kinds) in [(of_kinds, true), (relations, false)] {
        w.uvar(list.len() as u64);
        for about in list {
            w.uvar(library(about.identity.library));
            w.u64(about.identity.number);
            w.text(&about.name);
            if of_kinds {
                w.u16(about.facts);
            }
            match about.reads {
                Reads::Unknown => w.u8(0),
                Reads::Shape(at) if !by_hash(about) => {
                    w.u8(2);
                    w.uvar(place[at as usize] as u64);
                }
                Reads::Layout(_) | Reads::Shape(_) => {
                    w.u8(1);
                    w.raw(&kinds.layout(about).0);
                }
            }
        }
    }
    w.bytes
}

/// The kinds with their shapes and all that is said of them, for a step.
pub fn write_kinds(kinds: &Kinds) -> Vec<u8> {
    write_kinds_as(kinds, &Named::all(kinds), Described::Everything)
}

pub fn read_kinds(bytes: &[u8]) -> Read<Kinds> {
    let r = &mut Reader::new(bytes);
    let form = r.u8()?;
    if form != 4 {
        return corrupt!("the kinds begin with {form}");
    }
    let mut kinds = Kinds::default();
    let mut libraries = Vec::new();
    for _ in 0..r.count(17, "the libraries")? {
        let library = r.source_id()?;
        match r.u8()? {
            0 => {}
            1 => {
                let pin = r.hash()?;
                kinds.pins.insert(library, pin);
            }
            other => return corrupt!("library {library} is pinned as {other}"),
        }
        libraries.push(library);
    }
    let shapes = read_shapes(r, &libraries)?;
    let count = shapes.len();
    if let Err(why) = kinds.set_shapes(shapes) {
        return corrupt!("{why}");
    }
    for of_kinds in [true, false] {
        for _ in 0..r.count(11, "the kinds")? {
            let Some(&library) = libraries.get(r.uvar()? as usize) else {
                return corrupt!("a kind is of no library");
            };
            let (identity, name) = (Identity::new(library, r.u64()?), r.text()?);
            let facts = if of_kinds { r.u16()? } else { 0 };
            if facts & !facts::ALL != 0 {
                return corrupt!("kind `{name}` has the facts {facts}");
            }
            let reads = match r.u8()? {
                0 => Reads::Unknown,
                1 => Reads::Layout(r.hash()?),
                2 => match r.uvar()? {
                    at if (at as usize) < count => Reads::Shape(at as u32),
                    at => return corrupt!("kind `{name}` has shape {at} of {count}"),
                },
                other => return corrupt!("kind `{name}` says {other} of its bytes"),
            };
            let there = if of_kinds { kinds.find(identity).is_some() } else { kinds.find_relation(identity).is_some() };
            if there || kinds.kinds().len().max(kinds.relations().len()) >= crate::kinds::MOST {
                return corrupt!("`{name}` is in the list of kinds twice, or the list is too long");
            }
            if of_kinds {
                let kind = kinds.use_kind(identity, name);
                kinds.describe(kind, facts, reads);
            } else {
                let relation = kinds.use_relation(identity, name);
                kinds.describe_relation(relation, reads);
            }
        }
    }
    r.end("the kinds")?;
    Ok(kinds)
}
