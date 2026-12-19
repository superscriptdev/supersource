//! Writing a source as blocks. A block that the file has already is named where it lies, so a save writes what changed.

use super::cut::{self, Cut};
use super::index::{self, Head, Named, Part, Slot, Top};
use super::parts::AT_ONCE;
use super::store::{self, Place};
use super::{Failed, File, How, beside, block};
use crate::bytes::Writer;
use crate::bytes::deflate::deflate;
use crate::source::{Lost, NO_ROW, Payload, Piece, Refused, Source};
use crate::{Hash, Id};
use std::collections::{BTreeSet, HashMap};
use std::io::{Seek, SeekFrom, Write};
use std::path::Path;

/// Bytes on their way to a file, and where the next ones will lie.
pub(super) struct Out<'a> {
    pub to: &'a mut dyn Write,
    pub at: u64,
    pub compression: u8,
}

impl Out<'_> {
    pub fn raw(&mut self, bytes: &[u8]) -> Result<u64, Failed> {
        self.to.write_all(bytes)?;
        self.at += bytes.len() as u64;
        Ok(self.at - bytes.len() as u64)
    }

    pub fn block(&mut self, bytes: &[u8], hash: Hash) -> Result<Place, Failed> {
        self.packed(bytes, pack(bytes, self.compression).as_deref(), hash)
    }

    pub fn packed(&mut self, bytes: &[u8], packed: Option<&[u8]>, hash: Hash) -> Result<Place, Failed> {
        let length = bytes.len() as u64;
        if length > store::LONGEST {
            return Err(Refused("one block would be longer than a gigabyte".into()).into());
        }
        let stored = packed.map_or(0, |packed| packed.len() as u64);
        Ok(Place { offset: self.raw(packed.unwrap_or(bytes))?, length, stored, hash })
    }

    /// Writes a head, and answers the slot that names it.
    pub fn head(&mut self, head: &[u8], generation: u64) -> Result<Slot, Failed> {
        Ok(Slot { generation, offset: self.raw(head)?, length: head.len() as u64, hash: Hash::of(head) })
    }
}

/// The bytes compressed, when that makes them fewer.
pub(super) fn pack(bytes: &[u8], level: u8) -> Option<Vec<u8>> {
    (level > 0 && bytes.len() > 64).then(|| deflate(bytes, level)).filter(|packed| packed.len() < bytes.len())
}

/// What a new head names.
pub(super) struct Made {
    pub head: Head,
    pub parts: Vec<Part>,
}

impl File {
    /// A part is as it was when it has the same tops in the same place and nothing in them changed.
    fn same<'a>(&self, by_lead: &HashMap<Id, &'a Part>, source: &Source, group: &cut::Group) -> Option<&'a Part> {
        if self.saved != source.tag.number() {
            return None;
        }
        let part = *by_lead.get(&source.ids[group.tops[0] as usize])?;
        let same = (part.place.is_held() || source.is_apart(group.tops[0]))
            && part.parent == source.id_at(group.parent)
            && part.tops.iter().map(|top| top.id).eq(group.tops.iter().map(|&row| source.ids[row as usize]))
            && group.tops.iter().all(|&row| source.changed[row as usize] <= self.clock);
        same.then_some(part)
    }

    fn by_lead(&self) -> HashMap<Id, &Part> {
        self.index.parts.iter().map(|part| (part.tops[0].id, part)).collect()
    }

    /// Cuts a source, and reads the parts of it that are not as they were in the file. One that is not read and stays as it was
    /// is left alone.
    pub(super) fn cut(&self, source: &mut Source) -> Result<Cut, Failed> {
        loop {
            let cut = cut::cut(source);
            if !source.is_partly_read() {
                return Ok(cut);
            }
            let by_lead = self.by_lead();
            let moved = cut.groups.iter().filter(|group| self.same(&by_lead, source, group).is_none());
            let apart = moved.flat_map(|group| &group.tops).filter(|&&row| source.is_apart(row));
            let parts: BTreeSet<usize> = apart.filter_map(|&row| source.part_of(source.ids[row as usize])).collect();
            if parts.is_empty() {
                return Ok(cut);
            }
            parts.into_iter().try_for_each(|part| source.read_part(part))?;
        }
    }
}

