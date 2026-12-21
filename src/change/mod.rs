//! Changes to a source as things of their own: to take back, and to work out from two states.
//!
//! A [`Step`] is changes that are made together or not at all. Making one answers the step that takes it back, so undo is a list
//! of those. What one undo covers and who may make a change belong to the program.

mod compare;
mod graft;
mod merge;
pub mod parts;
mod payload;
pub mod regions;
mod rewrite;

use crate::kinds::{About, Kind, Of, Relation};
use crate::source::{Content, Held, Payload, Refused, Source};
use crate::{Hash, Id, hex};
pub(crate) use compare::among;
pub use compare::{between, follow};
pub use graft::graft;
pub use merge::{Decision, How, Merged, What, merge};
pub use parts::{Part, arranged};
pub use rewrite::{Rewritten, matched, rewrite};
use std::fmt;

#[derive(Clone, Debug, PartialEq)]
pub enum Change {
    /// A new node before the child at `place`, or last when there are fewer. A parent of none makes it the root.
    Add {
        id: Id,
        parent: Id,
        place: usize,
        kind: Kind,
        payload: Content,
    },
    /// The node and everything under it.
    Delete {
        id: Id,
    },
    /// Under `parent`, before the child at `place` once it is taken out of where it was.
    Move {
        id: Id,
        parent: Id,
        place: usize,
    },
    Retype {
        id: Id,
        kind: Kind,
    },
    Set {
        id: Id,
        payload: Content,
    },
    /// `bytes` in place of the `count` at `at`.
    Splice {
        id: Id,
        at: u64,
        count: u64,
        bytes: Box<[u8]>,
    },
    /// The payload put together by `parts` from the one whose hash is `from`, `length` bytes in all. A payload that isn't that one is
    /// refused, and so are parts that reach outside it or make another length.
    Arrange {
        id: Id,
        length: u64,
        from: Hash,
        parts: Vec<Part>,
    },
    Connect {
        id: Id,
        place: usize,
        relation: Relation,
        target: Id,
        data: Box<[u8]>,
    },
    Disconnect {
        id: Id,
        place: usize,
    },
    /// Something else said of a kind or a relation, such as a new shape.
    Say {
        of: Of,
        about: Box<About>,
    },
}

/// Changes that are made together or not at all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Step {
    pub changes: Vec<Change>,
}

/// A step that was made, and the one that takes it back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Made {
    pub step: Step,
    pub back: Step,
}

impl Step {
    /// Makes the changes, and answers them with those that take them back.
    pub fn make(self, source: &mut Source) -> Result<Made, Refused> {
        let back = self.apply(source)?;
        Ok(Made { step: self, back })
    }

    pub fn is_empty(&self) -> bool {
        self.changes.is_empty()
    }

    /// Makes the changes, and answers the step that takes them back. When one is refused, those before it are taken back and
    /// the source is as it was.
    pub fn apply(&self, source: &mut Source) -> Result<Step, Refused> {
        let mut back: Vec<Vec<Change>> = Vec::with_capacity(self.changes.len());
        for change in &self.changes {
            match change.apply(source) {
                Ok(one) => back.push(one),
                Err(why) => {
                    for change in back.into_iter().rev().flatten() {
                        change.apply(source).expect("what takes a change back can be made right after it");
                    }
                    return Err(why);
                }
            }
        }
        Ok(Step { changes: back.into_iter().rev().flatten().collect() })
    }
}

