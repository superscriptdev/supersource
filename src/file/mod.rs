//! A source on disk: blocks and an index of them. `FORMAT.md` has every byte of it.
//!
//! [`File::open`] reads the index alone, and answers a source that knows all its parts and has read none. Then
//! [`File::read_part`] reads one, and [`File::read_all`] the rest. [`File::save`] adds the blocks that changed at the end of the
//! file, and [`create`] writes a file whole.

mod beside;
mod block;
mod cut;
mod index;
mod store;

use crate::bytes::{Corrupt, deflate::deflate};
use crate::kinds::{Kind, Kinds, Relation};
use crate::source::{Held, Lost, NO_ROW, Payload, Piece, Refused, Source, Unread};
use crate::{Hash, Id};
use cut::Cut;
pub use index::{Entry, Part, Top};
use index::{Head, Slot};
use std::collections::HashMap;
use std::fmt;
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub use store::{Place, Store};

/// How much a file says about its kinds. Each level says all that the one before it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Default)]
#[repr(u8)]
pub enum Described {
    /// The hash of each kind's layout, so a program that has the same one reads the bytes and any other refuses them.
    Sealed = 0,
    /// And the state of the library that declares it, so its shape can be fetched.
    ByReference = 1,
    /// And its shape, so the file reads alone.
    #[default]
    Shapes = 2,
    /// And the notes and units of its fields, for someone with nothing but the file.
    Everything = 3,
}

impl Described {
    fn from_code(code: u8) -> Option<Described> {
        [Described::Sealed, Described::ByReference, Described::Shapes, Described::Everything].get(code as usize).copied()
    }
}

/// How a file is written.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct How {
    pub described: Described,
    /// 0 leaves blocks as they are, and 1 to 9 compress each alone, from the fastest to the smallest.
    pub compression: u8,
}

