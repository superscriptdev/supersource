//! Reading a source a part at a time. An opened source knows every part of its file and has read none, and each is read when
//! somebody asks for it.

use super::index::{Head, Part};
use super::store::{Place, Store};
use super::{Failed, beside, block};
use crate::kinds::Kinds;
use crate::source::{Held, Lost, NO_ROW, Piece, Source, Unread};
use crate::{Hash, Id};
use std::collections::HashMap;
use std::sync::Arc;

/// Every part of one state of a file, and where its blocks lie. Bytes in a file never change, so this stays right for a source
/// that was opened before a save.
pub(crate) struct Index {
    pub store: Arc<Store>,
    pub parts: Vec<Part>,
    /// Where each piece of a large payload lies.
    pub pieces: HashMap<Hash, Place>,
}

/// How many blocks are held in memory while they are read or written side by side.
pub(super) const AT_ONCE: usize = 2048;

impl Index {
    pub fn new(store: Arc<Store>, parts: Vec<Part>) -> Arc<Index> {
        let pieces = parts.iter().flat_map(|part| &part.pieces).map(|piece| (piece.hash, *piece)).collect();
        Arc::new(Index { store, parts, pieces })
    }

    fn put(&self, source: &mut Source, at: usize, nodes: &block::Nodes) -> Result<(), Lost> {
        let part = &self.parts[at];
        if nodes.parent != part.parent || nodes.ids.len() as u64 != part.nodes || nodes.ids[0] != part.tops[0].id {
            return Err(Lost::Damaged(format!("part {at} holds others than the index says")));
        }
        let piece = |hash: Hash, length: u64| {
            let place = self.pieces.get(&hash).filter(|place| place.length == length)?;
            Some(Piece::in_file(self.store.clone(), *place))
        };
        nodes.put(source, &part.runs, &piece).map_err(|why| Lost::Damaged(why.0))?;
        source.unread.parts[at] = false;
        Ok(())
    }
}

/// What a source reads of its file. Its parts are the ones of [`super::File::parts`] as they were when it was opened or last saved.
impl Source {
    /// The part that holds a node which is not read yet.
    pub fn part_of(&self, id: Id) -> Option<usize> {
        self.unread.part_of(id).map(|part| part as usize)
    }

    /// The parts that are not read yet.
    pub fn unread_parts(&self) -> impl Iterator<Item = usize> + '_ {
        self.unread.parts.iter().enumerate().filter(|&(_, &unread)| unread).map(|(at, _)| at)
    }

    /// Reads one part. One that is read already is left as it is.
    pub fn read_part(&mut self, part: usize) -> Result<(), Lost> {
        let Some(index) = self.unread.index.clone().filter(|_| self.unread.parts.get(part) == Some(&true)) else {
            return Ok(());
        };
        let bytes = index.store.read(&index.parts[part].place)?;
        index.put(self, part, &block::Nodes::read(&bytes).map_err(|why| Lost::Damaged(why.0))?)
    }

    /// Reads the part a node lies in, so its payload, its children and its references are here. Answers whether there is such
    /// a node.
    pub fn read_node(&mut self, id: Id) -> Result<bool, Lost> {
        if let Some(part) = self.part_of(id) {
            self.read_part(part)?;
        }
        Ok(self.held(id) == Held::Here)
    }

    /// Reads the parts that a node and what is under it lie in, as many levels down as are asked for, or all.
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

    /// Reads every part that is not read yet, and answers those it could not read. What is in them stays unread.
    pub fn read_all(&mut self) -> Vec<(usize, Lost)> {
        let Some(index) = self.unread.index.clone() else { return Vec::new() };
        if self.unread.parts.iter().all(|&unread| unread) {
            self.expect(index.parts.iter().map(|part| part.nodes as usize).sum(), 0);
        }
        let left: Vec<usize> = self.unread_parts().collect();
        let mut lost = Vec::new();
        for some in left.chunks(AT_ONCE) {
            let bytes = beside::each(some, |&part| index.store.read(&index.parts[part].place));
            let nodes = beside::each(&bytes, |bytes| match bytes {
                Ok(bytes) => block::Nodes::read(bytes).map_err(|why| Lost::Damaged(why.0)),
                Err(lost) => Err(lost.clone()),
            });
            for (&part, nodes) in some.iter().zip(nodes) {
                if let Err(why) = nodes.and_then(|nodes| index.put(self, part, &nodes)) {
                    lost.push((part, why));
                }
            }
        }
        lost
    }
}

/// A source that has each part of a file as one that is not read yet.
pub(super) fn stand_ins(head: &Head, kinds: Kinds, index: &Arc<Index>) -> Result<Source, Failed> {
    let damaged = |why: String| Failed::Lost(Lost::Damaged(why));
    let mut source = Source::new(head.source);
    (source.kinds, source.next) = (kinds, head.next);
    // The children of each open node, as its blocks come.
    let mut under: HashMap<u32, Vec<u32>> = HashMap::new();
    for (at, part) in index.parts.iter().enumerate() {
        let parent = source.row(part.parent);
        let right =
            if at == 0 { part.parent.is_none() && part.tops.len() == 1 && part.tops[0].id == head.root } else { parent != NO_ROW };
        if !right {
            return Err(damaged(format!("part {at} lies under {}, which no part before it holds", part.parent)));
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
    if index.parts.is_empty() != head.root.is_none() {
        return Err(damaged(format!("the root is {} and no part holds it", head.root)));
    }
    for (parent, children) in under {
        source.set_children(parent, &children)?;
    }
    source.root = head.root;
    let runs = runs_of(&index.parts);
    if let Some(two) = runs.windows(2).find(|two| two[0].1 > two[1].0) {
        return Err(damaged(format!("parts {} and {} both say they hold n{}", two[0].2, two[1].2, two[1].0)));
    }
    let tops = std::mem::take(&mut source.unread.tops);
    source.unread = Unread { runs, parts: vec![true; index.parts.len()], tops, index: Some(index.clone()) };
    Ok(source)
}

/// The runs of ids of every part, by rising id.
fn runs_of(parts: &[Part]) -> Vec<(u64, u64, u32)> {
    let of_part =
        |(at, part): (usize, &Part)| part.runs.iter().map(move |&(start, end)| (start, end, at as u32)).collect::<Vec<_>>();
    let mut runs: Vec<_> = parts.iter().enumerate().flat_map(of_part).collect();
    runs.sort_unstable();
    runs
}

/// Says where the parts that a source has not read are after a save. A part is in one block before and after, since one that is
/// not read can't change.
pub(super) fn renumber(source: &mut Source, index: &Arc<Index>) {
    if !source.is_partly_read() {
        source.unread = Unread::default();
        return;
    }
    let parts = index.parts.iter().map(|part| source.is_apart(source.row(part.tops[0].id))).collect();
    let tops = std::mem::take(&mut source.unread.tops);
    source.unread = Unread { runs: runs_of(&index.parts), parts, tops, index: Some(index.clone()) };
}