impl Change {
    /// Makes the change, and answers those that take it back, in the order to make them.
    pub fn apply(&self, source: &mut Source) -> Result<Vec<Change>, Refused> {
        Ok(vec![match self {
            Change::Add { id, parent, place, kind, payload } => {
                source.add_content(*id, *parent, *place, *kind, payload.payload())?;
                Change::Delete { id: *id }
            }
            Change::Delete { id } => {
                let back = under(source, *id);
                source.delete(*id)?;
                return Ok(back);
            }
            Change::Move { id, parent, place } => {
                let before = (source.parent(*id), source.place_of(*id).unwrap_or(0));
                source.move_to(*id, *parent, *place)?;
                Change::Move { id: *id, parent: before.0, place: before.1 }
            }
            Change::Retype { id, kind } => {
                let before = source.kind(*id);
                source.retype(*id, *kind)?;
                Change::Retype { id: *id, kind: before.unwrap() }
            }
            Change::Set { id, payload } => {
                let before = source.payload(*id).own();
                source.set_content(*id, payload.payload())?;
                Change::Set { id: *id, payload: before }
            }
            Change::Splice { id, at, count, bytes } => {
                let lost = |why: crate::source::Lost| Refused(why.to_string());
                let before = match source.payload(*id) {
                    Payload::Small(all) => {
                        let end = at.saturating_add(*count).min(all.len() as u64);
                        all[(*at).min(end) as usize..end as usize].into()
                    }
                    Payload::Large(large) => large.read(*at, *count).map_err(lost)?.into(),
                };
                source.splice(*id, *at, *count, bytes)?;
                Change::Splice { id: *id, at: *at, count: bytes.len() as u64, bytes: before }
            }
            Change::Arrange { id, length, from, parts } => {
                match source.held(*id) {
                    Held::Here => {}
                    Held::NotRead => return Err(Refused(format!("{id} is not read yet"))),
                    Held::Gone => return Err(Refused(format!("there is no node {id}"))),
                }
                let was = source.payload(*id);
                parts::check(was.len(), *length, parts, parts::MOST)?;
                let before = was.to_vec().map_err(|why| Refused(why.to_string()))?;
                if Hash::of(&before) != *from {
                    return Err(Refused(format!("the parts of {id} start from another payload")));
                }
                let after = parts::make(&before, *length, parts);
                let back = parts::back(&before, &after, parts);
                // The step back is never longer than the payload it puts back.
                let back = if parts::size(before.len() as u64, &back) < before.len() as u64 {
                    Change::Arrange { id: *id, length: before.len() as u64, from: Hash::of(&after), parts: back }
                } else {
                    Change::Set { id: *id, payload: source.payload(*id).own() }
                };
                source.set_payload(*id, &after)?;
                back
            }
            Change::Connect { id, place, relation, target, data } => {
                let place = (*place).min(source.references(*id).len());
                source.connect(*id, place, *relation, *target, data)?;
                Change::Disconnect { id: *id, place }
            }
            Change::Disconnect { id, place } => {
                let before = source.references(*id).nth(*place);
                let before = before.map(|one| (one.relation, one.target, one.data.into()));
                source.disconnect(*id, *place)?;
                let (relation, target, data) = before.unwrap();
                Change::Connect { id: *id, place: *place, relation, target, data }
            }
            Change::Say { of, about } => {
                let before = source.kinds.about(*of).clone();
                if before.identity != about.identity {
                    return Err(Refused(format!("`{}` can't be said of `{}`, which is another", about.name, before.name)));
                }
                source.say(*of, &about.name, about.facts, about.reads);
                Change::Say { of: *of, about: Box::new(before) }
            }
        }])
    }
}

/// The changes that put a node back with everything under it, under the ids they have.
fn under(source: &Source, top: Id) -> Vec<Change> {
    let mut back = Vec::new();
    for id in source.walk(top) {
        back.push(Change::Add {
            id,
            parent: source.parent(id),
            place: if id == top { source.place_of(id).unwrap_or(0) } else { usize::MAX },
            kind: source.kind(id).unwrap(),
            payload: source.payload(id).own(),
        });
        back.extend(connects(source, id));
    }
    back
}

/// The changes that give a node the references it has.
fn connects(source: &Source, id: Id) -> impl Iterator<Item = Change> + '_ {
    source.references(id).map(move |one| Change::Connect {
        id,
        place: usize::MAX,
        relation: one.relation,
        target: one.target,
        data: one.data.into(),
    })
}

/// A change as a line for a person, with kinds and relations by the numbers they have in their source.
impl fmt::Display for Change {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let at = |place: &usize| if *place == usize::MAX { "last".to_string() } else { format!("at {place}") };
        match self {
            Change::Add { id, parent, place, kind, payload } => {
                write!(f, "add {id} under {parent} {}, kind {}, {payload:?}", at(place), kind.0)
            }
            Change::Delete { id } => write!(f, "delete {id}"),
            Change::Move { id, parent, place } => write!(f, "move {id} under {parent} {}", at(place)),
            Change::Retype { id, kind } => write!(f, "retype {id} to kind {}", kind.0),
            Change::Set { id, payload } => write!(f, "set {id} to {payload:?}"),
            Change::Splice { id, at, count, bytes } if bytes.len() <= 64 => {
                write!(f, "splice {id} at {at}, {count} bytes to {}", if bytes.is_empty() { "none".into() } else { hex(bytes) })
            }
            Change::Splice { id, at, count, bytes } => write!(f, "splice {id} at {at}, {count} bytes to {} bytes", bytes.len()),
            Change::Arrange { id, length, parts, .. } => write!(f, "arrange {id} of {} parts, {length} bytes", parts.len()),
            Change::Connect { id, place, relation, target, data } => {
                write!(f, "connect {id} to {target} {}, relation {} {}", at(place), relation.0, hex(data))
            }
            Change::Disconnect { id, place } => write!(f, "disconnect {id} at {place}"),
            Change::Say { about, .. } => write!(f, "say something else of `{}`", about.name),
        }
    }
}