/// Why a file could not be read or written.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// The bytes do not begin as a source does.
    NotASource,
    /// The file is of a version this program does not read.
    Version(u16),
    Lost(Lost),
    Refused(Refused),
    System(String),
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Failed::NotASource => f.write_str("it is not a source"),
            Failed::Version(version) => write!(f, "it is of version {version}, and this program reads {}", index::MAJOR),
            Failed::Lost(lost) => lost.fmt(f),
            Failed::Refused(refused) => refused.fmt(f),
            Failed::System(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Failed {}

impl From<Corrupt> for Failed {
    fn from(why: Corrupt) -> Self {
        Failed::Lost(Lost::Damaged(why.0))
    }
}

impl From<Lost> for Failed {
    fn from(lost: Lost) -> Self {
        Failed::Lost(lost)
    }
}

impl From<Refused> for Failed {
    fn from(refused: Refused) -> Self {
        Failed::Refused(refused)
    }
}

impl From<std::io::Error> for Failed {
    fn from(why: std::io::Error) -> Self {
        Failed::System(why.to_string())
    }
}

/// An open file. It reads a source's parts as they are asked for, and knows where every block lies, so a save writes what changed.
pub struct File {
    store: Arc<Store>,
    path: Option<PathBuf>,
    slot: Slot,
    head: Head,
    entries: Vec<Entry>,
    /// Where each piece of a large payload lies.
    pieces: HashMap<Hash, Place>,
    /// The source the file was last the same as, and its count of changes then.
    saved: u64,
    clock: u32,
    /// The newest head could not be read, so this is the one before it.
    pub fell_back: bool,
}

impl File {
    /// Opens a file and reads its index. The source knows every part, and has read none.
    pub fn open(path: impl AsRef<Path>) -> Result<(File, Source), Failed> {
        let store = Store::Disk(std::fs::File::open(&path)?);
        let (mut file, source) = File::of(store)?;
        file.path = Some(path.as_ref().to_path_buf());
        Ok((file, source))
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<(File, Source), Failed> {
        File::of(Store::Memory(bytes))
    }

    /// A file read whole, with every part in the source. A damaged part is an error here, and [`File::read_all`] reads around it.
    pub fn read(path: impl AsRef<Path>) -> Result<(File, Source), Failed> {
        let (mut file, mut source) = File::open(path)?;
        match file.read_all(&mut source).into_iter().next() {
            Some((_, lost)) => Err(lost.into()),
            None => Ok((file, source)),
        }
    }

    fn of(store: Store) -> Result<(File, Source), Failed> {
        let length = store.length()?;
        if length < 12 || store.at(0, 8)? != index::MAGIC {
            return Err(Failed::NotASource);
        }
        let version = store.at(8, 2)?;
        let version = u16::from_le_bytes([version[0], version[1]]);
        if version != index::MAJOR {
            return Err(Failed::Version(version));
        }
        let header = store.at(0, index::HEADER as u64)?;
        let store = Arc::new(store);
        let mut why = Failed::from(Corrupt("neither of its slots names a head".into()));
        for (place, slot) in index::slots(&header).into_iter().enumerate() {
            match File::at(&store, slot) {
                Ok((mut file, source)) => {
                    file.fell_back = place > 0;
                    return Ok((file, source));
                }
                // The newest is what a reader wants to hear about, when the other one fails as well.
                Err(failed) if place == 0 => why = failed,
                Err(_) => {}
            }
        }
        Err(why)
    }

    fn at(store: &Arc<Store>, slot: Slot) -> Result<(File, Source), Failed> {
        let head = Place { offset: slot.offset, length: slot.length, stored: 0, hash: slot.hash };
        let head = Head::read(&store.read(&head)?)?;
        let kinds = index::read_kinds(&store.read(&head.kinds)?)?;
        let mut entries = Vec::new();
        for page in &head.pages {
            index::read_page(&store.read(page)?, &kinds, &mut entries)?;
        }
        let pieces = entries.iter().filter(|entry| entry.part.is_none()).map(|entry| (entry.place.hash, entry.place)).collect();
        let source = stand_ins(&head, kinds, &entries)?;
        let (saved, clock) = (source.tag.number(), source.clock);
        Ok((File { store: store.clone(), path: None, slot, head, entries, pieces, saved, clock, fell_back: false }, source))
    }

    /// Every block, in the order of the source. A part is read by its place here.
    pub fn index(&self) -> &[Entry] {
        &self.entries
    }

    /// The state the file holds. It is known without reading a part.
    pub fn state(&self) -> Hash {
        self.head.state
    }

    pub fn described(&self) -> Described {
        self.head.described
    }

    /// The block that holds a node which is not read yet.
    pub fn part_of(&self, source: &Source, id: Id) -> Option<usize> {
        source.unread.block_of(id).map(|block| block as usize)
    }

    /// Reads one block into the source. One that is read already is left as it is.
    pub fn read_part(&self, source: &mut Source, block: usize) -> Result<(), Lost> {
        if source.unread.blocks.get(block) != Some(&true) || self.entries[block].part.is_none() {
            return Ok(());
        }
        let bytes = self.store.read(&self.entries[block].place)?;
        self.put(source, block, &block::Nodes::read(&bytes).map_err(|why| Lost::Damaged(why.0))?)
    }

    fn put(&self, source: &mut Source, block: usize, nodes: &block::Nodes) -> Result<(), Lost> {
        let entry = &self.entries[block];
        let Some(part) = &entry.part else {
            return Ok(());
        };
        if nodes.parent != part.parent || nodes.ids.len() as u64 != part.nodes || nodes.ids[0] != part.tops[0].id {
            return Err(Lost::Damaged(format!("block {block} holds other parts than the index says")));
        }
        let piece = |hash: Hash, length: u64| {
            let place = self.pieces.get(&hash).filter(|place| place.length == length)?;
            Some(Piece::in_file(self.store.clone(), *place))
        };
        nodes.put(source, &part.runs, &piece).map_err(|why| Lost::Damaged(why.0))?;
        source.unread.blocks[block] = false;
        Ok(())
    }

    /// Reads every part that is not read yet, and answers the blocks it could not read. The parts in those stay unread.
    pub fn read_all(&mut self, source: &mut Source) -> Vec<(usize, Lost)> {
        let nodes = self.entries.iter().filter_map(|entry| entry.part.as_ref()).map(|part| part.nodes as usize).sum();
        if source.unread.blocks.iter().all(|&unread| unread) {
            source.expect(nodes, 0);
        }
        let left: Vec<usize> = (0..source.unread.blocks.len()).filter(|&block| source.unread.blocks[block]).collect();
        let mut lost = Vec::new();
        for some in left.chunks(AT_ONCE) {
            let bytes = beside::each(some, |&block| self.store.read(&self.entries[block].place));
            let nodes = beside::each(&bytes, |bytes| match bytes {
                Ok(bytes) => block::Nodes::read(bytes).map_err(|why| Lost::Damaged(why.0)),
                Err(lost) => Err(lost.clone()),
            });
            for (&block, nodes) in some.iter().zip(nodes) {
                if let Err(why) = nodes.and_then(|nodes| self.put(source, block, &nodes)) {
                    lost.push((block, why));
                }
            }
        }
        lost
    }

    /// Writes what changed since the file was opened or saved, after everything that is in it. Answers how many bytes it added,
    /// which is none when the source is as the file has it.
    pub fn save(&mut self, source: &mut Source, how: How) -> Result<u64, Failed> {
        if let Some((_, lost)) = self.read_all(source).into_iter().next() {
            return Err(lost.into());
        }
        // Every part is here, and the blocks are numbered anew.
        source.unread = Unread::default();
        match (self.path.clone(), &*self.store) {
            (Some(path), _) => {
                let mut to = std::fs::OpenOptions::new().write(true).open(&path)?;
                let start = to.seek(SeekFrom::End(0))?;
                let (slot, saved) = self.append(source, how, &mut to, start)?;
                if let Some(slot) = slot {
                    to.sync_data()?;
                    to.seek(SeekFrom::Start(Slot::place(slot.generation)))?;
                    to.write_all(&slot.write())?;
                    to.sync_data()?;
                }
                Ok(saved)
            }
            (None, Store::Memory(bytes)) => {
                let mut bytes = bytes.clone();
                let start = bytes.len() as u64;
                let (slot, saved) = self.append(source, how, &mut bytes, start)?;
                if let Some(slot) = slot {
                    let at = Slot::place(slot.generation) as usize;
                    bytes[at..at + 64].copy_from_slice(&slot.write());
                    self.store = Arc::new(Store::Memory(bytes));
                }
                Ok(saved)
            }
            (None, Store::Disk(_)) => Err(Failed::System("the file has no path to save it at".into())),
        }
    }

    fn append(&mut self, source: &Source, how: How, to: &mut dyn Write, start: u64) -> Result<(Option<Slot>, u64), Failed> {
        let mut out = Out { to, at: start, compression: how.compression };
        let made = write_to(source, how, &mut out, Some(self))?;
        (self.saved, self.clock) = (source.tag.number(), source.clock);
        let head = made.head.write();
        if head == self.head.write() {
            return Ok((None, 0));
        }
        let offset = out.raw(&head)?;
        let generation = self.slot.generation + 1;
        let slot = Slot { generation, offset, length: head.len() as u64, hash: Hash::of(&head) };
        (self.slot, self.head, self.entries, self.pieces) = (slot, made.head, made.entries, made.pieces);
        Ok((Some(slot), out.at - start))
    }

    /// How many bytes of the file nothing uses, since saves wrote other blocks in their place. A file written whole has none.
    pub fn dead(&self) -> Result<u64, Failed> {
        let used: u64 = self
            .entries
            .iter()
            .map(|entry| &entry.place)
            .chain(&self.head.pages)
            .chain(self.head.others.iter().map(|(_, place)| place))
            .chain([&self.head.kinds])
            .filter(|place| place.is_held())
            .map(Place::takes)
            .sum();
        Ok(self.store.length()?.saturating_sub(used + self.slot.length + index::HEADER as u64))
    }

    /// The bytes of the file, when it is in memory.
    pub fn bytes(&self) -> Option<&[u8]> {
        match &*self.store {
            Store::Memory(bytes) => Some(bytes),
            Store::Disk(_) => None,
        }
    }
}

/// How many blocks are held in memory while they are read or written side by side.
const AT_ONCE: usize = 2048;

/// A source that has each part of a file as one that is not read yet.
fn stand_ins(head: &Head, kinds: Kinds, entries: &[Entry]) -> Result<Source, Failed> {
    let damaged = |why: String| Failed::Lost(Lost::Damaged(why));
    let mut source = Source::new(head.source);
    (source.kinds, source.next) = (kinds, head.next);
    let mut runs = Vec::new();
    // The children of each open node, as its blocks come.
    let mut under: HashMap<u32, Vec<u32>> = HashMap::new();
    for (block, entry) in entries.iter().enumerate() {
        let Some(part) = &entry.part else { continue };
        runs.extend(part.runs.iter().map(|&(start, end)| (start, end, block as u32)));
        let parent = source.row(part.parent);
        let first = source.ids.is_empty();
        let right =
            if first { part.parent.is_none() && part.tops.len() == 1 && part.tops[0].id == head.root } else { parent != NO_ROW };
        if !right {
            return Err(damaged(format!("block {block} lies under {}, which no block before it holds", part.parent)));
        }
        for top in &part.tops {
            if source.held(top.id) != Held::Gone || top.id.number() >= head.next {
                return Err(damaged(format!("the index has {} twice, or past the next id", top.id)));
            }
            let row = source.stand_in(top.id, top.kind, parent, top.label.as_deref(), top.weight)?;
            if parent != NO_ROW {
                under.entry(parent).or_default().push(row);
            }
        }
    }
    if source.ids.is_empty() != head.root.is_none() {
        return Err(damaged(format!("the root is {} and no block holds it", head.root)));
    }
    for (parent, children) in under {
        source.set_children(parent, &children)?;
    }
    runs.sort_unstable();
    if let Some(two) = runs.windows(2).find(|two| two[0].1 > two[1].0) {
        return Err(damaged(format!("blocks {} and {} both say they hold n{}", two[0].2, two[1].2, two[1].0)));
    }
    source.root = head.root;
    let tops = std::mem::take(&mut source.unread.tops);
    source.unread = Unread { runs, blocks: entries.iter().map(|entry| entry.part.is_some()).collect(), tops };
    Ok(source)
}

/// Bytes on their way to a file, and where the next ones will lie.
struct Out<'a> {
    to: &'a mut dyn Write,
    at: u64,
    compression: u8,
}

impl Out<'_> {
    fn raw(&mut self, bytes: &[u8]) -> Result<u64, Failed> {
        self.to.write_all(bytes)?;
        self.at += bytes.len() as u64;
        Ok(self.at - bytes.len() as u64)
    }

    fn block(&mut self, bytes: &[u8], hash: Hash) -> Result<Place, Failed> {
        self.packed(bytes, pack(bytes, self.compression).as_deref(), hash)
    }

    fn packed(&mut self, bytes: &[u8], packed: Option<&[u8]>, hash: Hash) -> Result<Place, Failed> {
        let length = bytes.len() as u64;
        if length > store::LONGEST {
            return Err(Refused("one block would be longer than a gigabyte".into()).into());
        }
        let stored = packed.map_or(0, |packed| packed.len() as u64);
        Ok(Place { offset: self.raw(packed.unwrap_or(bytes))?, length, stored, hash })
    }
}

