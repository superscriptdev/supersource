//! Reading a source a chunk at a time. An opened source knows every chunk of its file and has read none, and each is read when
//! somebody asks for it.

use super::index::{Chunk, Head};
use super::store::{Place, Store};
use super::{Failed, beside, block};
use crate::kinds::Kinds;
use crate::source::{Held, Lost, NO_ROW, PayloadChunk, Source, Unread};
use crate::{Hash, Id};
use std::collections::HashMap;
use std::sync::Arc;

/// Every chunk of one state of a file, and where its blocks lie. Bytes in a file never change, so this stays right for a source
/// that was opened before a save.
pub(crate) struct Index {
    pub store: Arc<Store>,
    pub chunks: Vec<Chunk>,
    /// Where each chunk of a large payload lies.
    pub payload_chunks: HashMap<Hash, Place>,
}

/// How many blocks are held in memory while they are read or written side by side.
pub(super) const AT_ONCE: usize = 2048;

impl Index {
    pub fn new(store: Arc<Store>, chunks: Vec<Chunk>) -> Arc<Index> {
        let payload_chunks = chunks
            .iter()
            .flat_map(|chunk| &chunk.payload_chunks)
            .map(|payload_chunk| (payload_chunk.hash, *payload_chunk))
            .collect();
        Arc::new(Index { store, chunks, payload_chunks })
    }

    fn put(&self, source: &mut Source, at: usize, nodes: &block::Nodes) -> Result<(), Lost> {
        let chunk = &self.chunks[at];
        if nodes.parent != chunk.parent || nodes.ids.len() as u64 != chunk.nodes || nodes.ids[0] != chunk.tops[0].id {
            return Err(Lost::Damaged(format!("chunk {at} holds others than the index says")));
        }
        let payload_chunk = |hash: Hash, length: u64| {
            let place = self.payload_chunks.get(&hash).filter(|place| place.length == length)?;
            Some(PayloadChunk::in_file(self.store.clone(), *place))
        };
        nodes.put(source, &chunk.runs, &payload_chunk).map_err(|why| Lost::Damaged(why.0))?;
        source.unread.chunks[at] = false;
        Ok(())
    }
}

/// What a source reads of its file. Its chunks are the ones of [`super::File::chunks`] as they were when it was opened or last saved.
impl Source {
    /// The chunk that holds a node which is not read yet.
    pub fn chunk_of(&self, id: Id) -> Option<usize> {
        self.unread.chunk_of(id).map(|chunk| chunk as usize)
    }

    /// The chunks that are not read yet.
    pub fn unread_parts(&self) -> impl Iterator<Item = usize> + '_ {
        self.unread.chunks.iter().enumerate().filter(|&(_, &unread)| unread).map(|(at, _)| at)
    }

    /// Reads one chunk. One that is read already is left as it is.
    pub fn read_chunk(&mut self, chunk: usize) -> Result<(), Lost> {
        let Some(index) = self.unread.index.clone().filter(|_| self.unread.chunks.get(chunk) == Some(&true)) else {
            return Ok(());
        };
        let bytes = index.store.read(&index.chunks[chunk].place)?;
        index.put(self, chunk, &block::Nodes::read(&bytes).map_err(|why| Lost::Damaged(why.0))?)
    }

    /// Reads the chunk a node lies in, so its payload, its children and its references are here. Answers whether there is such
    /// a node.
    pub fn read_node(&mut self, id: Id) -> Result<bool, Lost> {
        if let Some(chunk) = self.chunk_of(id) {
            self.read_chunk(chunk)?;
        }
        Ok(self.held(id) == Held::Here)
    }

    /// Reads the chunks that a node and what is under it lie in, as many levels down as are asked for, or all.
    pub fn read_tree(&mut self, top: Id, levels: Option<usize>) -> Result<(), Lost> {
        let mut level = vec![top];
        for at in 0.. {
            for &id in &level {
                self.read_node(id)?;
            }
            if levels == Some(at) || level.is_empty() {
                break;
            }
            level = level.iter().flat_map(|&id| self.children(id)).collect();
        }
        Ok(())
    }

    /// Reads every chunk that is not read yet, and answers those it could not read. What is in them stays unread.
    pub fn read_all(&mut self) -> Vec<(usize, Lost)> {
        let Some(index) = self.unread.index.clone() else { return Vec::new() };
        if self.unread.chunks.iter().all(|&unread| unread) {
            self.expect(index.chunks.iter().map(|chunk| chunk.nodes as usize).sum(), 0);
        }
        let left: Vec<usize> = self.unread_parts().collect();
        let mut lost = Vec::new();
        for some in left.chunks(AT_ONCE) {
            let bytes = beside::each(some, |&chunk| index.store.read(&index.chunks[chunk].place));
            let nodes = beside::each(&bytes, |bytes| match bytes {
                Ok(bytes) => block::Nodes::read(bytes).map_err(|why| Lost::Damaged(why.0)),
                Err(lost) => Err(lost.clone()),
            });
            for (&chunk, nodes) in some.iter().zip(nodes) {
                if let Err(why) = nodes.and_then(|nodes| index.put(self, chunk, &nodes)) {
                    lost.push((chunk, why));
                }
            }
        }
        lost
    }
}

