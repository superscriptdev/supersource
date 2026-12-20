//! A source in memory.
//!
//! The nodes are one table, a row of 28 bytes each. The values of each kind are a [`column`] of their own, so a
//! node is a place in its kind's column, and a function that works on one kind runs down that column. A node's
//! children are a run of rows, and its references a run of [`Link`]s.
//!
//! People and programs name a node by its [`Id`], which never changes. Its row is this table's own, and moves
//! when the source is put in order.

pub mod column;
mod ids;
mod incoming;
mod large;
mod shared;

use crate::kinds::{Kind, Kinds, Of, Reads, Relation};
use crate::{Id, SourceId};
use column::Column;
use ids::Ids;
pub(crate) use ids::NO_ROW;
pub use incoming::Incoming;
pub(crate) use large::PayloadChunk;
pub use large::{Large, Lost};
use shared::Shared;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// A payload longer than this is kept in chunks.
pub const LARGE: usize = 1 << 16;
/// How long each chunk of a large payload is, but for the last.
pub const CHUNK: usize = 1 << 20;
/// The most bytes a reference carries.
pub const MOST_DATA: usize = u16::MAX as usize;

/// Why an edit was not made. The source is as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Refused {}

macro_rules! refuse {
    ($($say:tt)*) => { return Err(Refused(format!($($say)*))) };
}

/// A reference, as its node holds it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Link {
    /// `Id::NONE` for one that is unbound.
    pub target: Id,
    data: u32,
    pub relation: Relation,
    length: u16,
}

#[derive(Clone, Copy)]
pub(crate) struct Row {
    /// Where its value lies in its kind's column.
    pub slot: u32,
    pub parent: u32,
    child: u32,
    pub children: u32,
    link: u32,
    pub links: u32,
    pub kind: Kind,
    flags: u16,
}

mod flag {
    pub const LIVE: u16 = 1;
    /// The run has no room after it, since it was read from a file.
    pub const CHILDREN_TIGHT: u16 = 2;
    pub const LINKS_TIGHT: u16 = 4;
    /// Its value is the place of a large payload.
    pub const LARGE: u16 = 8;
    /// Its chunk of the file is not read yet, so only its id, kind, name and parent are known.
    pub const APART: u16 = 16;
}

/// A node's payload.
#[derive(Clone, Copy)]
pub enum Payload<'a> {
    Small(&'a [u8]),
    Large(&'a Large),
}

impl Payload<'_> {
    pub fn len(&self) -> u64 {
        match self {
            Payload::Small(bytes) => bytes.len() as u64,
            Payload::Large(large) => large.len(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The whole payload in memory. A large one may lie in a file that can't be read.
    pub fn to_vec(&self) -> Result<Vec<u8>, Lost> {
        match self {
            Payload::Small(bytes) => Ok(bytes.to_vec()),
            Payload::Large(large) => large.read(0, large.len()),
        }
    }

    /// The payload on its own, to keep or to put into another source.
    pub fn own(&self) -> Content {
        match *self {
            Payload::Small(bytes) => Content::Small(bytes.into()),
            Payload::Large(large) => Content::Large(large.clone()),
        }
    }
}

/// Two payloads are the same when their bytes are. Large ones are told apart by the hashes of their chunks.
impl PartialEq for Payload<'_> {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Payload::Small(one), Payload::Small(two)) => one == two,
            (Payload::Large(one), Payload::Large(two)) => one == two,
            _ => false,
        }
    }
}

/// A payload that lies in no source. A large one shares its chunks with the source it came from.
#[derive(Clone, PartialEq)]
pub enum Content {
    Small(Box<[u8]>),
    Large(Large),
}

impl Content {
    pub fn payload(&self) -> Payload<'_> {
        match self {
            Content::Small(bytes) => Payload::Small(bytes),
            Content::Large(large) => Payload::Large(large),
        }
    }
}

impl From<&[u8]> for Content {
    fn from(bytes: &[u8]) -> Self {
        if bytes.len() > LARGE { Content::Large(Large::of(bytes)) } else { Content::Small(bytes.into()) }
    }
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Content::Small(bytes) if bytes.len() <= 64 => f.write_str(&crate::hex(bytes)),
            _ => write!(f, "{} bytes", self.payload().len()),
        }
    }
}

/// One reference of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Reference<'a> {
    pub relation: Relation,
    /// `Id::NONE` for one that is unbound, whose data says what it waits for.
    pub target: Id,
    /// Which part of the target it means, as the relation says.
    pub data: &'a [u8],
}

/// What a source can say of an id.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// The node is here.
    Here,
    /// It lies in a chunk of the file that is not read yet.
    NotRead,
    /// There is no such node. It was deleted, or never was.
    Gone,
}

/// Which ids lie in chunks of a file that are not read yet.
#[derive(Clone, Default)]
pub(crate) struct Unread {
    /// The first id, one past the last, and the chunk, by rising id.
    pub runs: Vec<(u64, u64, u32)>,
    pub chunks: Vec<bool>,
    /// What an unread top is called and what it weighs, by row.
    pub tops: HashMap<u32, (Option<Box<str>>, u64)>,
    /// Where they are read from.
    pub index: Option<std::sync::Arc<crate::file::Index>>,
}