/// The bytes compressed, when that makes them fewer.
fn pack(bytes: &[u8], level: u8) -> Option<Vec<u8>> {
    (level > 0 && bytes.len() > 64).then(|| deflate(bytes, level)).filter(|packed| packed.len() < bytes.len())
}

struct Made {
    head: Head,
    entries: Vec<Entry>,
    pieces: HashMap<Hash, Place>,
}

/// Writes every block that `old` does not hold already, and answers what the new head says. The head itself is the caller's to
/// write, once it knows whether anything else was.
fn write_to(source: &Source, how: How, out: &mut Out, old: Option<&File>) -> Result<Made, Failed> {
    let cut = cut::cut(source);
    let block_of = blocks_of(source, &cut);
    let mut runs = runs(source, &block_of, cut.groups.len());
    let mut pieces_in = pieces_in(source, &cut, &block_of);

    // What the file holds already: a block by its first part, and anything by its hash.
    let mut by_lead: HashMap<u64, &Entry> = HashMap::new();
    let mut held: HashMap<Hash, Place> = HashMap::new();
    if let Some(old) = old {
        for entry in &old.entries {
            if let Some(part) = &entry.part {
                by_lead.insert(part.tops[0].id.number(), entry);
            }
        }
        let places = old.entries.iter().map(|entry| &entry.place).chain(&old.head.pages).chain([&old.head.kinds]);
        held.extend(places.filter(|place| place.is_held()).map(|place| (place.hash, *place)));
    }

    // A block is as it was when it has the same parts in the same place and nothing in them changed.
    let ours = old.filter(|old| old.saved == source.tag.number());
    let same = |group: &cut::Group| -> Option<&Entry> {
        let old = ours?;
        let entry = *by_lead.get(&source.ids[group.tops[0] as usize].number())?;
        let part = entry.part.as_ref()?;
        let same = entry.place.is_held()
            && part.parent == source.id_at(group.parent)
            && part.tops.iter().map(|top| top.id).eq(group.tops.iter().map(|&row| source.ids[row as usize]))
            && group.tops.iter().all(|&row| source.changed[row as usize] <= old.clock);
        same.then_some(entry)
    };
    let top = |&row: &u32| {
        let id = source.ids[row as usize];
        let label = source.label(id).filter(|label| label.len() <= index::LABEL).map(Into::into);
        Top { id, kind: source.rows[row as usize].kind, weight: cut.weight[row as usize], label }
    };
    let mut entries: Vec<Entry> = Vec::new();
    let mut pieces: HashMap<Hash, Place> = HashMap::new();
    for (some, groups) in cut.groups.chunks(AT_ONCE).enumerate() {
        let fresh: Vec<&cut::Group> = groups.iter().filter(|group| same(group).is_none()).collect();
        let made = beside::each_with(&fresh, block::Encoder::default, |encoder, group| {
            let written = encoder.write(source, &cut, group);
            let (hash, packed) = (Hash::of(&written.bytes), pack(&written.bytes, how.compression));
            (written, hash, packed)
        });
        let mut made = made.into_iter();
        for (at, group) in groups.iter().enumerate() {
            let at = some * AT_ONCE + at;
            let tops: Vec<Top> = group.tops.iter().map(top).collect();
            let runs = std::mem::take(&mut runs[at]);
            let (place, part) = match same(group) {
                Some(entry) => (entry.place, Part { tops, runs, ..entry.part.clone().unwrap() }),
                None => {
                    let (written, hash, packed) = made.next().unwrap();
                    let place = match held.get(&hash) {
                        Some(place) => *place,
                        None => out.packed(&written.bytes, packed.as_deref(), hash)?,
                    };
                    held.insert(hash, place);
                    let (mut kinds, mut relations) = (written.kinds, written.relations);
                    kinds.sort_unstable();
                    relations.sort_unstable();
                    (place, Part { parent: source.id_at(group.parent), tops, nodes: written.nodes, kinds, relations, runs })
                }
            };
            entries.push(Entry { place, part: Some(part) });
            for piece in std::mem::take(&mut pieces_in[at]) {
                let hash = piece.hash();
                if pieces.contains_key(&hash) {
                    continue;
                }
                let place = match held.get(&hash) {
                    Some(place) => *place,
                    None => out.block(&piece.bytes()?, hash)?,
                };
                pieces.insert(hash, place);
                entries.push(Entry { place, part: None });
            }
        }
    }

    let kinds = index::write_kinds(&source.kinds, how.described);
    let place = |out: &mut Out, bytes: &[u8]| -> Result<Place, Failed> {
        let hash = Hash::of(bytes);
        match held.get(&hash) {
            Some(place) => Ok(*place),
            None => out.block(bytes, hash),
        }
    };
    let kinds = place(out, &kinds)?;
    let mut pages = Vec::new();
    for page in index::write_pages(&entries) {
        pages.push(place(out, &page)?);
    }
    let head = Head {
        source: source.id,
        root: source.root,
        next: source.next,
        described: how.described,
        state: state_of(source.id, source.root, &source.kinds, &entries),
        kinds,
        pages,
        others: old.map(|old| old.head.others.clone()).unwrap_or_default(),
    };
    Ok(Made { head, entries, pieces })
}

