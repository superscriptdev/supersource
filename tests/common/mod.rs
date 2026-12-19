//! What the tests share: numbers by chance, and a source kept by hand in plain lists to compare the real one with.
#![allow(dead_code)]

use std::collections::BTreeMap;
use supersource::kinds::shape::{Case, Enum, Field, Number, Record, Shape, Type, size_of};
use supersource::kinds::{Identity, Kinds, Reads, facts};
use supersource::records::lay_out;
use supersource::{Id, Kind, Payload, Relation, Source, SourceId};

pub struct Chance(u64);

impl Chance {
    pub fn new(start: u64) -> Self {
        Chance(start.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }

    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn up_to(&mut self, end: u64) -> u64 {
        ((self.next() as u128 * end as u128) >> 64) as u64
    }

    pub fn bytes(&mut self, count: usize) -> Vec<u8> {
        (0..count).map(|_| self.next() as u8).collect()
    }

    pub fn one<T: Copy>(&mut self, all: &[T]) -> T {
        all[self.up_to(all.len() as u64) as usize]
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Node {
    pub parent: Id,
    pub kind: u16,
    pub payload: Vec<u8>,
    pub children: Vec<Id>,
    pub links: Vec<(u16, Id, Vec<u8>)>,
}

/// Every node by its id, as the source should have it.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct ByHand(pub BTreeMap<Id, Node>, Vec<Id>);

impl ByHand {
    /// The nodes of a source, with their kinds and relations by the numbers `empty` gives them.
    pub fn of(source: &Source) -> ByHand {
        let first = empty(1).kinds;
        let kind = |kind: Kind| first.find(source.kinds.kind(kind).identity).map_or(100 + kind.0, |kind| kind.0);
        let relation = |one: Relation| first.find_relation(source.kinds.relation(one).identity).map_or(100 + one.0, |one| one.0);
        let nodes: BTreeMap<Id, Node> = source
            .walk(source.root())
            .map(|id| {
                let node = Node {
                    parent: source.parent(id),
                    kind: kind(source.kind(id).unwrap()),
                    payload: source.payload(id).to_vec().unwrap(),
                    children: source.children(id).collect(),
                    links: source.references(id).map(|r| (relation(r.relation), r.target, r.data.to_vec())).collect(),
                };
                (id, node)
            })
            .collect();
        let ids = nodes.keys().copied().collect();
        ByHand(nodes, ids)
    }

    /// A node that is there.
    fn any(&mut self, chance: &mut Chance) -> Id {
        loop {
            let at = chance.up_to(self.1.len() as u64) as usize;
            if self.0.contains_key(&self.1[at]) {
                return self.1[at];
            }
            self.1.swap_remove(at);
        }
    }

    fn is_larger_than(&self, id: Id, most: usize) -> bool {
        let (mut left, mut met) = (vec![id], 0);
        while let Some(id) = left.pop() {
            met += 1;
            if met > most {
                return true;
            }
            left.extend(&self.0[&id].children);
        }
        false
    }

    pub fn delete(&mut self, id: Id) {
        let node = self.0.remove(&id).unwrap();
        if let Some(parent) = self.0.get_mut(&node.parent) {
            parent.children.retain(|&child| child != id);
        }
        node.children.into_iter().for_each(|child| self.delete(child));
    }

    pub fn is_under(&self, mut id: Id, above: Id) -> bool {
        while id.is_some() {
            if id == above {
                return true;
            }
            id = self.0[&id].parent;
        }
        false
    }
}

pub const LIBRARY: SourceId = SourceId([0x5A; 16]);
pub const FOLDER: Kind = Kind(0);
pub const PLACE: Kind = Kind(1);
pub const BYTES: Kind = Kind(2);
pub const TAG: Kind = Kind(3);

/// A source with a root, a folder called `root`, and kinds of each sort: text, a record, bytes nothing is said of, and none.
pub fn empty(id: u8) -> Source {
    let mut source = Source::new(SourceId([id; 16]));
    let kinds = &mut source.kinds;
    let float = || Type::Number(Number::F32);
    let text = kinds
        .add_shape(Shape::Record(Record { align: 1, fields: vec![Field::body("", Type::Text)], ..Record::default() }))
        .unwrap();
    let fields = ["x", "y", "z"].iter().zip([0, 4, 8]).map(|(name, at)| Field::new(name, float(), at)).collect();
    let place =
        kinds.add_shape(Shape::Record(Record { size: 12, align: 4, fields, name: "Place".into(), ..Record::default() })).unwrap();
    let none = kinds.add_shape(Shape::Record(Record { align: 1, ..Record::default() })).unwrap();
    for (word, says, reads) in [
        ("folder", facts::ORDERED, Reads::Shape(text)),
        ("place", facts::SINGLE, Reads::Shape(place)),
        ("bytes", 0, Reads::Unknown),
        ("tag", 0, Reads::Shape(none)),
    ] {
        let kind = kinds.use_kind(Identity::made(LIBRARY, word), word);
        kinds.describe(kind, says, reads);
    }
    for word in ["about", "uses"] {
        let relation = kinds.use_relation(Identity::made(LIBRARY, word), word);
        kinds.describe_relation(relation, if word == "about" { Reads::Unknown } else { Reads::Shape(none) });
    }
    source.add_root(FOLDER, b"root").unwrap();
    source
}

fn payload(kind: Kind, chance: &mut Chance) -> Vec<u8> {
    match kind {
        FOLDER => (0..chance.up_to(20)).map(|_| b'a' + chance.up_to(26) as u8).collect(),
        PLACE => chance.bytes(12),
        BYTES => {
            let length = match chance.up_to(60) {
                0 => 70_000 + chance.up_to(3_000_000),
                1..5 => chance.up_to(60_000),
                _ => chance.up_to(50),
            };
            chance.bytes(length as usize)
        }
        _ => Vec::new(),
    }
}

/// Makes edits by chance to a source and to the one kept by hand, which say the same after each.
pub fn edit(source: &mut Source, hand: &mut ByHand, chance: &mut Chance, times: usize) {
    let here = source.kinds.adopt(&empty(1).kinds);
    for _ in 0..times {
        let id = hand.any(chance);
        let kind = chance.one(&[FOLDER, FOLDER, PLACE, BYTES, TAG]);
        match chance.up_to(24) {
            0 if id != source.root() && !hand.is_larger_than(id, 30) => {
                source.delete(id).unwrap();
                hand.delete(id);
            }
            1..3 if id != source.root() => {
                let to = hand.any(chance);
                let place = chance.up_to(6) as usize;
                if hand.is_under(to, id) {
                    assert!(source.move_to(id, to, place).is_err());
                    continue;
                }
                source.move_to(id, to, place).unwrap();
                let before = hand.0[&id].parent;
                hand.0.get_mut(&before).unwrap().children.retain(|&child| child != id);
                let under = &mut hand.0.get_mut(&to).unwrap().children;
                under.insert(place.min(under.len()), id);
                hand.0.get_mut(&id).unwrap().parent = to;
            }
            3..6 => {
                let payload = payload(Kind(hand.0[&id].kind), chance);
                source.set_payload(id, &payload).unwrap();
                hand.0.get_mut(&id).unwrap().payload = payload;
            }
            6..8 => {
                let bytes = &mut hand.0.get_mut(&id).unwrap().payload;
                let at = chance.up_to(bytes.len() as u64 + 1);
                let count = chance.up_to((bytes.len() as u64 - at).min(40) + 1);
                let length = chance.up_to(30) as usize;
                let new = if chance.up_to(2) == 0 { chance.bytes(count as usize) } else { chance.bytes(length) };
                source.splice(id, at, count, &new).unwrap();
                bytes.splice(at as usize..(at + count) as usize, new);
            }
            8..11 => {
                let target = match chance.up_to(5) {
                    0 => Id::NONE,
                    1 => Id::new(chance.up_to(source.next_id())),
                    _ => hand.any(chance),
                };
                let length = if chance.up_to(2) == 0 { 0 } else { chance.up_to(20) as usize };
                let (relation, place, data) = (chance.up_to(2) as u16, chance.up_to(4) as usize, chance.bytes(length));
                source.connect(id, place, here.relations[relation as usize], target, &data).unwrap();
                let links = &mut hand.0.get_mut(&id).unwrap().links;
                links.insert(place.min(links.len()), (relation, target, data));
            }
            11 if !hand.0[&id].links.is_empty() => {
                let links = &mut hand.0.get_mut(&id).unwrap().links;
                let place = chance.up_to(links.len() as u64) as usize;
                links.remove(place);
                source.disconnect(id, place).unwrap();
            }
            12 => {
                source.retype(id, here.kinds[kind.0 as usize]).unwrap();
                hand.0.get_mut(&id).unwrap().kind = kind.0;
            }
            _ => {
                let (payload, place) = (payload(kind, chance), chance.up_to(9) as usize);
                let number = here.kinds[kind.0 as usize];
                let new = if chance.up_to(30) == 0 {
                    let id = Id::new(source.next_id() + chance.up_to(1 << 40));
                    source.add_as(id, hand.any(chance), place, number, &payload).unwrap()
                } else {
                    source.add(id, place, number, &payload).unwrap()
                };
                let parent = source.parent(new);
                let under = &mut hand.0.get_mut(&parent).unwrap().children;
                under.insert(place.min(under.len()), new);
                hand.0.insert(new, Node { parent, kind: kind.0, payload, children: Vec::new(), links: Vec::new() });
                hand.1.push(new);
            }
        }
    }
}

/// A source of about this many nodes, with the one kept by hand.
pub fn made(nodes: usize, chance: &mut Chance) -> (Source, ByHand) {
    let mut source = empty(1);
    let mut hand = ByHand::of(&source);
    while hand.0.len() < nodes {
        edit(&mut source, &mut hand, chance, nodes / 4 + 1);
    }
    (source, hand)
}

pub fn same(source: &Source, hand: &ByHand) {
    let real = ByHand::of(source);
    assert_eq!(source.len(), hand.0.len());
    for (id, node) in &hand.0 {
        let one = &real.0[id];
        assert!(one == node, "{id} is {:?} and should be {:?}", short(one), short(node));
    }
}

fn short(node: &Node) -> (Id, u16, usize, &Vec<Id>, usize) {
    (node.parent, node.kind, node.payload.len(), &node.children, node.links.len())
}

pub fn is_small(payload: Payload) -> bool {
    matches!(payload, Payload::Small(_))
}

/// A list of shapes of every sort, each naming some before it.
pub fn shapes(chance: &mut Chance) -> Kinds {
    let mut kinds = Kinds::default();
    for at in 0..2 + chance.up_to(8) {
        let name = |one: u64| format!("{}{one}", ["size", "turn", "colour"][one as usize % 3]);
        let holds = |chance: &mut Chance| match chance.up_to(9) {
            0..5 => Type::Number(chance.one(&Number::ALL)),
            5 => Type::Raw(1 + chance.up_to(9)),
            6 if chance.up_to(2) == 0 => Type::Reference,
            6 => Type::Text,
            7 if at > 0 => Type::List(Box::new(Type::Shape(chance.up_to(at) as u32))),
            8 if at > 0 => Type::Shape(chance.up_to(at) as u32),
            _ => Type::List(Box::new(Type::Number(chance.one(&Number::ALL)))),
        };
        let mut record =
            Record { name: name(at), atomic: chance.up_to(4) == 0, partial: chance.up_to(4) == 0, ..Record::default() };
        for one in 0..chance.up_to(7) {
            let mut field = Field::new(&name(one), holds(chance), 0);
            let size = size_of(&field.holds, kinds.shapes());
            field.apart = size.is_none() && matches!(field.holds, Type::Shape(_)) || chance.up_to(12) == 0;
            let size = size.filter(|_| !field.apart);
            if size.is_some() && chance.up_to(5) == 0 {
                field.count = 1 + chance.up_to(4);
            }
            let item = if let Type::List(item) = &field.holds { size_of(item, kinds.shapes()) } else { None };
            let can_end = field.holds == Type::Text || item.is_some_and(|size| size > 0);
            field.body = can_end && !field.apart && !record.fields.iter().any(|field| field.body);
            field.apart &= !field.is_reference();
            let says = &mut field.says;
            says.normalised = chance.up_to(9) == 0;
            says.required = chance.up_to(9) == 0;
            says.deprecated = chance.up_to(9) == 0;
            says.unit = (chance.up_to(5) == 0).then(|| "metres".into());
            says.note = (chance.up_to(5) == 0).then(|| "How far it reaches.".into());
            says.number = (chance.up_to(5) == 0).then(|| chance.up_to(1 << 40));
            // The one kind that the list ends up with.
            says.to = (field.holds == Type::Reference && chance.up_to(2) == 0).then(|| Identity::new(SourceId([5; 16]), 1));
            if let Some(size) = size {
                says.default = (chance.up_to(5) == 0).then(|| chance.bytes((size * field.count) as usize));
                says.min = (chance.up_to(5) == 0).then(|| chance.bytes(size as usize));
            }
            if one > 1 && field.body && item.is_some() {
                says.sides = vec![1, 0];
            }
            record.fields.push(field);
        }
        lay_out(&mut record, kinds.shapes(), &|_| None);
        if chance.up_to(4) == 0 {
            // One for another program's bytes, with each field after the one before and a gap.
            let mut next = record.mask() + 3;
            for field in &mut record.fields {
                if let Some(size) = field.in_place(kinds.shapes()) {
                    (field.offset, next) = (next, next + size * field.count);
                }
            }
            (record.size, record.align) = (next + 5, 1);
        }
        kinds.add_shape(Shape::Record(record)).unwrap();
    }
    let values = |count: u64, chance: &mut Chance| -> Vec<i64> {
        let first = chance.up_to(500) as i64 - 250;
        (0..count as i64).map(|at| first + at * 3).collect()
    };
    let cases = values(1 + chance.up_to(5), chance).into_iter().enumerate();
    let cases: Vec<Case> =
        cases.map(|(at, value)| Case { identity: None, name: format!("case {at}"), value, record: None }).collect();
    let mut enum_ = Enum { identity: None, name: "Side".into(), tag: Number::I32, size: 4, align: 4, room: 4, cases };
    if chance.up_to(2) == 0 {
        let fields = vec![Field::new("left", Type::Number(Number::F64), 0)];
        let of_case = Record { size: 8, align: 8, fields, name: "case 0".into(), ..Record::default() };
        enum_.cases[0].record = Some(kinds.add_shape(Shape::Record(of_case)).unwrap());
        (enum_.size, enum_.align, enum_.room) = (16, 8, 8);
    }
    let enum_ = kinds.add_shape(Shape::Enum(enum_)).unwrap();
    let kind = kinds.use_kind(Identity::new(SourceId([5; 16]), 1), "side");
    kinds.describe(kind, facts::SINGLE, Reads::Shape(enum_));
    let relation = kinds.use_relation(Identity::new(SourceId([5; 16]), 2), "to");
    kinds.describe_relation(relation, Reads::Shape(0));
    kinds
}
