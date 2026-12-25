//! A source on disk: blocks and an index of them. `FORMAT.md` has every byte of it.
//!
//! [`File::open`] reads the index alone, and answers a source that knows all its chunks and has read none. Then
//! [`Source::read_chunk`] reads one, and [`Source::read_all`] the rest. [`File::save`] adds the blocks that changed at the end of
//! the file and leaves unread chunks as they are, and [`create`] writes a file whole. [`File::copy`] makes one that holds some of
//! the chunks.

mod alone;
mod beside;
mod block;
mod chunks;
mod copy;
mod cut;
mod index;
mod store;
mod write;

use crate::bytes::{Corrupt, Read, Reader, Writer};
use crate::kinds::Kinds;
use crate::source::{Lost, Refused, Source};
use crate::{Hash, corrupt};
pub(crate) use chunks::Index;
use chunks::{renumber, stand_ins};
pub use copy::Keep;
pub use index::{Chunk, MAJOR, MINOR, Top};
use index::{Head, Slot};
use std::collections::HashMap;
use std::fmt;
use std::io::{Read as _, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
pub use store::{Place, Store};
use write::{Made, Out, write_to};
pub use write::{create, state, write};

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
    /// Another program saved into the file after this one opened it, so it holds work that a save would leave out.
    Newer,
    System(String),
}

impl fmt::Display for Failed {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Failed::NotASource => f.write_str("it is not a source"),
            Failed::Version(version) => write!(f, "it is of version {version}, and this program reads {}", index::MAJOR),
            Failed::Lost(lost) => lost.fmt(f),
            Failed::Refused(refused) => refused.fmt(f),
            Failed::Newer => f.write_str("another program has saved into it since it was opened, so nothing was written"),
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

/// A file of another program that holds a state of a source, such as the picture it was read from or is written to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Foreign {
    /// The hash of the file's bytes, which says whether one that is found is it.
    pub bytes: Hash,
    /// Where to look for it.
    pub locator: String,
    /// What read or wrote it, and which version of that, since another may make other nodes of the same bytes.
    pub by: String,
}

impl Foreign {
    pub(crate) fn write(&self, w: &mut Writer) {
        w.raw(&self.bytes.0);
        w.text(&self.locator);
        w.text(&self.by);
    }

    pub(crate) fn read(r: &mut Reader) -> Read<Foreign> {
        Ok(Foreign { bytes: r.hash()?, locator: r.text()?.into(), by: r.text()?.into() })
    }
}

/// The type of the block that lists those.
const FOREIGN: u64 = 1;

fn write_foreign(all: &[(Hash, Foreign)]) -> Vec<u8> {
    let mut w = Writer::new();
    w.u8(5);
    w.uvar(all.len() as u64);
    for (state, foreign) in all {
        w.raw(&state.0);
        foreign.write(&mut w);
    }
    w.bytes
}

fn read_foreign(bytes: &[u8]) -> Read<Vec<(Hash, Foreign)>> {
    let r = &mut Reader::new(bytes);
    let form = r.u8()?;
    if form != 5 {
        return corrupt!("the list of other programs' files begins with {form}");
    }
    let mut all = Vec::new();
    for _ in 0..r.count(66, "the files of other programs")? {
        all.push((r.hash()?, Foreign::read(r)?));
    }
    r.end("the list of other programs' files")?;
    Ok(all)
}

/// An open file. It knows where every block lies, so a save writes what changed.
pub struct File {
    index: Arc<Index>,
    path: Option<PathBuf>,
    slot: Slot,
    /// The newest slot of the file when it was opened or saved, which is another than its own where the newest head is damaged.
    newest: Slot,
    head: Head,
    /// The kinds that the index names, by the numbers it has for them.
    kinds: Kinds,
    /// The files of other programs that go with it, each with the state that it holds. The source has changed since one was
    /// written when its state is another. A save writes the list.
    pub foreign: Vec<(Hash, Foreign)>,
    /// The source the file was last the same as, and its count of changes then.
    saved: u64,
    clock: u32,
    /// The newest head could not be read, so this is the one before it.
    pub fell_back: bool,
}

