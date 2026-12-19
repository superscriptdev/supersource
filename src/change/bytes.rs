//! A step as bytes, which stand in a journal and in a message (`FORMAT.md`, "A step").

use super::{Change, Note, Step};
use crate::bytes::{Read, Reader, Writer};
use crate::file::{read_kinds, write_kinds};
use crate::kinds::{About, Identity, Kind, Kinds, Of, Relation};
use crate::source::{Content, MOST_DATA, Source};
use crate::{Id, SourceId, corrupt};
use std::collections::HashSet;

const FORM: u8 = 5;

const ADD: u8 = 1;
const ADD_ROOT: u8 = 2;
const DELETE: u8 = 3;
const MOVE: u8 = 4;
const RETYPE: u8 = 5;
const SET: u8 = 6;
const SPLICE: u8 = 7;
const CONNECT: u8 = 8;
const CONNECT_UNBOUND: u8 = 9;
const DISCONNECT: u8 = 10;
const SAY_KIND: u8 = 11;
const SAY_RELATION: u8 = 12;

/// Which kinds and relations the reader of some steps knows, so each is described to it once.
#[derive(Clone, Debug, Default)]
pub struct Known {
    kinds: HashSet<Identity>,
    relations: HashSet<Identity>,
}

impl Known {
    /// What somebody who has read the source knows: the kinds its nodes have, and the relations its references have.
    pub fn of(source: &Source) -> Known {
        let (kinds, relations) = source.used();
        Known {
            kinds: kinds.map(|kind| source.kinds.kind(kind).identity).collect(),
            relations: relations.map(|relation| source.kinds.relation(relation).identity).collect(),
        }
    }
}

/// The kinds and relations a step names, in the order it first names them.
#[derive(Default)]
struct Named {
    kinds: Vec<Kind>,
    relations: Vec<Relation>,
}

impl Named {
    fn kind(&mut self, kind: Kind) -> u64 {
        place(&mut self.kinds, kind)
    }

    fn relation(&mut self, relation: Relation) -> u64 {
        place(&mut self.relations, relation)
    }
}

fn place<T: PartialEq>(list: &mut Vec<T>, one: T) -> u64 {
    let at = list.iter().position(|other| *other == one).unwrap_or_else(|| {
        list.push(one);
        list.len() - 1
    });
    at as u64
}

fn write_place(w: &mut Writer, place: usize) {
    w.uvar(if place == usize::MAX { 0 } else { place as u64 + 1 });
}

fn read_place(r: &mut Reader) -> Read<usize> {
    Ok((r.uvar()? as usize).wrapping_sub(1))
}

fn write_content(w: &mut Writer, content: &Content) -> Result<(), crate::source::Lost> {
    w.uvar(content.payload().len());
    match content {
        Content::Small(bytes) => w.raw(bytes),
        Content::Large(large) => large.chunks().iter().try_for_each(|chunk| chunk.bytes().map(|bytes| w.raw(&bytes)))?,
    }
    Ok(())
}

fn read_content(r: &mut Reader) -> Read<Content> {
    let length = r.count(1, "a payload")?;
    Ok(r.take(length)?.into())
}