/// The block each row lies in.
fn blocks_of(source: &Source, cut: &Cut) -> Vec<u32> {
    let mut block_of = vec![NO_ROW; source.rows.len()];
    for (at, group) in cut.groups.iter().enumerate() {
        for &top in &group.tops {
            cut.in_block(top).iter().for_each(|&row| block_of[row as usize] = at as u32);
        }
    }
    block_of
}

/// The runs of ids in each block.
fn runs(source: &Source, block_of: &[u32], blocks: usize) -> Vec<Vec<(u64, u64)>> {
    let mut runs: Vec<Vec<(u64, u64)>> = vec![Vec::new(); blocks];
    let mut last = NO_ROW;
    for (id, row) in source.rows_by_id() {
        let block = block_of[row as usize];
        match runs[block as usize].last_mut() {
            Some(run) if block == last => run.1 = id + 1,
            _ => runs[block as usize].push((id, id + 1)),
        }
        last = block;
    }
    runs
}

/// The pieces of the large payloads in each block, in the order of its nodes.
fn pieces_in(source: &Source, cut: &Cut, block_of: &[u32]) -> Vec<Vec<Piece>> {
    let mut pieces = vec![Vec::new(); cut.groups.len()];
    if source.has_large() {
        for &row in &cut.order {
            if let Payload::Large(large) = source.payload_at(row) {
                pieces[block_of[row as usize] as usize].extend_from_slice(large.pieces());
            }
        }
    }
    pieces
}