impl Unread {
    pub fn chunk_of(&self, id: Id) -> Option<u32> {
        let after = self.runs.partition_point(|&(start, ..)| start <= id.number());
        let &(_, end, chunk) = self.runs.get(after.checked_sub(1)?)?;
        (id.number() < end && self.chunks[chunk as usize]).then_some(chunk)
    }
}

/// Which source in this program's memory one is. A copy is another, so nothing that was true of one is taken for the other.
pub(crate) struct Tag(u64);

impl Tag {
    fn new() -> Tag {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Tag(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }

    pub fn number(&self) -> u64 {
        self.0
    }
}

impl Clone for Tag {
    fn clone(&self) -> Tag {
        Tag::new()
    }
}

/// How a source was at some time of this run of the program.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Moment {
    source: u64,
    clock: u32,
}

#[derive(Clone)]
pub struct Source {
    pub(crate) tag: Tag,
    pub id: SourceId,
    pub kinds: Kinds,
    pub(crate) root: Id,
    pub(crate) next: u64,
    pub(crate) rows: Shared<Row>,
    pub(crate) ids: Shared<Id>,
    /// When each row, or anything under it, last changed, by the source's own count of changes.
    pub(crate) changed: Shared<u32>,
    pub(crate) clock: u32,
    by_id: Ids,
    unused: Shared<u32>,
    children: Shared<u32>,
    links: Shared<Link>,
    data: Shared<u8>,
    columns: Vec<Column>,
    large: Arc<Vec<Large>>,
    pub(crate) unread: Unread,
}

impl Source {
    /// A source with no node.
    pub fn new(id: SourceId) -> Source {
        Source {
            tag: Tag::new(),
            id,
            kinds: Kinds::default(),
            root: Id::NONE,
            next: 0,
            rows: Shared::new(),
            ids: Shared::new(),
            changed: Shared::new(),
            clock: 0,
            by_id: Ids::default(),
            unused: Shared::new(),
            children: Shared::new(),
            links: Shared::new(),
            data: Shared::new(),
            columns: Vec::new(),
            large: Arc::new(Vec::new()),
            unread: Unread::default(),
        }
    }

    // ---- what is here ----------------------------------------------------------------------------------

    pub fn root(&self) -> Id {
        self.root
    }

    /// How many nodes are here.
    pub fn len(&self) -> usize {
        self.rows.len() - self.unused.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// The id the next node gets.
    pub fn next_id(&self) -> u64 {
        self.next
    }

    /// Gives new nodes ids from `next` on. Who hands out which ids is the caller's, so that two copies of one source that
    /// are edited apart give out different ones.
    pub fn number_from(&mut self, next: u64) -> Result<(), Refused> {
        if next < self.next || next > Id::MOST {
            refuse!("new nodes can't be numbered from {next}, since {} is the next id", self.next);
        }
        self.next = next;
        Ok(())
    }

    #[inline]
    pub fn held(&self, id: Id) -> Held {
        match self.row(id) {
            NO_ROW if id.is_some() && self.unread.chunk_of(id).is_some() => Held::NotRead,
            NO_ROW => Held::Gone,
            row if self.rows[row as usize].flags & flag::APART != 0 => Held::NotRead,
            _ => Held::Here,
        }
    }

    #[inline(always)]
    pub(crate) fn row(&self, id: Id) -> u32 {
        if id.is_none() { NO_ROW } else { self.by_id.row(id.number()) }
    }

    #[inline(always)]
    fn here(&self, id: Id) -> Option<&Row> {
        self.rows.get(self.row(id) as usize)
    }

    /// The node's kind, or `None` when there is no such node here. A node whose chunk is not read yet has one.
    #[inline]
    pub fn kind(&self, id: Id) -> Option<Kind> {
        self.here(id).map(|row| row.kind)
    }

    /// The node it lies in, or none for the root and for a node that is not here.
    #[inline]
    pub fn parent(&self, id: Id) -> Id {
        self.here(id).map_or(Id::NONE, |row| self.id_at(row.parent))
    }

    #[inline]
    pub(crate) fn id_at(&self, row: u32) -> Id {
        self.ids.get(row as usize).copied().unwrap_or(Id::NONE)
    }

    #[inline]
    pub(crate) fn child_rows(&self, row: u32) -> &[u32] {
        let row = &self.rows[row as usize];
        self.children.run(row.child as usize, row.children as usize)
    }

    #[inline]
    pub fn children(&self, id: Id) -> impl ExactSizeIterator<Item = Id> + '_ {
        let row = self.row(id);
        let rows = if row == NO_ROW { &[] } else { self.child_rows(row) };
        rows.iter().map(|&row| self.ids[row as usize])
    }

    #[inline]
    pub(crate) fn link_run(&self, row: u32) -> &[Link] {
        let row = &self.rows[row as usize];
        self.links.run(row.link as usize, row.links as usize)
    }

    #[inline]
    pub(crate) fn data_of(&self, link: &Link) -> &[u8] {
        self.data.run(link.data as usize, link.length as usize)
    }

    #[inline]
    pub fn references(&self, id: Id) -> impl ExactSizeIterator<Item = Reference<'_>> + '_ {
        let row = self.row(id);
        let links = if row == NO_ROW { &[] } else { self.link_run(row) };
        links.iter().map(|link| Reference { relation: link.relation, target: link.target, data: self.data_of(link) })
    }

