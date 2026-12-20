//! The kinds that are Supersource's own: what a source declares records with, and how it names things in other sources.
//! `FORMAT.md`, "Supersource's own kinds", lists them with their fields.

use crate::kinds::shape::{Case, Enum, Field, Number, Record, Shape, Type};
use crate::kinds::{Adopted, Identity, Kind, Kinds, Reads, Relation, facts};
use crate::{Id, Source, SourceId};

/// The library that declares them.
pub const LIBRARY: SourceId = SourceId(*b"Supersource kind");

pub const RECORD: u64 = 1;
pub const ENUM: u64 = 2;
pub const FIELD: u64 = 3;
pub const CASE: u64 = 4;
pub const KIND: u64 = 5;
pub const RELATION: u64 = 6;
pub const NOTE: u64 = 7;
pub const UNIT: u64 = 8;
pub const DEFAULT: u64 = 9;
pub const MIN: u64 = 10;
pub const MAX: u64 = 11;
pub const DEPENDENCY: u64 = 12;
pub const EXTERNAL: u64 = 13;

/// From a field, a kind or a relation to the record or the enum that it holds, from a reference field to the kind it points at, and
/// from a record to one whose fields it begins with. One that may leave any field unset, over the fields of another, is a change of that one.
pub const HOLDS: u64 = 1;
/// From a grid's field to the fields that say how long its sides are, the rows first.
pub const SIDE: u64 = 2;
/// From a node that stands for one elsewhere to the source that one is in.
pub const OF: u64 = 3;
/// From the root of a build to the state it was made from.
pub const BUILT_FROM: u64 = 4;

/// What a field holds: a number by its code, or one of these.
pub const RAW: u8 = 16;
pub const SHAPE: u8 = 17;
pub const TEXT: u8 = 18;
pub const BYTES: u8 = 19;
pub const REFERENCE: u8 = 21;