/// The hash that names one exact state of a source, from its index alone (`FORMAT.md`, "What a state's hash is").
fn state_of(id: crate::SourceId, root: Id, kinds: &Kinds, entries: &[Entry]) -> Hash {
    let mut w = crate::bytes::Writer::new();
    w.raw(b"supersource state 1");
    w.raw(&id.0);
    w.svar(root.as_signed());
    let (mut of_kinds, mut relations) = (vec![false; kinds.kinds().len()], vec![false; kinds.relations().len()]);
    for entry in entries {
        if let Some(part) = &entry.part {
            w.raw(&entry.place.hash.0);
            part.kinds.iter().for_each(|&Kind(at)| of_kinds[at as usize] = true);
            part.relations.iter().for_each(|&Relation(at)| relations[at as usize] = true);
        }
    }
    for (list, used) in [(kinds.kinds(), of_kinds), (kinds.relations(), relations)] {
        let mut used: Vec<_> = list.iter().zip(used).filter(|&(_, used)| used).map(|(about, _)| about).collect();
        used.sort_unstable_by_key(|about| about.name);
        for about in used {
            w.raw(&about.name.library.0);
            w.u64(about.name.number);
            w.raw(&kinds.layout(about).0);
        }
    }
    Hash::of(&w.bytes)
}