    /// The node's payload. A node that is not here has an empty one.
    #[inline]
    pub fn payload(&self, id: Id) -> Payload<'_> {
        let row = self.row(id);
        if row == NO_ROW { Payload::Small(&[]) } else { self.payload_at(row) }
    }

    #[inline]
    pub(crate) fn payload_at(&self, row: u32) -> Payload<'_> {
        let row = &self.rows[row as usize];
        if row.flags & (flag::APART | flag::LARGE) == 0 {
            return Payload::Small(self.columns[row.kind.0 as usize].value(row.slot));
        }
        if row.flags & flag::APART != 0 {
            return Payload::Small(&[]);
        }
        Payload::Large(&self.large[self.large_at(row)])
    }

    fn large_at(&self, row: &Row) -> usize {
        let at = self.columns[row.kind.0 as usize].value(row.slot);
        u32::from_le_bytes(at[..4].try_into().unwrap()) as usize
    }

    /// Whether any node has a payload in chunks.
    pub(crate) fn has_large(&self) -> bool {
        !self.large.is_empty()
    }

    #[inline]
    pub(crate) fn is_apart(&self, row: u32) -> bool {
        self.rows[row as usize].flags & flag::APART != 0
    }

    /// What the node is called: the text that its payload ends in, or what the file's index says of a node whose chunk is not read
    /// yet. A node whose payload has no text has no name.
    pub fn name(&self, id: Id) -> Option<&str> {
        let row = self.row(id);
        if row == NO_ROW {
            return None;
        }
        if self.is_apart(row) {
            return self.unread.tops.get(&row)?.0.as_deref();
        }
        match self.payload_at(row) {
            Payload::Small(bytes) => self.kinds.name_in(self.rows[row as usize].kind, bytes),
            Payload::Large(_) => None,
        }
    }

    /// Every node of a kind, in the order of its column.
    pub fn of_kind(&self, kind: Kind) -> impl Iterator<Item = Id> + '_ {
        let rows = self.columns.get(kind.0 as usize).into_iter().flat_map(|column| column.rows.iter());
        rows.filter(|&&row| row != NO_ROW).map(|&row| self.ids[row as usize])
    }

    /// A kind's values as one run of bytes, with how long each is, in the order of [`Source::of_kind`]. There is one while
    /// they are all as long as each other and none was deleted since the source was put in order.
    pub fn column(&self, kind: Kind) -> Option<(usize, &[u8])> {
        self.columns.get(kind.0 as usize)?.all()
    }

    /// The same, to change. Every node of the kind counts as changed.
    pub fn column_mut(&mut self, kind: Kind) -> Option<(usize, &mut [u8])> {
        self.columns.get(kind.0 as usize)?.all()?;
        self.touch_kind(kind);
        self.columns[kind.0 as usize].all_mut()
    }

    /// Says something else of a kind or a relation. Its nodes count as changed, since their bytes read in another way.
    pub fn say(&mut self, of: Of, name: &str, facts: u16, reads: Reads) {
        match of {
            Of::Kind(kind) => {
                self.kinds.rename(kind, name);
                self.kinds.describe(kind, facts, reads);
                self.touch_kind(kind);
            }
            Of::Relation(relation) => {
                self.kinds.rename_relation(relation, name);
                self.kinds.describe_relation(relation, reads);
                self.clock += 1;
            }
        }
    }

    /// Where a node comes among the children of its parent.
    pub fn place_of(&self, id: Id) -> Option<usize> {
        let row = self.row(id);
        let parent = self.here(id)?.parent;
        if parent == NO_ROW { None } else { self.child_rows(parent).iter().position(|&one| one == row) }
    }

    /// A number that rises when the node or anything under it changes, so what was made from it is fresh while the number is
    /// the same. It is for this run of the program.
    pub fn changed(&self, id: Id) -> u32 {
        self.changed.get(self.row(id) as usize).copied().unwrap_or(0)
    }

    /// How the source is now, to ask `since` later.
    pub fn now(&self) -> Moment {
        Moment { source: self.tag.number(), clock: self.clock }
    }

    /// The nodes that changed after a moment, with those they lie in, each after the node it lies in. A node that went is told of by
    /// the one it lay in. It costs what changed, however large the source is. `None` when the moment is of another source or copy, or
    /// the source was opened a part at a time.
    pub fn since(&self, moment: Moment) -> Option<Vec<Id>> {
        if moment.source != self.tag.number() || !self.unread.chunks.is_empty() {
            return None;
        }
        let mut found = Vec::new();
        let mut left = if self.root.is_some() { vec![self.row(self.root)] } else { Vec::new() };
        while let Some(row) = left.pop() {
            if self.changed[row as usize] > moment.clock {
                found.push(self.ids[row as usize]);
                left.extend(self.child_rows(row).iter().rev());
            }
        }
        Some(found)
    }

    /// Which of some nodes a reference here leads to. It looks no further once each is found.
    pub fn led_to(&self, mut wanted: HashSet<Id>) -> HashSet<Id> {
        let mut found = HashSet::new();
        for row in (0..self.rows.len() as u32).filter(|&row| self.ids[row as usize].is_some()) {
            if wanted.is_empty() {
                break;
            }
            found.extend(self.link_run(row).iter().filter_map(|link| wanted.take(&link.target)));
        }
        found
    }

    /// Every node that is here, in no order.
    pub fn ids(&self) -> impl Iterator<Item = Id> + '_ {
        self.ids.iter().copied().filter(|id| id.is_some())
    }

    /// The kinds that a node here has, and the relations that a reference has.
    pub fn used(&self) -> (impl Iterator<Item = Kind> + '_, impl Iterator<Item = Relation> + '_) {
        let mut relations = vec![false; self.kinds.relations().len()];
        for row in (0..self.rows.len() as u32).filter(|&row| self.ids[row as usize].is_some()) {
            self.link_run(row).iter().for_each(|link| relations[link.relation.0 as usize] = true);
        }
        let kinds = (0..self.kinds.kinds().len() as u16).map(Kind).filter(|&kind| self.of_kind(kind).next().is_some());
        (kinds, (0..relations.len() as u16).filter(move |&at| relations[at as usize]).map(Relation))
    }

    /// Whether chunks of the file it came from are not read yet.
    pub fn is_partly_read(&self) -> bool {
        self.unread.chunks.contains(&true)
    }

    /// A node and everything under it, each before its children.
    pub fn walk(&self, from: Id) -> Walk<'_> {
        let row = self.row(from);
        Walk { source: self, left: if row == NO_ROW { Vec::new() } else { vec![row] } }
    }

    /// The source as it is now, as a state that goes on apart from it. The two share their tables, so a state costs next to
    /// nothing whatever the size of the source. Whichever of them is changed after copies the pages its change writes, and
    /// nothing done to one reaches the other. A state is read on any thread while this source is changed on its own.
    ///
    /// A clone is a copy of every table.
    pub fn state(&mut self) -> Source {
        Source {
            tag: Tag::new(),
            id: self.id,
            kinds: self.kinds.clone(),
            root: self.root,
            next: self.next,
            rows: self.rows.share(),
            ids: self.ids.share(),
            changed: self.changed.share(),
            clock: self.clock,
            by_id: self.by_id.share(),
            unused: self.unused.share(),
            children: self.children.share(),
            links: self.links.share(),
            data: self.data.share(),
            columns: self.columns.iter_mut().map(Column::share).collect(),
            large: self.large.clone(),
            unread: self.unread.clone(),
        }
    }

    /// The bytes of memory the tables take, without the payload chunks. What a source shares with its states is counted in
    /// each.
    pub fn memory(&self) -> usize {
        self.rows.memory()
            + self.ids.memory()
            + self.changed.memory()
            + self.unused.memory()
            + self.children.memory()
            + self.links.memory()
            + self.data.memory()
            + self.by_id.memory()
            + self.columns.iter().map(Column::memory).sum::<usize>()
    }

    // ---- edits -------------------------------------------------------------------------------------------

    /// Adds the node every other lies under, to a source that has none.
    pub fn add_root(&mut self, kind: Kind, payload: &[u8]) -> Result<Id, Refused> {
        self.add_as(Id(self.next), Id::NONE, 0, kind, payload)
    }

    /// Adds a node under `parent` before its child at `place`, or last when there are fewer.
    pub fn add(&mut self, parent: Id, place: usize, kind: Kind, payload: &[u8]) -> Result<Id, Refused> {
        self.to_edit(parent)?;
        self.add_as(Id(self.next), parent, place, kind, payload)
    }

    /// Adds a node after the other children of `parent`.
    pub fn add_last(&mut self, parent: Id, kind: Kind, payload: &[u8]) -> Result<Id, Refused> {
        self.add(parent, usize::MAX, kind, payload)
    }

    /// Adds a node with an id of the caller's, which no node here has. A parent of none makes it the root.
    pub fn add_as(&mut self, id: Id, parent: Id, place: usize, kind: Kind, payload: &[u8]) -> Result<Id, Refused> {
        self.add_content(id, parent, place, kind, Payload::Small(payload))
    }

    /// The same, with a payload that may be in chunks.
    pub fn add_content(&mut self, id: Id, parent: Id, place: usize, kind: Kind, payload: Payload) -> Result<Id, Refused> {
        if id.number() > Id::MOST {
            refuse!("the source has given out every id there is");
        }
        if self.held(id) != Held::Gone {
            refuse!("{id} is taken");
        }
        let under = if parent.is_some() { self.to_edit(parent)? } else { NO_ROW };
        if parent.is_none() && self.root.is_some() {
            refuse!("the source has a root, {}", self.root);
        }
        let row = self.put(id, kind, under, payload)?;
        self.next = self.next.max(id.number() + 1);
        if parent.is_some() {
            self.insert_child(under, place, row)?;
        } else {
            self.root = id;
        }
        self.touch(row);
        Ok(id)
    }

    /// Deletes a node and everything under it. References to what is gone stay as they are, and say so when asked.
    pub fn delete(&mut self, id: Id) -> Result<(), Refused> {
        let top = self.to_edit(id)?;
        let under: Vec<u32> = self.rows_under(top);
        if let Some(&row) = under.iter().find(|&&row| self.is_apart(row)) {
            refuse!("{} lies under {id} and is not read yet", self.ids[row as usize]);
        }
        let parent = self.rows[top as usize].parent;
        if parent == NO_ROW {
            self.root = Id::NONE;
            self.clock += 1;
        } else {
            self.take_child(parent, top)?;
            self.touch(parent);
        }
        for row in under {
            self.drop_payload(row);
            self.by_id.set(self.ids[row as usize].number(), NO_ROW);
            self.ids[row as usize] = Id::NONE;
            self.rows[row as usize].flags = 0;
            self.unused.push(row);
        }
        Ok(())
    }

    /// Puts a node under another, before the child at `place` once it is taken out of where it was.
    pub fn move_to(&mut self, id: Id, parent: Id, place: usize) -> Result<(), Refused> {
        let (row, under) = (self.to_edit(id)?, self.to_edit(parent)?);
        let mut above = under;
        while above != NO_ROW {
            if above == row {
                refuse!("{parent} lies inside {id}");
            }
            above = self.rows[above as usize].parent;
        }
        let before = self.rows[row as usize].parent;
        if before == NO_ROW {
            refuse!("{id} is the root");
        }
        self.take_child(before, row)?;
        self.touch(before);
        self.rows[row as usize].parent = under;
        self.insert_child(under, place, row)?;
        self.touch(row);
        Ok(())
    }

    /// Makes a node of another kind. It keeps its id, its payload, its children and its references.
    pub fn retype(&mut self, id: Id, kind: Kind) -> Result<(), Refused> {
        let row = self.to_edit(id)?;
        let (before, slot) = (self.rows[row as usize].kind, self.rows[row as usize].slot);
        let value = self.columns[before.0 as usize].value(slot).to_vec();
        let slot = self.column_of(kind).add(row, &value).map_err(|_| full())?;
        self.columns[before.0 as usize].remove(self.rows[row as usize].slot);
        (self.rows[row as usize].kind, self.rows[row as usize].slot) = (kind, slot);
        self.touch(row);
        Ok(())
    }

    pub fn set_payload(&mut self, id: Id, payload: &[u8]) -> Result<(), Refused> {
        self.set_content(id, Payload::Small(payload))
    }

    /// The same, with a payload that may be in chunks.
    pub fn set_content(&mut self, id: Id, payload: Payload) -> Result<(), Refused> {
        let row = self.to_edit(id)?;
        let Row { kind, slot, flags, .. } = self.rows[row as usize];
        if let Some(large) = in_chunks(payload) {
            if flags & flag::LARGE != 0 {
                let at = self.large_at(&self.rows[row as usize]);
                Arc::make_mut(&mut self.large)[at] = large;
            } else {
                let at = self.keep_large(large);
                self.columns[kind.0 as usize].set(slot, &at).map_err(|_| full())?;
                self.rows[row as usize].flags |= flag::LARGE;
            }
        } else if let Payload::Small(bytes) = payload {
            if flags & flag::LARGE != 0 {
                let at = self.large_at(&self.rows[row as usize]);
                Arc::make_mut(&mut self.large)[at] = Large::default();
                self.rows[row as usize].flags &= !flag::LARGE;
            }
            self.columns[kind.0 as usize].set(slot, bytes).map_err(|_| full())?;
        }
        self.touch(row);
        Ok(())
    }

    /// Puts `bytes` in place of `count` bytes at `at`. In a large payload, one that keeps its length takes the chunks it
    /// touches and leaves the others where they are.
    pub fn splice(&mut self, id: Id, at: u64, count: u64, bytes: &[u8]) -> Result<(), Refused> {
        let row = self.to_edit(id)?;
        let length = self.payload_at(row).len();
        if at.checked_add(count).is_none_or(|end| end > length) {
            refuse!("{count} bytes at {at} reach past the {length} of {id}");
        }
        let whole = match self.payload_at(row) {
            Payload::Small(payload) => {
                let mut whole = payload.to_vec();
                whole.splice(at as usize..(at + count) as usize, bytes.iter().copied());
                whole
            }
            Payload::Large(_) if length - count + bytes.len() as u64 > LARGE as u64 => {
                let large = self.large_at(&self.rows[row as usize]);
                Arc::make_mut(&mut self.large)[large].splice(at, count, bytes).map_err(|lost| Refused(lost.to_string()))?;
                self.touch(row);
                return Ok(());
            }
            Payload::Large(large) => {
                let mut whole = large.read(0, length).map_err(|lost| Refused(lost.to_string()))?;
                whole.splice(at as usize..(at + count) as usize, bytes.iter().copied());
                whole
            }
        };
        self.set_payload(id, &whole)
    }

    /// Adds a reference before the one at `place`, or last when there are fewer. A target of none is unbound, and its data
    /// says what it waits for.
    pub fn connect(&mut self, id: Id, place: usize, relation: Relation, target: Id, data: &[u8]) -> Result<(), Refused> {
        let row = self.to_edit(id)?;
        let link = self.link(relation, target, data)?;
        let Row { link: start, links, flags, .. } = self.rows[row as usize];
        let start = with_room(&mut self.links, start, links, flags & flag::LINKS_TIGHT != 0, link)?;
        let place = place.min(links as usize);
        let run = self.links.run_mut(start as usize, links as usize + 1);
        run[place..].rotate_right(1);
        run[place] = link;
        let row_ = &mut self.rows[row as usize];
        (row_.link, row_.links) = (start, links + 1);
        row_.flags &= !flag::LINKS_TIGHT;
        self.touch(row);
        Ok(())
    }

    pub fn disconnect(&mut self, id: Id, place: usize) -> Result<(), Refused> {
        let row = self.to_edit(id)?;
        let Row { link, links, flags, .. } = self.rows[row as usize];
        if place >= links as usize {
            refuse!("{id} has {links} references and none at {place}");
        }
        let link = own_run(&mut self.links, link, links, flags & flag::LINKS_TIGHT != 0)?;
        self.links.run_mut(link as usize, links as usize)[place..].rotate_left(1);
        (self.rows[row as usize].link, self.rows[row as usize].links) = (link, links - 1);
        self.touch(row);
        Ok(())
    }

    // ---- how it is done ----------------------------------------------------------------------------------

    fn to_edit(&self, id: Id) -> Result<u32, Refused> {
        match self.held(id) {
            Held::Here => Ok(self.row(id)),
            Held::NotRead => refuse!("{id} is not read yet"),
            Held::Gone => refuse!("there is no node {id}"),
        }
    }

    /// Says that a row changed, and everything it lies in with it.
    pub(crate) fn touch(&mut self, mut row: u32) {
        self.clock += 1;
        let clock = self.clock;
        // As two runs, while nothing else holds them, so the loop keeps where they lie.
        if let (Some(changed), Some(rows)) = (self.changed.alone_mut(), self.rows.as_slice()) {
            while row != NO_ROW {
                changed[row as usize] = clock;
                row = rows[row as usize].parent;
            }
            return;
        }
        while row != NO_ROW {
            self.changed[row as usize] = clock;
            row = self.rows[row as usize].parent;
        }
    }

    fn touch_kind(&mut self, kind: Kind) {
        self.clock += 1;
        let clock = self.clock;
        let Some(column) = self.columns.get(kind.0 as usize) else { return };
        // Each row and what it lies in, up to one that this change reached already.
        if let (Some(changed), Some(rows)) = (self.changed.alone_mut(), self.rows.as_slice()) {
            for piece in column.rows.pieces() {
                for &(mut row) in piece {
                    while row != NO_ROW && changed[row as usize] != clock {
                        changed[row as usize] = clock;
                        row = rows[row as usize].parent;
                    }
                }
            }
            return;
        }
        for &(mut row) in column.rows.iter() {
            while row != NO_ROW && self.changed[row as usize] != clock {
                self.changed[row as usize] = clock;
                row = self.rows[row as usize].parent;
            }
        }
    }

    fn column_of(&mut self, kind: Kind) -> &mut Column {
        let at = kind.0 as usize;
        assert!(at < self.kinds.kinds().len(), "the source has no kind {at}");
        if at >= self.columns.len() {
            self.columns.resize_with(at + 1, Column::default);
        }
        &mut self.columns[at]
    }

    fn keep_large(&mut self, large: Large) -> [u8; 4] {
        Arc::make_mut(&mut self.large).push(large);
        (self.large.len() as u32 - 1).to_le_bytes()
    }

    fn drop_payload(&mut self, row: u32) {
        let Row { kind, slot, flags, .. } = self.rows[row as usize];
        if flags & flag::LARGE != 0 {
            let at = self.large_at(&self.rows[row as usize]);
            Arc::make_mut(&mut self.large)[at] = Large::default();
        }
        self.columns[kind.0 as usize].remove(slot);
    }

    /// A row for a node with no children and no references yet.
    fn put(&mut self, id: Id, kind: Kind, parent: u32, payload: Payload) -> Result<u32, Refused> {
        let row = self.new_row(id, kind, parent)?;
        let (place, flags);
        let value = match payload {
            Payload::Small(bytes) if bytes.len() <= LARGE => {
                flags = flag::LIVE;
                bytes
            }
            _ => {
                flags = flag::LIVE | flag::LARGE;
                place = self.keep_large(in_chunks(payload).unwrap());
                &place
            }
        };
        let slot = self.column_of(kind).add(row, value).map_err(|_| full())?;
        (self.rows[row as usize].slot, self.rows[row as usize].flags) = (slot, flags);
        Ok(row)
    }

    fn new_row(&mut self, id: Id, kind: Kind, parent: u32) -> Result<u32, Refused> {
        let new = Row { slot: 0, parent, child: 0, children: 0, link: 0, links: 0, kind, flags: flag::LIVE };
        let row = match self.unused.pop() {
            Some(row) => {
                (self.rows[row as usize], self.ids[row as usize], self.changed[row as usize]) = (new, id, 0);
                row
            }
            None => {
                if self.rows.len() >= NO_ROW as usize {
                    refuse!("a program holds {NO_ROW} nodes of a source at most");
                }
                self.rows.push(new);
                self.ids.push(id);
                self.changed.push(0);
                self.rows.len() as u32 - 1
            }
        };
        self.by_id.set(id.number(), row);
        Ok(row)
    }

    fn insert_child(&mut self, under: u32, place: usize, row: u32) -> Result<(), Refused> {
        let Row { child, children, flags, .. } = self.rows[under as usize];
        let start = with_room(&mut self.children, child, children, flags & flag::CHILDREN_TIGHT != 0, row)?;
        let place = place.min(children as usize);
        let run = self.children.run_mut(start as usize, children as usize + 1);
        run[place..].rotate_right(1);
        run[place] = row;
        let parent = &mut self.rows[under as usize];
        (parent.child, parent.children) = (start, children + 1);
        parent.flags &= !flag::CHILDREN_TIGHT;
        Ok(())
    }

    fn take_child(&mut self, parent: u32, row: u32) -> Result<(), Refused> {
        let Row { child, children, flags, .. } = self.rows[parent as usize];
        let child = own_run(&mut self.children, child, children, flags & flag::CHILDREN_TIGHT != 0)?;
        let run = self.children.run_mut(child as usize, children as usize);
        let at = run.iter().position(|&one| one == row).expect("a node lies among its parent's children");
        run[at..].rotate_left(1);
        (self.rows[parent as usize].child, self.rows[parent as usize].children) = (child, children - 1);
        Ok(())
    }

    fn link(&mut self, relation: Relation, target: Id, data: &[u8]) -> Result<Link, Refused> {
        assert!((relation.0 as usize) < self.kinds.relations().len(), "the source has no relation {}", relation.0);
        if data.len() > MOST_DATA {
            refuse!("a reference carries {MOST_DATA} bytes at most, and this one {}", data.len());
        }
        if self.data.len() + data.len() > u32::MAX as usize {
            refuse!("the references of a source carry 4 GiB at most");
        }
        let at = self.data.len() as u32;
        self.data.extend_from_slice(data);
        Ok(Link { target, data: at, relation, length: data.len() as u16 })
    }

    /// A row and those under it, each before its children.
    pub(crate) fn rows_under(&self, top: u32) -> Vec<u32> {
        let (mut rows, mut left) = (Vec::new(), vec![top]);
        while let Some(row) = left.pop() {
            rows.push(row);
            left.extend(self.child_rows(row).iter().rev());
        }
        rows
    }

    // ---- for a file's reader -------------------------------------------------------------------------------

    pub(crate) fn expect(&mut self, nodes: usize, links: usize) {
        self.rows.reserve(nodes);
        self.ids.reserve(nodes);
        self.changed.reserve(nodes);
        self.children.reserve(nodes);
        self.links.reserve(links);
    }

    /// A row for a node whose chunk is not read yet.
    pub(crate) fn stand_in(&mut self, id: Id, kind: Kind, parent: u32, name: Option<&str>, weight: u64) -> Result<u32, Refused> {
        let row = self.new_row(id, kind, parent)?;
        self.rows[row as usize].flags |= flag::APART;
        self.unread.tops.insert(row, (name.map(Into::into), weight));
        Ok(row)
    }

    /// A row for a node that was just read, which is its stand-in's when it has one. Its value is given after.
    pub(crate) fn arrived(&mut self, id: Id, kind: Kind, parent: u32) -> Result<u32, Refused> {
        let row = self.row(id);
        if row == NO_ROW {
            return self.new_row(id, kind, parent);
        }
        self.unread.tops.remove(&row);
        self.rows[row as usize].flags &= !flag::APART;
        Ok(row)
    }

    /// Puts the children of a node in another order. `order` has each of them once.
    pub(crate) fn order_children(&mut self, id: Id, order: &[Id]) -> Result<(), Refused> {
        let order: Vec<u32> = order.iter().map(|&child| self.row(child)).collect();
        let row = self.row(id);
        let Row { child, children, flags, .. } = self.rows[row as usize];
        let child = own_run(&mut self.children, child, children, flags & flag::CHILDREN_TIGHT != 0)?;
        self.children.run_mut(child as usize, children as usize).copy_from_slice(&order);
        self.rows[row as usize].child = child;
        self.touch(row);
        Ok(())
    }

    pub(crate) fn set_children(&mut self, row: u32, children: &[u32]) -> Result<(), Refused> {
        let at = self.add_children(children)?;
        self.give_children(row, at, children.len() as u32);
        Ok(())
    }

    /// Adds the children of several rows, one after another. Each row then gets its own with `give_children`.
    pub(crate) fn add_children(&mut self, children: &[u32]) -> Result<u32, Refused> {
        if self.children.len() + children.len() > u32::MAX as usize {
            refuse!("the children of a source's nodes take more room than there is");
        }
        let at = self.children.len() as u32;
        self.children.extend_from_slice(children);
        Ok(at)
    }

    pub(crate) fn give_children(&mut self, row: u32, at: u32, count: u32) {
        let row = &mut self.rows[row as usize];
        (row.child, row.children) = (at, count);
        row.flags |= flag::CHILDREN_TIGHT;
    }

    pub(crate) fn start_links(&mut self, row: u32, links: u32) -> Result<(), Refused> {
        if self.links.len() + links as usize > u32::MAX as usize {
            refuse!("the references of a source take more room than there is");
        }
        let at = self.links.len() as u32;
        let row = &mut self.rows[row as usize];
        (row.link, row.links) = (at, links);
        row.flags |= flag::LINKS_TIGHT;
        Ok(())
    }

    pub(crate) fn push_link(&mut self, relation: Relation, target: Id, data: &[u8]) -> Result<(), Refused> {
        let link = self.link(relation, target, data)?;
        self.links.push(link);
        Ok(())
    }

    /// Gives rows of one kind their values, which lie one after another.
    pub(crate) fn set_values(&mut self, kind: Kind, rows: &[u32], size: usize, values: &[u8]) -> Result<(), Refused> {
        let first = self.column_of(kind).add_all(rows.iter().copied(), size, values).map_err(|_| full())?;
        rows.iter().zip(first..).for_each(|(&row, slot)| self.rows[row as usize].slot = slot);
        Ok(())
    }

    pub(crate) fn set_value(&mut self, kind: Kind, row: u32, value: &[u8]) -> Result<(), Refused> {
        let slot = self.column_of(kind).add(row, value).map_err(|_| full())?;
        self.rows[row as usize].slot = slot;
        Ok(())
    }

    pub(crate) fn set_large(&mut self, kind: Kind, row: u32, large: Large) -> Result<(), Refused> {
        let at = self.keep_large(large);
        self.set_value(kind, row, &at)?;
        self.rows[row as usize].flags |= flag::LARGE;
        Ok(())
    }

    /// Every id and its row, the lowest id first.
    pub(crate) fn rows_by_id(&self) -> impl Iterator<Item = (u64, u32)> + '_ {
        self.by_id.in_order()
    }

    /// Puts the tables in the order of the source, without the room that edits left. The values of a kind are then one run,
    /// in the order its nodes come in the source. No id changes.
    pub fn tidy(&mut self) -> Result<(), Refused> {
        if self.is_partly_read() {
            refuse!("chunks of the source are not read yet");
        }
        let mut new = Source::new(self.id);
        std::mem::swap(&mut new.tag, &mut self.tag);
        (new.kinds, new.root, new.next, new.clock) = (std::mem::take(&mut self.kinds), self.root, self.next, self.clock);
        let order = if self.root.is_none() { Vec::new() } else { self.rows_under(self.row(self.root)) };
        new.expect(order.len(), order.iter().map(|&row| self.rows[row as usize].links as usize).sum());
        let mut place = vec![NO_ROW; self.rows.len()];
        order.iter().zip(0..).for_each(|(&row, at)| place[row as usize] = at);
        let mut under = Vec::new();
        for &row in &order {
            let old = self.rows[row as usize];
            let parent = if old.parent == NO_ROW { NO_ROW } else { place[old.parent as usize] };
            let at = new.new_row(self.ids[row as usize], old.kind, parent)?;
            new.changed[at as usize] = self.changed[row as usize];
            under.clear();
            under.extend(self.child_rows(row).iter().map(|&child| place[child as usize]));
            new.set_children(at, &under)?;
            new.start_links(at, old.links)?;
            for link in self.link_run(row) {
                new.push_link(link.relation, link.target, self.data_of(link))?;
            }
            match self.payload_at(row) {
                Payload::Small(bytes) => new.set_value(old.kind, at, bytes)?,
                Payload::Large(large) => new.set_large(old.kind, at, large.clone())?,
            }
        }
        *self = new;
        Ok(())
    }
}

