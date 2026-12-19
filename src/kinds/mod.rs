//! What a source's kinds and relations are: who each is, what it is called and how its bytes read.

mod adopt;
mod convert;
mod number;
pub mod shape;
pub mod units;

pub use adopt::Adopted;

use crate::{Hash, SourceId};
use shape::{Field, Shape, ShapeError, Type};
use std::collections::{BTreeMap, HashMap};

/// Who a kind, a relation, a record or a field is: the source that declares it and its number there. A
/// rename keeps it.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Debug)]
pub struct Identity {
    pub library: SourceId,
    pub number: u64,
}

impl Identity {
    pub const fn new(library: SourceId, number: u64) -> Identity {
        Identity { library, number }
    }

    /// The identity made from the word a kind is first called by, for a library with no node to number it by:
    /// FNV-1a over its UTF-8 with the top bit set, which no node's id has.
    pub const fn made(library: SourceId, word: &str) -> Identity {
        let (bytes, mut at, mut hash) = (word.as_bytes(), 0, 0xcbf2_9ce4_8422_2325u64);
        while at < bytes.len() {
            hash = (hash ^ bytes[at] as u64).wrapping_mul(0x0000_0100_0000_01B3);
            at += 1;
        }
        Identity { library, number: hash | 1 << 63 }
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
    /// The order of its nodes' children means something.
    pub const ORDERED: u16 = 1;
    /// Its nodes matter while the source is edited, and a build leaves them out.
    pub const EDITOR_ONLY: u16 = 2;
    /// A node holds one of it at most.
    pub const SINGLE: u16 = 4;
    /// In the order a declared kind says them.
    pub const EACH: [u16; 3] = [ORDERED, EDITOR_ONLY, SINGLE];
    pub const ALL: u16 = ORDERED | EDITOR_ONLY | SINGLE;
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
    pub identity: Identity,
    /// What it is called. Two kinds may be called the same.
    pub name: String,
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
    find_kind: HashMap<Identity, u16>,
    find_relation: HashMap<Identity, u16>,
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

    pub fn find(&self, identity: Identity) -> Option<Kind> {
        self.find_kind.get(&identity).map(|&at| Kind(at))
    }

    pub fn find_relation(&self, identity: Identity) -> Option<Relation> {
        self.find_relation.get(&identity).map(|&at| Relation(at))
    }

    /// The kind with this identity, added with nothing known of it when the source has not used it before.
    pub fn use_kind(&mut self, identity: Identity, name: &str) -> Kind {
        Kind(used(&mut self.kinds, &mut self.find_kind, identity, name))
    }

    pub fn use_relation(&mut self, identity: Identity, name: &str) -> Relation {
        Relation(used(&mut self.relations, &mut self.find_relation, identity, name))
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

    pub fn rename(&mut self, kind: Kind, name: &str) {
        self.kinds[kind.0 as usize].name = name.to_string();
    }

    pub fn rename_relation(&mut self, relation: Relation, name: &str) {
        self.relations[relation.0 as usize].name = name.to_string();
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

    /// The fields of a kind's record that are nodes of their own, each of the kind that is the field. Those of an enum are the ones
    /// of its cases.
    pub fn fields_apart(&self, reads: Reads) -> Vec<&Field> {
        self.outside_bytes(reads).filter(|field| !field.is_reference()).collect()
    }

    /// The fields of a kind's record that are references, each by the relation that is the field.
    pub fn reference_fields(&self, reads: Reads) -> Vec<&Field> {
        self.outside_bytes(reads).filter(|field| field.is_reference()).collect()
    }

    fn outside_bytes(&self, reads: Reads) -> impl Iterator<Item = &Field> {
        let records: Vec<u32> = match reads {
            Reads::Shape(at) => match &self.shapes[at as usize] {
                Shape::Record(_) => vec![at],
                Shape::Enum(enum_) => enum_.cases.iter().filter_map(|case| case.record).collect(),
            },
            _ => Vec::new(),
        };
        let fields = records.into_iter().flat_map(|at| match &self.shapes[at as usize] {
            Shape::Record(record) => &record.fields[..],
            Shape::Enum(_) => &[],
        });
        fields.filter(|field| field.is_apart())
    }

    /// Whether a kind's payload is text and nothing else.
    pub fn is_text(&self, kind: Kind) -> bool {
        match self.kind(kind).reads {
            Reads::Shape(at) => self.shapes[at as usize].is_text(),
            _ => false,
        }
    }

    /// What a payload calls its node, which is the text that its record ends in. So a list can show a node by a word.
    pub fn name_in<'a>(&self, kind: Kind, payload: &'a [u8]) -> Option<&'a str> {
        let Reads::Shape(at) = self.kind(kind).reads else { return None };
        let Shape::Record(record) = &self.shapes[at as usize] else { return None };
        let place = record.fields.iter().position(|field| field.body && field.holds == Type::Text)?;
        if record.partial && payload.get(place / 8)? >> (place % 8) & 1 == 0 {
            return None;
        }
        std::str::from_utf8(payload.get(record.size as usize..)?).ok()
    }
}

fn used(list: &mut Vec<About>, find: &mut HashMap<Identity, u16>, identity: Identity, name: &str) -> u16 {
    if let Some(&at) = find.get(&identity) {
        return at;
    }
    assert!(list.len() < MOST, "a source names {MOST} kinds at most, and as many relations");
    let at = list.len() as u16;
    list.push(About { identity, name: name.to_string(), facts: 0, reads: Reads::Unknown });
    find.insert(identity, at);
    at
}