impl Step {
    /// The step as bytes. Its numbers of kinds are those of `kinds`. A kind that `known` lacks is described in the step, and is
    /// known from then on.
    pub fn write(&self, kinds: &Kinds, known: &mut Known) -> Result<Vec<u8>, crate::source::Lost> {
        let (mut named, mut body) = (Named::default(), Writer::new());
        match &self.note {
            Some(note) => {
                body.uvar(named.kind(note.kind) + 1);
                write_content(&mut body, &note.payload)?;
            }
            None => body.uvar(0),
        }
        body.uvar(self.changes.len() as u64);
        // Steps name ids near each other, so each is written as how far it is from the one before.
        let mut before = 0;
        for change in &self.changes {
            let mut head = |w: &mut Writer, what: u8, id: Id| {
                w.u8(what);
                w.svar(id.number().wrapping_sub(before) as i64);
                before = id.number();
            };
            let from = |id: Id, to: Id| to.number().wrapping_sub(id.number()) as i64;
            let w = &mut body;
            match change {
                Change::Add { id, parent, place, kind, payload } => {
                    head(w, if parent.is_none() { ADD_ROOT } else { ADD }, *id);
                    if parent.is_some() {
                        w.svar(from(*id, *parent));
                        write_place(w, *place);
                    }
                    w.uvar(named.kind(*kind));
                    write_content(w, payload)?;
                }
                Change::Delete { id } => head(w, DELETE, *id),
                Change::Move { id, parent, place } => {
                    head(w, MOVE, *id);
                    w.svar(from(*id, *parent));
                    write_place(w, *place);
                }
                Change::Retype { id, kind } => {
                    head(w, RETYPE, *id);
                    w.uvar(named.kind(*kind));
                }
                Change::Set { id, payload } => {
                    head(w, SET, *id);
                    write_content(w, payload)?;
                }
                Change::Splice { id, at, count, bytes } => {
                    head(w, SPLICE, *id);
                    w.uvar(*at);
                    w.uvar(*count);
                    w.uvar(bytes.len() as u64);
                    w.raw(bytes);
                }
                Change::Connect { id, place, relation, target, data } => {
                    head(w, if target.is_none() { CONNECT_UNBOUND } else { CONNECT }, *id);
                    write_place(w, *place);
                    w.uvar(named.relation(*relation));
                    if target.is_some() {
                        w.svar(from(*id, *target));
                    }
                    w.uvar(data.len() as u64);
                    w.raw(data);
                }
                Change::Disconnect { id, place } => {
                    head(w, DISCONNECT, *id);
                    w.uvar(*place as u64);
                }
                Change::Say { of: Of::Kind(kind), .. } => {
                    w.u8(SAY_KIND);
                    w.uvar(named.kind(*kind));
                }
                Change::Say { of: Of::Relation(relation), .. } => {
                    w.u8(SAY_RELATION);
                    w.uvar(named.relation(*relation));
                }
            }
        }

        // What the reader has to be told: the kinds that are new to it, and what the step says of those it knows.
        let mut told = Kinds::default();
        for change in &self.changes {
            let Change::Say { of, about } = change else { continue };
            let reads = told.adopt_about(kinds, about);
            match of {
                Of::Kind(_) => {
                    let kind = told.use_kind(about.identity, &about.name);
                    told.rename(kind, &about.name);
                    told.describe(kind, about.facts, reads.reads);
                    known.kinds.insert(about.identity);
                }
                Of::Relation(_) => {
                    let relation = told.use_relation(about.identity, &about.name);
                    told.rename_relation(relation, &about.name);
                    told.describe_relation(relation, reads.reads);
                    known.relations.insert(about.identity);
                }
            }
        }
        for about in named.kinds.iter().map(|&kind| kinds.kind(kind)) {
            if known.kinds.insert(about.identity) {
                told.adopt_kind(kinds, about);
            }
        }
        for about in named.relations.iter().map(|&relation| kinds.relation(relation)) {
            if known.relations.insert(about.identity) {
                told.adopt_relation(kinds, about);
            }
        }

        let mut w = Writer::new();
        w.u8(FORM);
        let told = if told.kinds().is_empty() && told.relations().is_empty() { Vec::new() } else { write_kinds(&told) };
        w.uvar(told.len() as u64);
        w.raw(&told);
        let called: Vec<Identity> = named.kinds.iter().map(|&kind| kinds.kind(kind).identity).collect();
        let related: Vec<Identity> = named.relations.iter().map(|&relation| kinds.relation(relation).identity).collect();
        let mut libraries: Vec<SourceId> = Vec::new();
        for identity in called.iter().chain(&related) {
            place(&mut libraries, identity.library);
        }
        w.uvar(libraries.len() as u64);
        libraries.iter().for_each(|library| w.raw(&library.0));
        for list in [called, related] {
            w.uvar(list.len() as u64);
            for name in list {
                w.uvar(place(&mut libraries, name.library));
                w.u64(name.number);
            }
        }
        w.raw(&body.bytes);
        Ok(w.bytes)
    }