/// A payload as chunks, when it is long enough to lie in them.
fn in_chunks(payload: Payload) -> Option<Large> {
    match payload {
        Payload::Small(bytes) if bytes.len() > LARGE => Some(Large::of(bytes)),
        Payload::Small(_) => None,
        Payload::Large(large) => Some(large.clone()),
    }
}

fn full() -> Refused {
    Refused("the values of one kind take 32 GiB at most".into())
}

/// Makes sure a run has room for one more at its end, and that no state shares it, and answers where it starts now. A run
/// that grew holds as many as the power of two it lies under, so its count says what room it has.
fn with_room<T: Copy>(all: &mut Shared<T>, start: u32, count: u32, tight: bool, blank: T) -> Result<u32, Refused> {
    if count > 0 && !tight && !count.is_power_of_two() && all.owns(start as usize) {
        return Ok(start);
    }
    moved(all, start, count, (count + 1).next_power_of_two(), blank)
}

/// Makes sure that no state shares a run, so it can be written in place, and answers where it starts now. A run that a state
/// shares is copied to the end with the room it had.
fn own_run<T: Copy>(all: &mut Shared<T>, start: u32, count: u32, tight: bool) -> Result<u32, Refused> {
    if count == 0 || all.owns(start as usize) {
        return Ok(start);
    }
    let blank = all[start as usize];
    moved(all, start, count, if tight { count } else { count.next_power_of_two() }, blank)
}

/// A copy of a run at the end, with room for `room`.
fn moved<T: Copy>(all: &mut Shared<T>, start: u32, count: u32, room: u32, blank: T) -> Result<u32, Refused> {
    let at = all.len();
    if at + room as usize > u32::MAX as usize {
        refuse!("a source's lists take more room than there is");
    }
    all.extend_from_within(start as usize, count as usize);
    all.resize(at + room as usize, blank);
    Ok(at as u32)
}

pub struct Walk<'a> {
    source: &'a Source,
    left: Vec<u32>,
}

impl Iterator for Walk<'_> {
    type Item = Id;

    fn next(&mut self) -> Option<Id> {
        let row = self.left.pop()?;
        self.left.extend(self.source.child_rows(row).iter().rev());
        Some(self.source.ids[row as usize])
    }
}