/// The state a source is in.
pub fn state(source: &Source) -> Result<Hash, Failed> {
    let mut out = Out { to: &mut std::io::sink(), at: index::HEADER as u64, compression: 0 };
    Ok(write_to(source, How::default(), &mut out, None)?.head.state)
}

/// A source as the bytes of a file, written whole.
pub fn write(source: &Source, how: How) -> Result<Vec<u8>, Failed> {
    let mut bytes = index::header().to_vec();
    let slot = write_whole(source, how, &mut bytes)?;
    let at = Slot::place(slot.generation) as usize;
    bytes[at..at + 64].copy_from_slice(&slot.write());
    Ok(bytes)
}

fn write_whole(source: &Source, how: How, to: &mut dyn Write) -> Result<Slot, Failed> {
    if source.unread.blocks.contains(&true) {
        return Err(Refused("parts of the source are not read yet".into()).into());
    }
    let mut out = Out { to, at: index::HEADER as u64, compression: how.compression };
    let head = write_to(source, how, &mut out, None)?.head.write();
    let offset = out.raw(&head)?;
    Ok(Slot { generation: 1, offset, length: head.len() as u64, hash: Hash::of(&head) })
}

/// Writes a source whole to a file, in the place of one that is there. The new bytes are on the disk before they take its place,
/// so a write that is cut short leaves the file that was. Answers the file, to save the source's later changes to.
pub fn create(path: impl AsRef<Path>, source: &Source, how: How) -> Result<File, Failed> {
    let path = path.as_ref();
    let mut beside = path.as_os_str().to_os_string();
    beside.push(".writing");
    let made = (|| -> Result<(), Failed> {
        let mut to = std::io::BufWriter::with_capacity(1 << 18, std::fs::File::create(&beside)?);
        to.write_all(&index::header())?;
        let slot = write_whole(source, how, &mut to)?;
        let mut to = to.into_inner().map_err(|why| why.into_error())?;
        to.seek(SeekFrom::Start(Slot::place(slot.generation)))?;
        to.write_all(&slot.write())?;
        to.sync_all()?;
        drop(to);
        Ok(std::fs::rename(&beside, path)?)
    })();
    if let Err(why) = made {
        let _ = std::fs::remove_file(&beside);
        return Err(why);
    }
    let (mut file, _) = File::open(path)?;
    (file.saved, file.clock) = (source.tag.number(), source.clock);
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SourceId;
    use crate::chance::Chance;
    use crate::kinds::shape::{Case, Choice, Field, Number, Record, Shape, Type};
    use crate::kinds::{Name, Reads};

    /// A source with a little of everything a file can hold.
    fn made(chance: &mut Chance, nodes: usize) -> Source {
        let library = SourceId([9; 16]);
        let mut source = Source::new(SourceId([8; 16]));
        let number = |number| Type::Number(number);
        let shapes = [
            Shape::Record(Record { align: 1, fields: vec![Field::body("", Type::Text)], ..Record::default() }),
            Shape::Choice(Choice {
                identity: Some(Name::new(library, 2)),
                name: "Side".into(),
                tag: Number::U8,
                size: 1,
                align: 1,
                room: 1,
                cases: vec![Case { identity: None, name: "left".into(), value: 0, record: None }],
            }),
            Shape::Record(Record {
                size: 8,
                align: 4,
                fields: vec![Field::new("at", number(Number::F32), 0), Field::new("side", Type::Shape(1), 4)],
                ..Record::default()
            }),
        ];
        for shape in shapes {
            source.kinds.add_shape(shape).unwrap();
        }
        for (word, reads) in [("text", Reads::Shape(0)), ("place", Reads::Shape(2)), ("any", Reads::Unknown)] {
            let kind = source.kinds.use_kind(Name::made(library, word), word);
            source.kinds.describe(kind, 8, reads);
        }
        source.kinds.use_relation(Name::made(library, "to"), "to");
        source.kinds.use_relation(Name::new(SourceId([7; 16]), 5), "elsewhere");
        let mut ids = vec![source.add_root(Kind(0), b"root").unwrap()];
        for _ in 0..nodes {
            let parent = ids[chance.up_to(ids.len() as u64) as usize];
            let (kind, length) = match chance.up_to(5) {
                0 => (1, 8),
                1 => (2, if chance.up_to(30) == 0 { 70_000 } else { chance.up_to(90) as usize }),
                _ => (0, 3),
            };
            let payload = if kind == 0 { b"one".to_vec() } else { chance.bytes(length) };
            let id = source.add(parent, chance.up_to(5) as usize, Kind(kind), &payload).unwrap();
            for _ in 0..chance.up_to(3) {
                let target = if chance.up_to(6) == 0 { Id::NONE } else { ids[chance.up_to(ids.len() as u64) as usize] };
                let data = if chance.up_to(2) == 0 { vec![] } else { chance.bytes(3) };
                source.connect(id, 0, Relation(chance.up_to(2) as u16), target, &data).unwrap();
            }
            ids.push(id);
        }
        source
    }

    fn changed(chance: &mut Chance, bytes: &[u8]) -> Vec<u8> {
        let mut bytes = bytes.to_vec();
        for _ in 0..1 + chance.up_to(2) {
            let at = chance.up_to(bytes.len() as u64) as usize;
            match chance.up_to(5) {
                0 => bytes[at] = chance.next() as u8,
                1 => bytes[at] = bytes[at].wrapping_add(1),
                2 => bytes[at] = bytes[at].wrapping_sub(1),
                3 => drop(bytes.remove(at)),
                _ => bytes[at] ^= 1 << chance.up_to(8),
            }
        }
        bytes
    }

    /// Every block is checked against its hash, so damage by chance never gets further. Here the hash is right and the
    /// block wrong, as one made to do harm is. It is refused, or it is the one way of writing what it says.
    #[test]
    fn a_block_made_wrong_is_refused_or_is_how_its_nodes_are_written() {
        let mut chance = Chance::new(1);
        let source = made(&mut chance, 4_000);
        let bytes = write(&source, How::default()).unwrap();
        let (whole, _) = File::from_bytes(bytes.clone()).unwrap();
        let parts: Vec<usize> = (0..whole.entries.len()).filter(|&block| whole.entries[block].part.is_some()).collect();
        assert!(parts.len() > 3);
        let mut taken = 0;
        for turn in 0..400 {
            let block = parts[turn % parts.len()];
            let raw = whole.store.read(&whole.entries[block].place).unwrap();
            let bad = changed(&mut chance, &raw);
            let (mut file, mut read) = File::from_bytes([&bytes[..], &bad].concat()).unwrap();
            file.entries[block].place =
                Place { offset: bytes.len() as u64, length: bad.len() as u64, stored: 0, hash: Hash::of(&bad) };
            if file.read_part(&mut read, block).is_err() {
                continue;
            }
            taken += 1;
            assert!(file.read_all(&mut read).is_empty());
            let again = write(&read, How::default()).unwrap();
            let (again, _) = File::from_bytes(again).unwrap();
            let tops = |entry: &Entry| entry.part.as_ref().unwrap().tops.iter().map(|top| top.id).collect::<Vec<_>>();
            let same = again.entries.iter().find(|entry| entry.part.is_some() && tops(entry) == tops(&whole.entries[block]));
            assert_eq!(same.unwrap().place.hash, Hash::of(&bad), "turn {turn}");
        }
        assert!(taken > 30, "{taken} of the changes were of a payload or a reference, which make another right block");
    }

    #[test]
    fn an_index_made_wrong_is_refused_or_read() {
        let mut chance = Chance::new(2);
        let source = made(&mut chance, 3_000);
        let bytes = write(&source, How::default()).unwrap();
        let (file, read) = File::from_bytes(bytes).unwrap();
        let (head, kinds) = (file.head.write(), file.store.read(&file.head.kinds).unwrap());
        let page = file.store.read(&file.head.pages[0]).unwrap();
        for _ in 0..4_000 {
            let bad = changed(&mut chance, &head);
            if let Ok(head) = Head::read(&bad) {
                assert!(head.write() == bad);
            }
            let _ = index::read_kinds(&changed(&mut chance, &kinds));
            let (bad, mut entries) = (changed(&mut chance, &page), Vec::new());
            if index::read_page(&bad, &read.kinds, &mut entries).is_ok() {
                let _ = stand_ins(&file.head, read.kinds.clone(), &entries);
            }
        }
    }

    #[test]
    fn a_source_as_deep_as_it_has_nodes_is_saved_and_read() {
        let mut source = made(&mut Chance::new(3), 0);
        let mut last = source.root;
        for _ in 0..40_000 {
            last = source.add_last(last, Kind(0), b"one").unwrap();
        }
        let bytes = write(&source, How::default()).unwrap();
        let (mut file, mut back) = File::from_bytes(bytes).unwrap();
        assert!(file.read_all(&mut back).is_empty());
        assert_eq!((back.len(), state(&back).unwrap()), (40_001, file.state()));
        back.delete(Id(1)).unwrap();
        assert_eq!(back.len(), 1);
    }
}
