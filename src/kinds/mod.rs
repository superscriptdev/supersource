//! What a source's kinds and relations are: who each is, what it is called and how its bytes read.

mod adopt;
mod convert;
mod number;
pub mod shape;
pub mod units;

pub use adopt::Adopted;

use crate::{Hash, SourceId};
use shape::{Field, Shape, ShapeError};
use std::collections::{BTreeMap, HashMap};

/// Who a kind, a relation, a record or a field is: the source that declares it and its number there. A
/// rename keeps it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub struct Name {
    pub library: SourceId,
    pub number: u64,
}

impl Name {
    pub const fn new(library: SourceId, number: u64) -> Name {
        Name { library, number }
    }

    /// The identity made from the word a kind is first called by, for a library with no node to number it by:
    /// FNV-1a over its UTF-8 with the top bit set, which no node's id has.
    pub const fn made(library: SourceId, word: &str) -> Name {
        let (bytes, mut at, mut hash) = (word.as_bytes(), 0, 0xcbf2_9ce4_8422_2325u64);
        while at < bytes.len() {
            hash = (hash ^ bytes[at] as u64).wrapping_mul(0x0000_0100_0000_01B3);
            at += 1;
        }
        Name { library, number: hash | 1 << 63 }
    }
}

/// A kind's place in its source's list of kinds.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Kind(pub u16);

/// A relation's place in its source's list of relations.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Debug)]
pub struct Relation(pub u16);

/// One of a source's kinds or relations.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Of {
    Kind(Kind),
    Relation(Relation),
}

/// What a kind says of its nodes to a reader without the kind's software.
pub mod facts {
    /// What is inside its nodes is bytes to keep, and that is declared.
    pub const CLOSED: u16 = 4;
    /// The order of its nodes' children means something.
    pub const ORDERED: u16 = 8;
    /// Its nodes are about the node they lie in.
    pub const ABOUT: u16 = 16;
    /// Its nodes matter while the source is edited, and a build leaves them out.
    pub const EDITING: u16 = 32;
    /// A node holds one of it at most.
    pub const ONE: u16 = 64;
    pub const ALL: u16 = CLOSED | ORDERED | ABOUT | EDITING | ONE;
}

/// How the bytes of a kind's payload, or of a relation's data, read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Reads {
    /// Nothing says. The bytes are kept.
    Unknown,
    /// The file gives the hash of the layout alone, and a program that has the shape can tell it is the same.
    Layout(Hash),
    /// A shape in [`Kinds::shapes`].
    Shape(u32),
}

#[derive(Clone, PartialEq, Debug)]
pub struct About {
    pub name: Name,
    /// What it is called. Two kinds may be called the same.
    pub label: String,
    /// `facts`, which a relation has none of.
    pub facts: u16,
    pub reads: Reads,
}

/// The kinds and the relations a source uses.
#[derive(Clone, Default)]
pub struct Kinds {
    kinds: Vec<About>,
    relations: Vec<About>,
    shapes: Vec<Shape>,
    /// The hash of each shape's layout.
    layouts: Vec<Hash>,
    /// The state each library was in when its kinds were declared here.
    pub pins: BTreeMap<SourceId, Hash>,
    find_kind: HashMap<Name, u16>,
    find_relation: HashMap<Name, u16>,
}

/// A source names 65,535 kinds at most, and as many relations.
pub const MOST: usize = u16::MAX as usize;

impl Kinds {
    pub fn kind(&self, kind: Kind) -> &About {
        &self.kinds[kind.0 as usize]
    }

    pub fn relation(&self, relation: Relation) -> &About {
        &self.relations[relation.0 as usize]
    }

    pub fn kinds(&self) -> &[About] {
        &self.kinds
    }

    pub fn relations(&self) -> &[About] {
        &self.relations
    }

    pub fn shapes(&self) -> &[Shape] {
        &self.shapes
    }

    pub fn find(&self, name: Name) -> Option<Kind> {
        self.find_kind.get(&name).map(|&at| Kind(at))
    }

    pub fn find_relation(&self, name: Name) -> Option<Relation> {
        self.find_relation.get(&name).map(|&at| Relation(at))
    }

