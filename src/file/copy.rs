//! Copies of a file that hold some of its chunks, and giving one the chunks it lacks.

use super::chunks::{AT_ONCE, Index};
use super::index::{self, Chunk, Head, Named};
use super::store::{Place, Store};
use super::write::{Made, Out, file_at, file_bytes, pack, place};
use super::{Failed, File, How, alone, beside};
use crate::Hash;
use crate::bytes::Corrupt;
use crate::source::{Lost, Source};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

/// What a copy holds of a chunk.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Keep {
    /// What the index says of it, so it can be asked for.
    Index,
    /// Its nodes, and of its large payloads their lengths and hashes.
    Nodes,
    Whole,
}

impl File {
    /// Writes another file of the same state, which holds what `keep` says of each chunk. A copy to read a chunk at a time starts
    /// with [`Keep::Index`] of them all.
    pub fn copy(&self, path: impl AsRef<Path>, how: How, keep: &dyn Fn(&Chunk) -> Keep) -> Result<(), Failed> {
        file_at(path.as_ref(), how, |out| self.copy_to(out, how, keep))
    }

    pub fn copy_bytes(&self, how: How, keep: &dyn Fn(&Chunk) -> Keep) -> Result<Vec<u8>, Failed> {
        file_bytes(how, |out| self.copy_to(out, how, keep))
    }

    /// Writes the file whole in its place, without what saves left behind.
    pub fn compact(&mut self, how: How) -> Result<(), Failed> {
        let Some(path) = self.path.clone() else {
            let bytes = self.copy_bytes(how, &|_| Keep::Whole)?;
            return self.moved_to(Store::Memory(bytes));
        };
        self.packed_at(&path, how, || {})?;
        self.moved_to(Store::Disk(std::fs::File::open(&path)?))
    }

    /// Puts a whole copy in the file's place, unless another program put one of its own there before it was made.
    pub(super) fn packed_at(&self, path: &Path, how: How, made: impl FnOnce()) -> Result<(), Failed> {
        let alone = self.alone(path)?;
        file_at(path, how, |out| {
            let head = self.copy_to(out, how, &|_| Keep::Whole)?;
            made();
            if alone::leads_to(path, &alone)? { Ok(head) } else { Err(Failed::Newer) }
        })
    }

    /// Names where everything lies in a new file of the same state.
    fn moved_to(&mut self, store: Store) -> Result<(), Failed> {
        let (file, _) = File::of(store)?;
        // The kinds keep the numbers they have here, which the source this file is saved from has too.
        let chunks = self.index.chunks.iter().zip(&file.index.chunks);
        let chunks = chunks
            .map(|(old, new)| Chunk { place: new.place, payload_chunks: new.payload_chunks.clone(), ..old.clone() })
            .collect();
        self.index = Index::new(file.index.store.clone(), chunks);
        (self.slot, self.newest, self.head, self.fell_back) = (file.slot, file.slot, file.head, false);
        Ok(())
    }

    fn copy_to(&self, out: &mut Out, how: How, keep: &dyn Fn(&Chunk) -> Keep) -> Result<Head, Failed> {
        let mut wanted: Vec<Place> = Vec::new();
        let mut met = HashSet::new();
        for chunk in &self.index.chunks {
            let keep = keep(chunk);
            let nodes = [chunk.place].into_iter().filter(|_| keep >= Keep::Nodes);
            let payload_chunks = chunk.payload_chunks.iter().copied().filter(|_| keep == Keep::Whole);
            wanted.extend(nodes.chain(payload_chunks).filter(|place| place.is_held() && met.insert(place.hash)));
        }
        let mut held: HashMap<Hash, Place> = HashMap::new();
        for some in wanted.chunks(AT_ONCE) {
            let read = beside::each(some, |place| {
                let bytes = self.index.store.read(place)?;
                let packed = pack(&bytes, how.compression);
                Ok::<_, Lost>((bytes, packed))
            });
            for (place, read) in some.iter().zip(read) {
                let (bytes, packed) = read?;
                held.insert(place.hash, out.packed(&bytes, packed.as_deref(), place.hash)?);
            }
        }
        // A file can't say more of its kinds than it knows.
        let described = how.described.min(self.head.described);
        let mut others = Vec::new();
        for &(what, place) in &self.head.others {
            let place = if place.is_held() { out.block(&self.index.store.read(&place)?, place.hash)? } else { place };
            others.push((what, place));
        }
        let chunks = moved(&self.index.chunks, &held);
        let named = Named::by(&chunks, &self.kinds);
        let kinds = out_block(out, &index::write_kinds(&self.kinds, &named, described))?;
        let pages = index::write_pages(&chunks, &named).iter().map(|page| out_block(out, page)).collect::<Result<_, _>>()?;
        Ok(Head { described, kinds, pages, others, ..self.head.clone() })
    }