/// They as any library's kinds are, in the order of their numbers.
pub fn kinds() -> Kinds {
    let mut kinds = Kinds::default();
    let number = |name: &str, number, at| Field::new(name, Type::Number(number), at);
    // What is usual is left out of a text, so a line says what a field has and no more.
    let defaults = |mut field: Field, value: i64| {
        field.says.default = match &field.holds {
            Type::Number(number) => number.of_whole(value as i128),
            _ => Some(vec![value as u8]),
        };
        field
    };
    let text = || Field::body("name", Type::Text);
    let codes = Number::ALL.iter().map(|one| (one.word(), *one as i64));
    let others = [("raw", RAW), ("record", SHAPE), ("text", TEXT), ("bytes", BYTES), ("reference", REFERENCE)]
        .map(|(word, code)| (word, code as i64));
    let cases = codes.chain(others).map(|(word, value)| Case { identity: None, name: word.into(), value, record: None });
    let holds = Enum { identity: None, name: "Holds".into(), tag: Number::U8, size: 1, align: 1, room: 1, cases: cases.collect() };
    let record = |name: &str, size: u64, align: u8, fields: Vec<Field>| {
        Shape::Record(Record { name: name.into(), size, align, fields, ..Record::default() })
    };
    let whole = Number::ALL.iter().filter(|one| one.of_whole(0).is_some() && **one != Number::Bool);
    let cases = [("smallest", 0)].into_iter().chain(whole.map(|one| (one.word(), *one as i64)));
    let cases = cases.map(|(word, value)| Case { identity: None, name: word.into(), value, record: None });
    let tag = Enum { name: "Tag".into(), cases: cases.collect(), ..holds.clone() };
    let holds = kinds.add_shape(Shape::Enum(holds)).unwrap();
    let tag = kinds.add_shape(Shape::Enum(tag)).unwrap();
    let mut add = |shape: Shape| Reads::Shape(kinds.add_shape(shape).unwrap());

    let of_record = add(record(
        "Record",
        16,
        8,
        vec![
            defaults(number("size", Number::U64, 0), 0),
            defaults(number("align", Number::U8, 8), 0),
            defaults(number("atomic", Number::Bool, 9), 0),
            defaults(number("partial", Number::Bool, 10), 0),
            text(),
        ],
    ));
    let of_enum = add(record(
        "Enum",
        24,
        8,
        vec![
            defaults(number("size", Number::U64, 0), 0),
            defaults(number("room", Number::U64, 8), 0),
            defaults(number("align", Number::U8, 16), 0),
            defaults(Field::new("tag", Type::Shape(tag), 17), 0),
            text(),
        ],
    ));
    let of_field = add(record(
        "Field",
        40,
        8,
        vec![
            defaults(number("offset", Number::I64, 0), -1),
            defaults(number("count", Number::U64, 8), 1),
            defaults(number("raw", Number::U64, 16), 0),
            defaults(number("number", Number::I64, 24), -1),
            Field::new("holds", Type::Shape(holds), 32),
            defaults(number("lists", Number::U8, 33), 0),
            defaults(number("body", Number::Bool, 34), 0),
            defaults(number("normalised", Number::Bool, 35), 0),
            defaults(number("required", Number::Bool, 36), 0),
            defaults(number("deprecated", Number::Bool, 37), 0),
            defaults(number("apart", Number::Bool, 38), 0),
            text(),
        ],
    ));
    let of_case = add(record("Case", 8, 8, vec![number("value", Number::I64, 0), text()]));
    let says = ["ordered", "editor_only", "single"].iter().zip(0..);
    let says = says.map(|(name, at)| defaults(number(name, Number::Bool, at), 0)).chain([text()]).collect();
    let of_kind = add(record("Kind", 3, 1, says));
    let only = |holds| record("", 0, 1, vec![Field::body("", holds)]);
    let (words, bytes) = (add(only(Type::Text)), add(only(Type::Bytes)));
    let raw = |name: &str, size, at| Field::new(name, Type::Raw(size), at);
    let address = vec![raw("source", 16, 0), raw("state", 32, 16), Field::body("locator", Type::Text)];
    let of_dependency = add(record("Dependency", 48, 1, address));
    let of_external = add(record("External", 8, 8, vec![number("node", Number::U64, 0)]));
    let empty = add(record("", 0, 1, Vec::new()));

    for (number, name, facts, reads) in [
        (RECORD, "record", facts::ORDERED, of_record),
        (ENUM, "enum", facts::ORDERED, of_enum),
        (FIELD, "field", 0, of_field),
        (CASE, "case", facts::ORDERED, of_case),
        (KIND, "kind", 0, of_kind),
        (RELATION, "relation", 0, words),
        (NOTE, "note", facts::SINGLE, words),
        (UNIT, "unit", facts::SINGLE, words),
        (DEFAULT, "default", facts::SINGLE, bytes),
        (MIN, "min", facts::SINGLE, bytes),
        (MAX, "max", facts::SINGLE, bytes),
        (DEPENDENCY, "dependency", 0, of_dependency),
        (EXTERNAL, "external", 0, of_external),
    ] {
        let kind = kinds.use_kind(Identity::new(LIBRARY, number), name);
        kinds.describe(kind, facts, reads);
    }
    for (number, name) in [(HOLDS, "holds"), (SIDE, "side"), (OF, "of"), (BUILT_FROM, "built from")] {
        let relation = kinds.use_relation(Identity::new(LIBRARY, number), name);
        kinds.describe_relation(relation, empty);
    }
    kinds
}

/// Where they are among the kinds of one source.
pub struct Own(Adopted);

impl Own {
    /// Adds those a source lacks.
    pub fn of(kinds: &mut Kinds) -> Own {
        Own(kinds.adopt(&self::kinds()))
    }

    pub fn kind(&self, number: u64) -> Kind {
        self.0.kinds[number as usize - 1]
    }

    pub fn relation(&self, number: u64) -> Relation {
        self.0.relations[number as usize - 1]
    }
}

/// Which of Supersource's own kinds a node has, or 0.
pub fn kind(source: &Source, id: Id) -> u64 {
    let identity = source.kind(id).map(|kind| source.kinds.kind(kind).identity);
    identity.filter(|one| one.library == LIBRARY).map_or(0, |one| one.number)
}

/// Every node that has one of Supersource's own kinds, the lowest id first.
pub fn all(source: &Source, number: u64) -> Vec<Id> {
    let Some(kind) = source.kinds.find(Identity::new(LIBRARY, number)) else { return Vec::new() };
    let mut all: Vec<Id> = source.of_kind(kind).collect();
    all.sort_unstable();
    all
}

/// What a node points at with one of Supersource's own relations, in order.
pub fn targets(source: &Source, id: Id, relation: u64) -> impl Iterator<Item = Id> + '_ {
    let identity = Identity::new(LIBRARY, relation);
    source.references(id).filter(move |one| source.kinds.relation(one.relation).identity == identity).map(|one| one.target)
}

/// The children of a node that have one of Supersource's own kinds.
pub fn children(source: &Source, id: Id, number: u64) -> impl Iterator<Item = Id> + '_ {
    source.children(id).filter(move |&child| kind(source, child) == number)
}