    /// The kind with this identity, added with nothing known of it when the source has not used it before.
    pub fn use_kind(&mut self, name: Name, label: &str) -> Kind {
        Kind(used(&mut self.kinds, &mut self.find_kind, name, label))
    }

    pub fn use_relation(&mut self, name: Name, label: &str) -> Relation {
        Relation(used(&mut self.relations, &mut self.find_relation, name, label))
    }

    /// Adds a shape to the list, after the shapes it names but for itself, which a list of its own may hold. Answers its place.
    pub fn add_shape(&mut self, shape: Shape) -> Result<u32, ShapeError> {
        shape::check(&shape, self.shapes.len(), &self.shapes, self.shapes.len() + 1)?;
        self.layouts.push(shape::layout(&shape, &self.layouts));
        self.shapes.push(shape);
        Ok(self.shapes.len() as u32 - 1)
    }

    /// Puts a list of shapes that name each other in place of those there are.
    pub(crate) fn set_shapes(&mut self, shapes: Vec<Shape>) -> Result<(), ShapeError> {
        for (at, shape) in shapes.iter().enumerate() {
            shape::check(shape, at, &shapes, shapes.len())?;
        }
        self.layouts.clear();
        for shape in &shapes {
            let layout = shape::layout(shape, &self.layouts);
            self.layouts.push(layout);
        }
        self.shapes = shapes;
        Ok(())
    }

    pub fn describe(&mut self, kind: Kind, facts: u16, reads: Reads) {
        let about = &mut self.kinds[kind.0 as usize];
        (about.facts, about.reads) = (facts & facts::ALL, reads);
    }

    pub fn describe_relation(&mut self, relation: Relation, reads: Reads) {
        self.relations[relation.0 as usize].reads = reads;
    }

    pub fn rename(&mut self, kind: Kind, label: &str) {
        self.kinds[kind.0 as usize].label = label.to_string();
    }

    pub fn rename_relation(&mut self, relation: Relation, label: &str) {
        self.relations[relation.0 as usize].label = label.to_string();
    }

    /// What is said of either.
    pub fn about(&self, of: Of) -> &About {
        match of {
            Of::Kind(kind) => self.kind(kind),
            Of::Relation(relation) => self.relation(relation),
        }
    }

    /// The hash of how something's bytes are laid out, or 32 zeros when nobody knows.
    pub fn layout(&self, about: &About) -> Hash {
        self.layout_of(about.reads)
    }

    pub fn layout_of(&self, reads: Reads) -> Hash {
        match reads {
            Reads::Unknown => Hash::default(),
            Reads::Layout(hash) => hash,
            Reads::Shape(at) => self.layouts[at as usize],
        }
    }

    /// The fields of a kind's record that are nodes of their own, each of the kind that is the field. Those of a choice are the ones
    /// of its cases.
    pub fn fields_apart(&self, reads: Reads) -> Vec<&Field> {
        let Reads::Shape(at) = reads else { return Vec::new() };
        let records: Vec<u32> = match &self.shapes[at as usize] {
            Shape::Record(_) => vec![at],
            Shape::Choice(choice) => choice.cases.iter().filter_map(|case| case.record).collect(),
        };
        let mut fields = Vec::new();
        for at in records {
            if let Shape::Record(record) = &self.shapes[at as usize] {
                fields.extend(record.fields.iter().filter(|field| field.is_apart()));
            }
        }
        fields
    }

    /// Whether a kind's payload is text and nothing else, so it can stand for the node in a list.
    pub fn is_text(&self, kind: Kind) -> bool {
        match self.kind(kind).reads {
            Reads::Shape(at) => self.shapes[at as usize].is_text(),
            _ => false,
        }
    }
}

fn used(list: &mut Vec<About>, find: &mut HashMap<Name, u16>, name: Name, label: &str) -> u16 {
    if let Some(&at) = find.get(&name) {
        return at;
    }
    assert!(list.len() < MOST, "a source names {MOST} kinds at most, and as many relations");
    let at = list.len() as u16;
    list.push(About { name, label: label.to_string(), facts: 0, reads: Reads::Unknown });
    find.insert(name, at);
    at
}
