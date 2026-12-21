//! A source as text: what [`cat`] prints, a person or a program edits, and [`put`] makes into changes.
//!
//! ```text
//! doc   n0
//!   table  {columns 3} [id, x, flag]   n1
//!     | 1, 1.5, true
//!     | 2, -2.25, false
//!   note  "check this row"   n2
//!     --row-of 1--> n1
//! ```
//!
//! A node is a line with its kind, its payload and its id. Under it, two spaces further in, come the rows of its payload, its
//! references and its children. The shape of a kind says how its payload is written, so nothing but the source is needed to read
//! the text back, and text that comes back as it was printed is no change. `DOCS.md`, "A source as text", has the rules.

mod cat;
mod put;
mod value;

pub use cat::{Show, cat, stamp};
pub use put::{Put, Wrong, put};
pub use value::{Cursor, FieldRead, Given, fields, name, one, print, quote, read};

use crate::kinds::{About, Identity, Kind, Kinds, Of, Relation};
use crate::{Id, SourceId};
use std::collections::HashMap;

/// What kinds and relations are called in a text: what they are named, or that after their identity where two share a name. A
/// name in a node whose record has a field of that name means the field.
pub struct Names<'a> {
    kinds: &'a Kinds,
    kind: HashMap<&'a str, u32>,
    relation: HashMap<&'a str, u32>,
}

impl<'a> Names<'a> {
    pub fn of(kinds: &'a Kinds) -> Names<'a> {
        let count = |all: &'a [About]| {
            let mut found = HashMap::new();
            all.iter().for_each(|about| *found.entry(about.name.as_str()).or_default() += 1);
            found
        };
        Names { kinds, kind: count(kinds.kinds()), relation: count(kinds.relations()) }
    }

    /// `inside` is the kind of the node above it, when that is in the text too.
    pub fn kind(&self, out: &mut String, kind: Kind, inside: Option<Kind>) {
        let about = self.kinds.kind(kind);
        let is_alone = match inside.and_then(|inside| field(self.kinds, inside, &about.name)) {
            Some(field) => field == about.identity,
            None => self.kind[about.name.as_str()] == 1,
        };
        called(out, about, is_alone);
    }

    /// `of` is the kind of the node that has the reference.
    pub fn relation(&self, out: &mut String, relation: Relation, of: Option<Kind>) {
        let about = self.kinds.relation(relation);
        let is_alone = match of.and_then(|of| reference_field(self.kinds, of, &about.name)) {
            Some(field) => field == about.identity,
            None => self.relation[about.name.as_str()] == 1,
        };
        called(out, about, is_alone);
    }
}

/// The field of a kind's record that has a name and is a node of its own.
fn field(kinds: &Kinds, kind: Kind, name: &str) -> Option<Identity> {
    let fields = kinds.fields_apart(kinds.kind(kind).reads);
    fields.into_iter().find(|field| field.name == name).and_then(|field| field.identity)
}

/// The field of a kind's record that has a name and is a reference.
fn reference_field(kinds: &Kinds, kind: Kind, name: &str) -> Option<Identity> {
    let fields = kinds.reference_fields(kinds.kind(kind).reads);
    fields.into_iter().find(|field| field.name == name).and_then(|field| field.identity)
}

fn called(out: &mut String, about: &About, is_alone: bool) {
    if !is_alone {
        out.push_str(&format!("{}/{}/", about.identity.library, about.identity.number));
    }
    name(out, &about.name);
}

/// What a text calls a kind or a relation.
struct Called {
    identity: Option<Identity>,
    name: String,
}

impl Called {
    fn read(text: &mut Cursor) -> Result<Called, String> {
        let mut identity = None;
        if let Some((library, rest)) = text.rest().split_once('/')
            && let Some(library) = SourceId::read(library)
        {
            let (number, _) = rest.split_once('/').ok_or("after its library a kind has its number and its name")?;
            let number: u64 = number.parse().map_err(|_| format!("`{number}` is no number of a kind"))?;
            identity = Some(Identity::new(library, number));
            text.skip(library.to_string().len() + 1 + rest.find('/').unwrap() + 1);
        }
        Ok(Called { identity, name: text.name().ok_or("a line begins with a kind, such as `note`")? })
    }

    /// The kind it is in a node of the kind `inside`, whose fields come first.
    fn find_in(mut self, kinds: &mut Kinds, more: &[&Kinds], inside: Option<Kind>) -> Result<Of, String> {
        if self.identity.is_none() {
            self.identity = inside.and_then(|inside| field(kinds, inside, &self.name));
        }
        self.find(kinds, more, true)
    }

    /// The relation it is at a node of the kind `of`, whose fields come first.
    fn find_at(mut self, kinds: &mut Kinds, more: &[&Kinds], of: Kind) -> Result<Of, String> {
        if self.identity.is_none() {
            self.identity = reference_field(kinds, of, &self.name);
        }
        self.find(kinds, more, false)
    }

    /// The kind or the relation it is, taken over from one of `more` when the source has none like it.
    fn find(&self, kinds: &mut Kinds, more: &[&Kinds], is_kind: bool) -> Result<Of, String> {
        if let Some(place) = self.place(kinds, is_kind)? {
            return Ok(if is_kind { Of::Kind(Kind(place)) } else { Of::Relation(Relation(place)) });
        }
        for from in more {
            if let Some(place) = self.place(from, is_kind)? {
                return Ok(if is_kind {
                    Of::Kind(kinds.adopt_kind(from, from.kind(Kind(place))))
                } else {
                    Of::Relation(kinds.adopt_relation(from, from.relation(Relation(place))))
                });
            }
        }
        let names = |kinds: &Kinds| -> Vec<String> {
            let all = if is_kind { kinds.kinds() } else { kinds.relations() };
            all.iter().map(|about| about.name.clone()).collect()
        };
        let mut near: Vec<String> = [&*kinds].into_iter().chain(more.iter().copied()).flat_map(names).collect();
        near.sort();
        near.dedup();
        // All of a few, and of many those that are spelled much like it.
        if near.len() > 20 {
            let start: String = self.name.chars().take(3).collect::<String>().to_lowercase();
            near.retain(|name| name.to_lowercase().contains(&start) && !start.is_empty());
            near.truncate(20);
        }
        let near = if near.is_empty() { String::new() } else { format!(". There is {}", near.join(", ")) };
        Err(format!("there is no {} `{}` here{near}", if is_kind { "kind" } else { "relation" }, self.name))
    }

    fn place(&self, kinds: &Kinds, is_kind: bool) -> Result<Option<u16>, String> {
        let is_it = |about: &About| match self.identity {
            Some(identity) => about.identity == identity,
            None => about.name == self.name,
        };
        let all = if is_kind { kinds.kinds() } else { kinds.relations() };
        let found: Vec<usize> = (0..all.len()).filter(|&at| is_it(&all[at])).collect();
        if found.len() < 2 {
            return Ok(found.first().map(|&at| at as u16));
        }
        let name = |about: &About| format!("{}/{}/{}", about.identity.library, about.identity.number, about.name);
        let each: Vec<String> = found.iter().map(|&at| name(&all[at])).collect();
        let what = if is_kind { "kinds" } else { "relations" };
        Err(format!("{} {what} are called `{}`: {}", each.len(), self.name, each.join(", ")))
    }
}

/// The id some text says, as `n12`.
pub fn id(text: &str) -> Option<Id> {
    let number = text.strip_prefix('n').filter(|digits| digits.bytes().all(|byte| byte.is_ascii_digit()))?;
    number.parse().ok().filter(|&number| number <= Id::MOST).map(Id::new)
}