/// Writes every block that `old` does not hold already, and answers what the new head says. The head itself is the caller's to
/// write, once it knows whether anything else was.
pub(super) fn write_to(source: &Source, cut: &Cut, how: How, out: &mut Out, old: Option<&File>) -> Result<Made, Failed> {
    let by_lead = old.map(File::by_lead).unwrap_or_default();
    let same = |group: &cut::Group| old?.same(&by_lead, source, group);
    let block_of = blocks_of(source, cut);
    let mut runs = runs(source, cut, &block_of, &same);
    let mut pieces_in = pieces_in(source, cut, &block_of);
    let mut held = old.map(File::held).unwrap_or_default();

    let top = |&row: &u32| {
        let id = source.ids[row as usize];
        let label = source.label(id).filter(|label| label.len() <= index::LABEL).map(Into::into);
        Top { id, kind: source.rows[row as usize].kind, weight: cut.weight[row as usize], label }
    };
    let mut parts: Vec<Part> = Vec::with_capacity(cut.groups.len());
    for (some, groups) in cut.groups.chunks(AT_ONCE).enumerate() {
        let fresh: Vec<&cut::Group> = groups.iter().filter(|group| same(group).is_none()).collect();
        let made = beside::each_with(&fresh, block::Encoder::default, |encoder, group| {
            let written = encoder.write(source, cut, group);
            let (hash, packed) = (Hash::of(&written.bytes), pack(&written.bytes, how.compression));
            (written, hash, packed)
        });
        let mut made = made.into_iter();
        for (at, group) in groups.iter().enumerate() {
            let at = some * AT_ONCE + at;
            let tops: Vec<Top> = group.tops.iter().map(top).collect();
            let runs = std::mem::take(&mut runs[at]);
            if let Some(part) = same(group) {
                parts.push(Part { tops, runs, ..part.clone() });
                continue;
            }
            let (written, hash, packed) = made.next().unwrap();
            let place = match held.get(&hash) {
                Some(place) => *place,
                None => out.packed(&written.bytes, packed.as_deref(), hash)?,
            };
            held.insert(hash, place);
            let mut pieces: Vec<Place> = Vec::new();
            for piece in std::mem::take(&mut pieces_in[at]) {
                let hash = piece.hash();
                if pieces.iter().any(|place| place.hash == hash) {
                    continue;
                }
                let place = match held.get(&hash) {
                    Some(place) => *place,
                    None => match piece.bytes() {
                        Ok(bytes) => out.block(&bytes, hash)?,
                        // What this copy lacks it still lacks after a save.
                        Err(Lost::NotHeld) => Place { length: piece.len(), hash, ..Place::default() },
                        Err(lost) => return Err(lost.into()),
                    },
                };
                held.insert(hash, place);
                pieces.push(place);
            }
            let (mut kinds, mut relations) = (written.kinds, written.relations);
            kinds.sort_unstable();
            relations.sort_unstable();
            parts.push(Part {
                place,
                parent: source.id_at(group.parent),
                tops,
                nodes: written.nodes,
                kinds,
                relations,
                runs,
                pieces,
            });
        }
    }

    let named = Named::by(&parts, &source.kinds);
    let kinds = index::write_kinds_as(&source.kinds, &named, how.described);
    let head = Head {
        source: source.id,
        root: source.root,
        next: source.next,
        described: how.described,
        state: state_of(source, &named, &parts),
        kinds: place(out, &held, &kinds)?,
        pages: index::write_pages(&parts, &named).iter().map(|page| place(out, &held, page)).collect::<Result<_, _>>()?,
        others: Vec::new(),
    };
    Ok(Made { head, parts })
}