    /// Every block the index names that this copy does not hold, each once.
    pub fn missing(&self) -> Vec<Place> {
        let mut met = HashSet::new();
        let places =
            self.index.chunks.iter().flat_map(|chunk| [chunk.place].into_iter().chain(chunk.payload_chunks.iter().copied()));
        places.filter(|place| !place.is_held() && met.insert(place.hash)).collect()
    }

    /// The bytes of a block by its hash, to give to a copy that lacks it.
    pub fn block(&self, hash: Hash) -> Result<Vec<u8>, Lost> {
        match self.held().get(&hash) {
            Some(place) => self.index.store.read(place),
            None => Err(Lost::NotHeld),
        }
    }

    /// Adds blocks that this copy lacks. `source` is the one it was opened as, which can read them then.
    pub fn add_blocks(&mut self, source: &mut Source, blocks: &[Vec<u8>], how: How) -> Result<(), Failed> {
        let lacks: HashSet<Hash> = self.missing().iter().map(|place| place.hash).collect();
        let blocks: HashMap<Hash, &Vec<u8>> = blocks.iter().map(|bytes| (Hash::of(bytes), bytes)).collect();
        if blocks.keys().any(|hash| !lacks.contains(hash)) {
            return Err(Corrupt("a block is not one that this copy lacks".into()).into());
        }
        let before = self.index.clone();
        self.append(how, |file, out| {
            let mut held = file.held();
            for (hash, bytes) in blocks {
                held.insert(hash, out.block(bytes, hash)?);
            }
            let chunks = moved(&file.index.chunks, &held);
            let named = Named::by(&chunks, &file.kinds);
            let pages = index::write_pages(&chunks, &named).iter().map(|page| place(out, &held, page)).collect::<Result<_, _>>()?;
            Ok((Made { head: Head { pages, ..file.head.clone() }, chunks }, file.kinds.clone()))
        })?;
        if let Some(index) = source.unread.index.as_mut().filter(|index| Arc::ptr_eq(index, &before)) {
            *index = self.index.clone();
        }
        Ok(())
    }

    /// Takes the state another file of the same source is in, with every block that either holds. The other may be a copy with
    /// the index alone, which is how a copy learns what changed. [`File::source`] answers the source as it is then.
    pub fn take(&mut self, other: &File, how: How) -> Result<(), Failed> {
        if other.head.source != self.head.source {
            return Err(
                crate::Refused(format!("the other file is of {}, and this of {}", other.head.source, self.head.source)).into()
            );
        }
        self.append(how, |file, out| {
            let mut held = file.held();
            for place in other.index.chunks.iter().flat_map(|chunk| [&chunk.place].into_iter().chain(&chunk.payload_chunks)) {
                if place.is_held() && !held.contains_key(&place.hash) {
                    held.insert(place.hash, out.block(&other.index.store.read(place)?, place.hash)?);
                }
            }
            let chunks = moved(&other.index.chunks, &held);
            let mut carry = |from: &Place| -> Result<Place, Failed> {
                if from.is_held() { place(out, &held, &other.index.store.read(from)?) } else { Ok(*from) }
            };
            let kinds = carry(&other.head.kinds)?;
            let others = other.head.others.iter().map(|(what, from)| Ok((*what, carry(from)?))).collect::<Result<_, Failed>>()?;
            let named = Named::by(&chunks, &other.kinds);
            let pages = index::write_pages(&chunks, &named).iter().map(|page| place(out, &held, page)).collect::<Result<_, _>>()?;
            Ok((Made { head: Head { kinds, pages, others, ..other.head.clone() }, chunks }, other.kinds.clone()))
        })?;
        self.foreign = other.foreign.clone();
        // The source that this file was saved from is not what it holds now.
        self.saved = 0;
        Ok(())
    }

    /// The source the file holds, with every chunk to be read.
    pub fn source(&self) -> Result<Source, Failed> {
        let kinds = index::read_kinds(&self.index.store.read(&self.head.kinds)?)?;
        // Its kinds have the numbers of the file, which those of the source it was saved from may not be.
        let named = Named::by(&self.index.chunks, &self.kinds);
        let mut chunks = Vec::with_capacity(self.index.chunks.len());
        for page in index::write_pages(&self.index.chunks, &named) {
            index::read_page(&page, &kinds, &mut chunks)?;
        }
        super::chunks::stand_ins(&self.head, kinds, &Index::new(self.index.store.clone(), chunks))
    }
}

fn out_block(out: &mut Out, bytes: &[u8]) -> Result<Place, Failed> {
    out.block(bytes, Hash::of(bytes))
}

/// The chunks with every block where it lies now, and nowhere when it is not held.
fn moved(chunks: &[Chunk], held: &HashMap<Hash, Place>) -> Vec<Chunk> {
    let place = |place: &Place| held.get(&place.hash).copied().unwrap_or(Place { offset: 0, stored: 0, ..*place });
    let moved = |chunk: &Chunk| Chunk {
        place: place(&chunk.place),
        payload_chunks: chunk.payload_chunks.iter().map(place).collect(),
        ..chunk.clone()
    };
    chunks.iter().map(moved).collect()
}