impl File {
    /// Opens a file and reads its index. The source knows every chunk, and has read none.
    pub fn open(path: impl AsRef<Path>) -> Result<(File, Source), Failed> {
        let (mut file, source) = File::of(Store::Disk(std::fs::File::open(&path)?))?;
        file.path = Some(path.as_ref().to_path_buf());
        Ok((file, source))
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<(File, Source), Failed> {
        File::of(Store::Memory(bytes))
    }

    /// A file read whole, with every chunk in the source. A damaged chunk is an error here, and [`Source::read_all`] reads around
    /// it.
    pub fn read(path: impl AsRef<Path>) -> Result<(File, Source), Failed> {
        let (file, mut source) = File::open(path)?;
        match source.read_all().into_iter().next() {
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
        let slots = index::slots(&header);
        let Some(&newest) = slots.first() else { return Err(why) };
        for (place, slot) in slots.into_iter().enumerate() {
            match File::at(&store, slot) {
                Ok((mut file, source)) => {
                    (file.fell_back, file.newest) = (place > 0, newest);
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
        let mut chunks = Vec::new();
        for page in &head.pages {
            index::read_page(&store.read(page)?, &kinds, &mut chunks)?;
        }
        let index = Index::new(store.clone(), chunks);
        let source = stand_ins(&head, kinds.clone(), &index)?;
        let mut foreign = Vec::new();
        for (_, place) in head.others.iter().filter(|(what, place)| *what == FOREIGN && place.is_held()) {
            foreign = read_foreign(&store.read(place)?)?;
        }
        let (saved, clock) = (source.tag.number(), source.clock);
        Ok((File { index, path: None, slot, newest: slot, head, kinds, foreign, saved, clock, fell_back: false }, source))
    }

    /// Every chunk, in the order of the source.
    pub fn chunks(&self) -> &[Chunk] {
        &self.index.chunks
    }

    /// The state the file holds. It is known without reading a chunk.
    pub fn state(&self) -> Hash {
        self.head.state
    }

    pub fn described(&self) -> Described {
        self.head.described
    }

    /// Every block that this copy holds and a new head may name, by its hash.
    fn held(&self) -> HashMap<Hash, Place> {
        let chunks = self.index.chunks.iter().map(|chunk| &chunk.place);
        let others = self.head.others.iter().map(|(_, place)| place);
        let all = chunks.chain(self.index.payload_chunks.values()).chain(&self.head.pages).chain(others).chain([&self.head.kinds]);
        all.filter(|place| place.is_held()).map(|place| (place.hash, *place)).collect()
    }

    /// Writes what changed since the file was opened or saved, after everything that is in it. Answers how many bytes it added,
    /// which is none when the source is as the file has it.
    ///
    /// A chunk of the source that is not read stays as it is in the file. One beside a change may have to be read, where the
    /// source is cut in other places than it was.
    pub fn save(&mut self, source: &mut Source, how: How) -> Result<u64, Failed> {
        let cut = self.cut(source)?;
        let read = &*source;
        let added = self.append(how, |file, out| {
            let mut made = write_to(read, &cut, how, out, Some(file))?;
            made.head.others = file.head.others.iter().copied().filter(|&(what, _)| what != FOREIGN).collect();
            if !file.foreign.is_empty() {
                made.head.others.push((FOREIGN, write::place(out, &file.held(), &write_foreign(&file.foreign))?));
            }
            Ok((made, read.kinds.clone()))
        })?;
        (self.saved, self.clock) = (source.tag.number(), source.clock);
        renumber(source, &self.index);
        Ok(added)
    }

    /// Adds blocks at the end of the file and a head that names them, which is the newest from then on. Answers how many bytes it
    /// added, and adds none when the head would say what the last one does.
    fn append(&mut self, how: How, make: impl FnOnce(&File, &mut Out) -> Result<(Made, Kinds), Failed>) -> Result<u64, Failed> {
        let finish = |file: &File, to: &mut dyn Write, start: u64| -> Result<(Made, Kinds, Option<Slot>, u64), Failed> {
            let mut out = Out { to, at: start, compression: how.compression };
            let (made, kinds) = make(file, &mut out)?;
            let head = made.head.write();
            let slot = if head == file.head.write() { None } else { Some(out.head(&head, file.slot.generation + 1)?) };
            let added = if slot.is_some() { out.at - start } else { 0 };
            Ok((made, kinds, slot, added))
        };
        let (made, kinds, slot, added, store);
        match (&self.path, &*self.index.store) {
            (Some(path), _) => {
                let mut to = self.alone(path)?;
                let start = to.seek(SeekFrom::End(0))?;
                (made, kinds, slot, added) = finish(self, &mut to, start)?;
                if let Some(slot) = slot {
                    to.sync_data()?;
                    to.seek(SeekFrom::Start(Slot::place(slot.generation)))?;
                    to.write_all(&slot.write())?;
                    to.sync_data()?;
                    // One that swaps whole files asks nobody. What was added is then in a file without a name.
                    if !alone::leads_to(path, &to)? {
                        return Err(Failed::Newer);
                    }
                }
                store = self.index.store.clone();
            }
            (None, Store::Memory(bytes)) => {
                let mut bytes = bytes.clone();
                let start = bytes.len() as u64;
                (made, kinds, slot, added) = finish(self, &mut bytes, start)?;
                if let Some(slot) = slot {
                    let at = Slot::place(slot.generation) as usize;
                    bytes[at..at + 64].copy_from_slice(&slot.write());
                }
                store = Arc::new(Store::Memory(bytes));
            }
            (None, Store::Disk(_)) => return Err(Failed::System("the file has no path to save it at".into())),
        }
        // The numbers of kinds are those of the source that was saved, also where the file has nothing new.
        (self.head, self.kinds, self.index) = (made.head, kinds, Index::new(store, made.chunks));
        if let Some(slot) = slot {
            (self.slot, self.newest, self.fell_back) = (slot, slot, false);
        }
        Ok(added)
    }

    /// The file to write into, which no other program does until it is closed, and none has since this one read it.
    fn alone(&self, path: &Path) -> Result<std::fs::File, Failed> {
        let mut file = alone::to_write(path)?;
        let mut header = [0; index::HEADER];
        let is_read = file.read_exact(&mut header).is_ok();
        if !is_read || index::slots(&header).first() != Some(&self.newest) {
            return Err(Failed::Newer);
        }
        Ok(file)
    }

    /// How many bytes of the file nothing uses, since saves wrote other blocks in their place. A file written whole has none.
    pub fn dead(&self) -> Result<u64, Failed> {
        let used: u64 = self.held().values().map(Place::takes).sum();
        Ok(self.index.store.length()?.saturating_sub(used + self.slot.length + index::HEADER as u64))
    }

    /// The bytes of the file, when it is in memory.
    pub fn bytes(&self) -> Option<&[u8]> {
        match &*self.index.store {
            Store::Memory(bytes) => Some(bytes),
            Store::Disk(_) => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::chunks::Index;
    use super::*;
    use crate::Id;
    use crate::SourceId;
    use crate::chance::Chance;
    use crate::kinds::shape::{Case, Enum, Field, Number, Record, Shape, Type};
    use crate::kinds::{Identity, Reads};
    use crate::kinds::{Kind, Relation};

    /// A source with a little of everything a file can hold.
    fn made(chance: &mut Chance, nodes: usize) -> Source {
        let library = SourceId([9; 16]);
        let mut source = Source::new(SourceId([8; 16]));
        let number = |number| Type::Number(number);
        let shapes = [
            Shape::Record(Record { align: 1, fields: vec![Field::body("", Type::Text)], ..Record::default() }),
            Shape::Enum(Enum {
                identity: Some(Identity::new(library, 2)),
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
            let kind = source.kinds.use_kind(Identity::made(library, word), word);
            source.kinds.describe(kind, 8, reads);
        }
        source.kinds.use_relation(Identity::made(library, "to"), "to");
        source.kinds.use_relation(Identity::new(SourceId([7; 16]), 5), "elsewhere");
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
        let chunks = whole.chunks();
        assert!(chunks.len() > 3);
        let mut taken = 0;
        for turn in 0..400 {
            let at = turn % chunks.len();
            let raw = whole.index.store.read(&chunks[at].place).unwrap();
            let bad = changed(&mut chance, &raw);
            let (file, _) = File::from_bytes([&bytes[..], &bad].concat()).unwrap();
            let mut changed = file.index.chunks.clone();
            changed[at].place = Place { offset: bytes.len() as u64, length: bad.len() as u64, stored: 0, hash: Hash::of(&bad) };
            let index = Index::new(file.index.store.clone(), changed);
            let mut read = stand_ins(&file.head, file.kinds.clone(), &index).unwrap();
            if read.read_chunk(at).is_err() {
                continue;
            }
            taken += 1;
            assert!(read.read_all().is_empty());
            let again = write(&read, How::default()).unwrap();
            let (again, _) = File::from_bytes(again).unwrap();
            let tops = |chunk: &Chunk| chunk.tops.iter().map(|top| top.id).collect::<Vec<_>>();
            let same = again.chunks().iter().find(|chunk| tops(chunk) == tops(&chunks[at]));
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
        let (head, kinds) = (file.head.write(), file.index.store.read(&file.head.kinds).unwrap());
        let page = file.index.store.read(&file.head.pages[0]).unwrap();
        for _ in 0..4_000 {
            let bad = changed(&mut chance, &head);
            if let Ok(head) = Head::read(&bad) {
                assert!(head.write() == bad);
            }
            let _ = index::read_kinds(&changed(&mut chance, &kinds));
            let (bad, mut chunks) = (changed(&mut chance, &page), Vec::new());
            if index::read_page(&bad, &read.kinds, &mut chunks).is_ok() {
                let _ = stand_ins(&file.head, read.kinds.clone(), &Index::new(file.index.store.clone(), chunks));
            }
        }
    }

    #[test]
    fn a_file_that_another_took_the_place_of_meanwhile_is_not_saved_into() {
        let path = std::env::temp_dir().join(format!("supersource-swapped-{}.ss", std::process::id()));
        let source = made(&mut Chance::new(4), 200);
        create(&path, &source, How::default()).unwrap();
        let (mut file, mut read) = File::read(&path).unwrap();
        let root = read.root();
        read.set_payload(root, b"changed").unwrap();
        let theirs = write(&made(&mut Chance::new(5), 100), How::default()).unwrap();
        let swap = || {
            let beside = path.with_extension("theirs");
            std::fs::write(&beside, &theirs).unwrap();
            std::fs::rename(&beside, &path).unwrap();
        };
        let cut = file.cut(&mut read).unwrap();
        let saved = file.append(How::default(), |file, out| {
            swap();
            Ok((write_to(&read, &cut, How::default(), out, Some(file))?, read.kinds.clone()))
        });
        assert_eq!(saved, Err(Failed::Newer));
        assert!(std::fs::read(&path).unwrap() == theirs);

        let (file, _) = File::open(&path).unwrap();
        let copied = file.packed_at(&path, How::default(), swap);
        assert_eq!(copied, Err(Failed::Newer));
        assert!(std::fs::read(&path).unwrap() == theirs);
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_source_as_deep_as_it_has_nodes_is_saved_and_read() {
        let mut source = made(&mut Chance::new(3), 0);
        let mut last = source.root;
        for _ in 0..40_000 {
            last = source.add_last(last, Kind(0), b"one").unwrap();
        }
        let bytes = write(&source, How::default()).unwrap();
        let (file, mut back) = File::from_bytes(bytes).unwrap();
        assert!(back.read_all().is_empty());
        assert_eq!((back.len(), state(&back).unwrap()), (40_001, file.state()));
        back.delete(Id(1)).unwrap();
        assert_eq!(back.len(), 1);
    }
}