/// Writes a block, or names the one there is with the same bytes.
pub(super) fn place(out: &mut Out, held: &HashMap<Hash, Place>, bytes: &[u8]) -> Result<Place, Failed> {
    let hash = Hash::of(bytes);
    match held.get(&hash) {
        Some(place) => Ok(*place),
        None => out.block(bytes, hash),
    }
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

/// The runs of ids in each block. Those of a part that is not read are what the index says of it.
fn runs<'a>(source: &Source, cut: &Cut, block_of: &[u32], same: &dyn Fn(&cut::Group) -> Option<&'a Part>) -> Vec<Vec<(u64, u64)>> {
    let partly = source.is_partly_read();
    let mut all: Vec<(u64, u64, u32)> = Vec::new();
    for (id, row) in source.rows_by_id().filter(|&(_, row)| !source.is_apart(row)) {
        let block = block_of[row as usize];
        match all.last_mut() {
            // An id of a part that is not read may lie between this one and the last, which the index knows.
            Some(run) if run.2 == block && !partly => run.1 = id + 1,
            _ => all.push((id, id + 1, block)),
        }
    }
    if partly {
        for (group, at) in cut.groups.iter().zip(0..).filter(|(group, _)| source.is_apart(group.tops[0])) {
            let part = same(group).expect("a part that is not read is as it was");
            all.extend(part.runs.iter().map(|&(start, end)| (start, end, at)));
        }
        all.sort_unstable();
    }
    let mut runs: Vec<Vec<(u64, u64)>> = vec![Vec::new(); cut.groups.len()];
    let mut last = NO_ROW;
    for (start, end, block) in all {
        match runs[block as usize].last_mut() {
            Some(run) if block == last => run.1 = end,
            _ => runs[block as usize].push((start, end)),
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
fn state_of(source: &Source, named: &Named, parts: &[Part]) -> Hash {
    let mut w = Writer::new();
    w.raw(b"supersource state 1");
    w.raw(&source.id.0);
    w.svar(source.root.as_signed());
    parts.iter().for_each(|part| w.raw(&part.place.hash.0));
    for mut list in [named.kinds(&source.kinds).collect::<Vec<_>>(), named.relations(&source.kinds).collect()] {
        list.sort_unstable_by_key(|about| about.name);
        for about in list {
            w.raw(&about.name.library.0);
            w.u64(about.name.number);
            w.raw(&source.kinds.layout(about).0);
        }
    }
    Hash::of(&w.bytes)
}

/// The state a source is in.
pub fn state(source: &Source) -> Result<Hash, Failed> {
    let mut out = Out { to: &mut std::io::sink(), at: index::HEADER as u64, compression: 0 };
    Ok(whole(source, How::default(), &mut out)?.head.state)
}

fn whole(source: &Source, how: How, out: &mut Out) -> Result<Made, Failed> {
    if source.is_partly_read() {
        return Err(Refused("parts of the source are not read yet".into()).into());
    }
    write_to(source, &cut::cut(source), how, out, None)
}

/// A source as the bytes of a file, written whole.
pub fn write(source: &Source, how: How) -> Result<Vec<u8>, Failed> {
    file_bytes(how, |out| Ok(whole(source, how, out)?.head))
}

/// The bytes of a new file, from what writes its blocks.
pub(super) fn file_bytes(how: How, blocks: impl FnOnce(&mut Out) -> Result<Head, Failed>) -> Result<Vec<u8>, Failed> {
    let mut bytes = index::header().to_vec();
    let mut out = Out { at: bytes.len() as u64, to: &mut bytes, compression: how.compression };
    let head = blocks(&mut out)?.write();
    let slot = out.head(&head, 1)?;
    let at = Slot::place(1) as usize;
    bytes[at..at + 64].copy_from_slice(&slot.write());
    Ok(bytes)
}

/// Writes a new file in the place of one that is there. The new bytes are on the disk before they take its place, so a write that
/// is cut short leaves the file that was.
pub(super) fn file_at(path: &Path, how: How, blocks: impl FnOnce(&mut Out) -> Result<Head, Failed>) -> Result<(), Failed> {
    let mut beside = path.as_os_str().to_os_string();
    beside.push(".writing");
    let made = (|| -> Result<(), Failed> {
        let mut to = std::io::BufWriter::with_capacity(1 << 18, std::fs::File::create(&beside)?);
        to.write_all(&index::header())?;
        let mut out = Out { to: &mut to, at: index::HEADER as u64, compression: how.compression };
        let head = blocks(&mut out)?.write();
        let slot = out.head(&head, 1)?;
        let mut to = to.into_inner().map_err(|why| why.into_error())?;
        to.seek(SeekFrom::Start(Slot::place(1)))?;
        to.write_all(&slot.write())?;
        to.sync_all()?;
        drop(to);
        Ok(std::fs::rename(&beside, path)?)
    })();
    if made.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    made
}

/// Writes a source whole to a file, in the place of one that is there. Answers the file, to save the source's later changes to.
pub fn create(path: impl AsRef<Path>, source: &Source, how: How) -> Result<File, Failed> {
    file_at(path.as_ref(), how, |out| Ok(whole(source, how, out)?.head))?;
    let (mut file, _) = File::open(path)?;
    (file.saved, file.clock) = (source.tag.number(), source.clock);
    Ok(file)
}