    /// The step some bytes hold. `kinds` are those of the source it is for, and learn what the step says of kinds they lack. The
    /// step's numbers of kinds are theirs.
    pub fn read(bytes: &[u8], kinds: &mut Kinds) -> Read<Step> {
        let r = &mut Reader::new(bytes);
        let form = r.u8()?;
        if form != FORM {
            return corrupt!("a step begins with {form}");
        }
        let length = r.count(1, "what a step says of kinds")?;
        let told = if length > 0 { read_kinds(r.take(length)?)? } else { Kinds::default() };
        let (names, related) = read_identities(r)?;
        if kinds.kinds().len() + names.len() > crate::kinds::MOST || kinds.relations().len() + related.len() > crate::kinds::MOST {
            return corrupt!("a step names more kinds than a source has room for");
        }
        // One that nobody has described is kept as one nothing is known of.
        let here: Vec<Kind> = (names.iter())
            .map(|&name| match told.find(name) {
                Some(kind) => kinds.adopt_kind(&told, told.kind(kind)),
                None => kinds.use_kind(name, ""),
            })
            .collect();
        let related: Vec<Relation> = (related.iter())
            .map(|&name| match told.find_relation(name) {
                Some(relation) => kinds.adopt_relation(&told, told.relation(relation)),
                None => kinds.use_relation(name, ""),
            })
            .collect();
        let kind = |r: &mut Reader| -> Read<Kind> {
            let at = r.uvar()?;
            here.get(at as usize).copied().ok_or_else(|| crate::Corrupt(format!("a step names kind {at} of {}", here.len())))
        };
        let relation = |r: &mut Reader| -> Read<Relation> {
            let at = r.uvar()?;
            let found = related.get(at as usize).copied();
            found.ok_or_else(|| crate::Corrupt(format!("a step names relation {at} of {}", related.len())))
        };

        let note = match r.uvar()? {
            0 => None,
            at => match here.get(at as usize - 1) {
                Some(&kind) => Some(Note { kind, payload: read_content(r)? }),
                None => return corrupt!("a step's note is of kind {at} of {}", here.len()),
            },
        };
        let count = r.count(2, "the changes of a step")?;
        let mut changes = Vec::with_capacity(count);
        let mut before = 0u64;
        for _ in 0..count {
            let what = r.u8()?;
            if what == SAY_KIND || what == SAY_RELATION {
                let of = if what == SAY_KIND { Of::Kind(kind(r)?) } else { Of::Relation(relation(r)?) };
                let identity = kinds.about(of).identity;
                let about = match of {
                    Of::Kind(_) => told.find(identity).map(|kind| told.kind(kind)),
                    Of::Relation(_) => told.find_relation(identity).map(|relation| told.relation(relation)),
                };
                let Some(about): Option<&About> = about else {
                    return corrupt!("a step says something of a kind and does not hold what");
                };
                changes.push(Change::Say { of, about: Box::new(kinds.adopt_about(&told, about)) });
                continue;
            }
            before = before.wrapping_add(r.svar()? as u64);
            let id = read_id(before)?;
            let near = |r: &mut Reader| read_id(before.wrapping_add(r.svar()? as u64));
            changes.push(match what {
                ADD => Change::Add { id, parent: near(r)?, place: read_place(r)?, kind: kind(r)?, payload: read_content(r)? },
                ADD_ROOT => Change::Add { id, parent: Id::NONE, place: 0, kind: kind(r)?, payload: read_content(r)? },
                DELETE => Change::Delete { id },
                MOVE => Change::Move { id, parent: near(r)?, place: read_place(r)? },
                RETYPE => Change::Retype { id, kind: kind(r)? },
                SET => Change::Set { id, payload: read_content(r)? },
                SPLICE => {
                    let (at, count, length) = (r.uvar()?, r.uvar()?, r.count(1, "a splice")?);
                    Change::Splice { id, at, count, bytes: r.take(length)?.into() }
                }
                CONNECT | CONNECT_UNBOUND => {
                    let (place, relation) = (read_place(r)?, relation(r)?);
                    let target = if what == CONNECT { near(r)? } else { Id::NONE };
                    let length = r.count(1, "a reference's data")?;
                    if length > MOST_DATA {
                        return corrupt!("a reference has {length} bytes of data");
                    }
                    Change::Connect { id, place, relation, target, data: r.take(length)?.into() }
                }
                DISCONNECT => Change::Disconnect { id, place: r.uvar()? as usize },
                _ => return corrupt!("a step makes change {what}, which there is none of"),
            });
        }
        r.end("a step")?;
        Ok(Step { note, changes })
    }
}

fn read_id(number: u64) -> Read<Id> {
    if number > Id::MOST {
        return corrupt!("a step names {number}, an id there can't be");
    }
    Ok(Id(number))
}

fn read_identities(r: &mut Reader) -> Read<(Vec<Identity>, Vec<Identity>)> {
    let mut libraries = Vec::new();
    for _ in 0..r.count(16, "the libraries of a step")? {
        libraries.push(r.source_id()?);
    }
    let mut lists = [Vec::new(), Vec::new()];
    for list in &mut lists {
        for _ in 0..r.count(9, "the kinds of a step")? {
            let library = r.uvar()?;
            let Some(&library) = libraries.get(library as usize) else {
                return corrupt!("a step names library {library} of {}", libraries.len());
            };
            list.push(Identity::new(library, r.u64()?));
        }
    }
    let [kinds, relations] = lists;
    Ok((kinds, relations))
}