/// A source that has each chunk of a file as one that is not read yet.
pub(super) fn stand_ins(head: &Head, kinds: Kinds, index: &Arc<Index>) -> Result<Source, Failed> {
    let damaged = |why: String| Failed::Lost(Lost::Damaged(why));
    let mut source = Source::new(head.source);
    (source.kinds, source.next) = (kinds, head.next);
    // The children of each open node, as its blocks come.
    let mut under: HashMap<u32, Vec<u32>> = HashMap::new();
    for (at, chunk) in index.chunks.iter().enumerate() {
        let parent = source.row(chunk.parent);
        let right = if at == 0 {
            chunk.parent.is_none() && chunk.tops.len() == 1 && chunk.tops[0].id == head.root
        } else {
            parent != NO_ROW
        };
        if !right {
            return Err(damaged(format!("chunk {at} lies under {}, which no chunk before it holds", chunk.parent)));
        }
        for top in &chunk.tops {
            if source.held(top.id) != Held::Gone || top.id.number() >= head.next {
                return Err(damaged(format!("the index has {} twice, or past the next id", top.id)));
            }
            let row = source.stand_in(top.id, top.kind, parent, top.name.as_deref(), top.weight)?;
            if parent != NO_ROW {
                under.entry(parent).or_default().push(row);
            }
        }
    }
    if index.chunks.is_empty() != head.root.is_none() {
        return Err(damaged(format!("the root is {} and no chunk holds it", head.root)));
    }
    for (parent, children) in under {
        source.set_children(parent, &children)?;
    }
    source.root = head.root;
    let runs = runs_of(&index.chunks);
    if let Some(two) = runs.windows(2).find(|two| two[0].1 > two[1].0) {
        return Err(damaged(format!("chunks {} and {} both say they hold n{}", two[0].2, two[1].2, two[1].0)));
    }
    let tops = std::mem::take(&mut source.unread.tops);
    source.unread = Unread { runs, chunks: vec![true; index.chunks.len()], tops, index: Some(index.clone()) };
    Ok(source)
}

/// The runs of ids of every chunk, by rising id.
fn runs_of(chunks: &[Chunk]) -> Vec<(u64, u64, u32)> {
    let of_chunk =
        |(at, chunk): (usize, &Chunk)| chunk.runs.iter().map(move |&(start, end)| (start, end, at as u32)).collect::<Vec<_>>();
    let mut runs: Vec<_> = chunks.iter().enumerate().flat_map(of_chunk).collect();
    runs.sort_unstable();
    runs
}

/// Says where the chunks that a source has not read are after a save. A chunk is in one block before and after, since one that is
/// not read can't change.
pub(super) fn renumber(source: &mut Source, index: &Arc<Index>) {
    if !source.is_partly_read() {
        source.unread = Unread::default();
        return;
    }
    let chunks = index.chunks.iter().map(|chunk| source.is_apart(source.row(chunk.tops[0].id))).collect();
    let tops = std::mem::take(&mut source.unread.tops);
    source.unread = Unread { runs: runs_of(&index.chunks), chunks, tops, index: Some(index.clone()) };
}
