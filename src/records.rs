//! Records that a source declares as nodes. One declaration says what a record is for a payload, for memory, for a message and for
//! another program's file, and it has what every node has: a lasting identity, notes, a history and things that point at it.
//!
//! [`declare`] makes the shapes and the kinds that some nodes declare, and [`write`] makes the nodes that declare some shapes.

use crate::change::{Made, between};
use crate::kinds::shape::{Case, Enum, Field, Number, Record, Says, Shape, ShapeError, Type, check, size_of};
use crate::kinds::{Identity, Kind, Kinds, Of, Reads, Relation, facts};
use crate::own::{self, Own};
use crate::source::{Held, Refused};
use crate::{Id, Source, external};
use std::collections::{HashMap, HashSet};

/// What a source declares.
#[derive(Clone, Default)]
pub struct Declared {
    pub kinds: Kinds,
    /// Where the shape of each record and enum is in the list of those kinds, by its node.
    pub shapes: HashMap<Id, u32>,
}

/// Why a declaration can't be what it says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Fault {
    pub node: Id,
    pub why: String,
}

/// How many records may lie in each other.
const DEEPEST: usize = 100;

/// Where the fields of a record lie: each at a multiple of what it aligns to, in their order, after the bits that say which are
/// set. `given` says where for those that lie somewhere else. The record is as long as a multiple of the most they align to.
pub fn lay_out(record: &mut Record, shapes: &[Shape], given: &dyn Fn(usize) -> Option<u64>) {
    let mut at = record.mask();
    let (mut end, mut most) = (at, 1);
    for (place, field) in record.fields.iter_mut().enumerate() {
        let align = align_of(&field.holds, shapes);
        let size = field.in_place(shapes);
        if field.body || size.is_some() {
            most = most.max(align);
        }
        let Some(size) = size else { continue };
        field.offset = given(place).or_else(|| at.checked_next_multiple_of(align)).unwrap_or(u64::MAX);
        at = field.offset.saturating_add(size.saturating_mul(field.count));
        end = end.max(at);
    }
    record.size = end.checked_next_multiple_of(most).unwrap_or(u64::MAX);
    record.align = most as u8;
}

fn align_of(holds: &Type, shapes: &[Shape]) -> u64 {
    match holds {
        Type::Number(number) => number.size(),
        Type::Shape(at) => match shapes.get(*at as usize) {
            Some(Shape::Record(record)) => record.align.max(1) as u64,
            Some(Shape::Enum(enum_)) => enum_.align.max(1) as u64,
            None => 1,
        },
        Type::List(item) => align_of(item, shapes),
        Type::Raw(_) | Type::Text | Type::Bytes | Type::Reference => 1,
    }
}

/// The smallest type of number that has every value.
fn smallest(values: impl Iterator<Item = i64> + Clone) -> Number {
    let fits = |number: &&Number| values.clone().all(|value| number.of_whole(value as i128).is_some());
    let all = [Number::U8, Number::I8, Number::U16, Number::I16, Number::U32, Number::I32, Number::I64];
    *all.iter().find(fits).unwrap_or(&Number::I64)
}

/// Lays an enum out: its tag, then room for the largest of its cases.
fn lay_out_enum(enum_: &mut Enum, shapes: &[Shape]) {
    let records = || enum_.cases.iter().filter_map(|case| case.record).map(|at| &shapes[at as usize]);
    let align = records().map(|shape| if let Shape::Record(record) = shape { record.align as u64 } else { 1 }).max();
    let most = align.unwrap_or(1).max(enum_.tag.size());
    let largest = records().map(Shape::size).max().unwrap_or(0);
    enum_.room = if largest > 0 { enum_.tag.size().next_multiple_of(most) } else { enum_.tag.size() };
    enum_.size = enum_.room.saturating_add(largest).checked_next_multiple_of(most).unwrap_or(u64::MAX);
    enum_.align = most as u8;
}

/// The shapes and the kinds that the nodes of a source declare, with each kind, field and case under the identity of its node. A
/// record of another source is found in `libraries`. When anything is wrong, every fault is answered and nothing else.
pub fn declare(source: &Source, libraries: &[&Declared]) -> Result<Declared, Vec<Fault>> {
    let mut reader = Declaring {
        source,
        libraries,
        into: Declared::default(),
        outside: HashMap::new(),
        place: HashMap::new(),
        order: Vec::new(),
        on_the_way: Vec::new(),
        open: HashSet::new(),
        alone: Vec::new(),
        faults: Vec::new(),
    };
    let nodes: Vec<Id> = source.walk(source.root()).collect();
    reader.find_open(&nodes);
    for &id in &nodes {
        if matches!(own::kind(source, id), own::RECORD | own::ENUM) {
            reader.visit(id);
        }
    }
    reader.shapes();
    if reader.faults.is_empty() {
        nodes.iter().for_each(|&id| reader.kind(id));
        reader.fields_apart();
    }
    let mut faults = Vec::new();
    for fault in reader.faults {
        if !faults.contains(&fault) {
            faults.push(fault);
        }
    }
    if faults.is_empty() { Ok(reader.into) } else { Err(faults) }
}

struct Declaring<'a> {
    source: &'a Source,
    libraries: &'a [&'a Declared],
    into: Declared,
    /// The shapes of other sources that are named here, by the node that stands for each.
    outside: HashMap<Id, u32>,
    /// Each record, enum and case with fields of this source, by its place in `order`.
    place: HashMap<Id, u32>,
    /// Each after those that lie in it.
    order: Vec<Id>,
    on_the_way: Vec<Id>,
    /// The records and enums that have fields which are not in their bytes, so one of them lies in no other.
    open: HashSet<Id>,
    /// The shape of a node that holds one value of a type, for the fields that are nodes of their own.
    alone: Vec<(Type, u32)>,
    faults: Vec<Fault>,
}

/// A field's payload.
struct FieldSays {
    offset: i64,
    count: u64,
    raw: u64,
    number: i64,
    holds: u8,
    lists: u8,
    body: bool,
    normalised: bool,
    required: bool,
    deprecated: bool,
    apart: bool,
    name: String,
}

fn field_of(bytes: &[u8]) -> Option<FieldSays> {
    let (head, name) = bytes.split_at_checked(40)?;
    let number = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap());
    Some(FieldSays {
        offset: number(0) as i64,
        count: number(8),
        raw: number(16),
        number: number(24) as i64,
        holds: head[32],
        lists: head[33],
        body: head[34] != 0,
        normalised: head[35] != 0,
        required: head[36] != 0,
        deprecated: head[37] != 0,
        apart: head[38] != 0,
        name: String::from_utf8(name.to_vec()).ok()?,
    })
}

impl Declaring<'_> {
    fn fault(&mut self, node: Id, why: impl Into<String>) {
        self.faults.push(Fault { node, why: why.into() });
    }

    fn bytes(&self, id: Id) -> Vec<u8> {
        self.source.payload(id).to_vec().unwrap_or_default()
    }

    fn text(&self, id: Id, after: usize) -> String {
        let bytes = self.bytes(id);
        String::from_utf8_lossy(bytes.get(after..).unwrap_or_default()).into_owned()
    }

    /// The node whose fields, kinds and cases `id` holds, which stands for itself or for one of another source.
    fn held_by(&mut self, id: Id) -> Option<Id> {
        let target = own::targets(self.source, id, own::HOLDS).next()?;
        if target.is_none() {
            self.fault(id, "what it holds is not said yet");
            return None;
        }
        if self.source.held(target) != Held::Here {
            self.fault(id, format!("it holds {target}, which is gone"));
            return None;
        }
        match own::kind(self.source, target) {
            own::RECORD | own::ENUM => Some(target),
            own::EXTERNAL => self.outside(id, target).then_some(target),
            _ => {
                self.fault(id, format!("it holds {target}, which is no record and no enum"));
                None
            }
        }
    }

    /// Finds a shape that another source declares.
    fn outside(&mut self, whose: Id, stand: Id) -> bool {
        if self.outside.contains_key(&stand) {
            return true;
        }
        let found = external::read(self.source, stand).map(|there| Identity::new(there.source, there.node.number()));
        let in_library = |library: &&Declared| {
            let shapes = library.kinds.shapes().iter();
            shapes.map(Shape::identity).position(|identity| identity.is_some() && identity == found)
        };
        let shape = self.libraries.iter().find_map(|library| Some((library, in_library(library)?)));
        let Some((library, at)) = shape else {
            self.fault(whose, "it holds a record of another source, which is not there");
            return false;
        };
        let Reads::Shape(at) = self.into.kinds.adopt_reads(&library.kinds, Reads::Shape(at as u32)) else { unreachable!() };
        self.outside.insert(stand, at);
        true
    }

    /// Puts a record or an enum in the order, after everything that lies flat in it.
    fn visit(&mut self, id: Id) {
        if self.place.contains_key(&id) || self.outside.contains_key(&id) {
            return;
        }
        if self.on_the_way.contains(&id) {
            return self.fault(id, "it lies inside itself. A list of it can, since that is nodes of their own");
        }
        if self.on_the_way.len() == DEEPEST {
            return self.fault(id, format!("more than {DEEPEST} records lie in each other"));
        }
        self.on_the_way.push(id);
        let mut holders = vec![id];
        if own::kind(self.source, id) == own::ENUM {
            holders = own::children(self.source, id, own::CASE).collect();
        } else if let Some(first) = self.begins_with(id) {
            self.visit(first);
        }
        for &holder in &holders {
            for field in own::children(self.source, holder, own::FIELD).collect::<Vec<_>>() {
                let says = field_of(&self.bytes(field));
                let Some(says) = says.filter(|says| says.holds == own::SHAPE && (says.lists == 0 || says.body)) else { continue };
                let Some(target) = self.held_by(field) else { continue };
                if says.body || !says.apart && !self.open.contains(&target) {
                    self.visit(target);
                }
            }
        }
        self.on_the_way.pop();
        for holder in holders {
            if holder != id && own::children(self.source, holder, own::FIELD).next().is_some() {
                self.put(holder);
            }
        }
        self.put(id);
    }

    /// The record whose fields a record has before its own.
    fn begins_with(&mut self, id: Id) -> Option<Id> {
        if own::kind(self.source, id) != own::RECORD || own::targets(self.source, id, own::HOLDS).next().is_none() {
            return None;
        }
        self.held_by(id)
    }

    fn put(&mut self, id: Id) {
        self.place.insert(id, self.order.len() as u32);
        self.order.push(id);
    }

    /// Finds the records that go on past their own bytes: those with a body or with a field that is a node, and each that has one
    /// of them as a field or begins with its fields.
    fn find_open(&mut self, nodes: &[Id]) {
        // Who is open when a record is.
        let mut with: HashMap<Id, Vec<Id>> = HashMap::new();
        let mut left = Vec::new();
        for &id in nodes {
            let what = own::kind(self.source, id);
            if what == own::RECORD
                && let Some(first) = own::targets(self.source, id, own::HOLDS).next()
            {
                with.entry(first).or_default().push(id);
            }
            let Some(says) = (what == own::FIELD).then(|| field_of(&self.bytes(id))).flatten() else { continue };
            let mut whose = self.source.parent(id);
            if own::kind(self.source, whose) == own::CASE {
                whose = self.source.parent(whose);
            }
            if says.holds != own::SHAPE || says.lists > 0 {
                let is_open =
                    says.body || says.apart || says.lists > 0 || matches!(says.holds, own::TEXT | own::BYTES | own::REFERENCE);
                left.extend(is_open.then_some(whose));
            } else if let Some(target) = own::targets(self.source, id, own::HOLDS).next() {
                with.entry(target).or_default().push(whose);
                left.extend((says.apart || says.body).then_some(whose));
                if own::kind(self.source, target) == own::EXTERNAL
                    && self.outside(id, target)
                    && size_of(&Type::Shape(self.outside[&target]), self.into.kinds.shapes()).is_none()
                {
                    left.push(target);
                }
            }
        }
        while let Some(id) = left.pop() {
            if self.open.insert(id) {
                left.extend(with.remove(&id).unwrap_or_default());
            }
        }
    }

    /// Whether a field holds a record that goes on past its own bytes, so it is a node of its own without saying so.
    fn is_open(&self, field: Id, says: &FieldSays) -> bool {
        let mut target = own::targets(self.source, field, own::HOLDS);
        says.holds == own::SHAPE && says.lists == 0 && !says.body && target.next().is_some_and(|target| self.open.contains(&target))
    }

    fn at(&self, id: Id) -> Option<u32> {
        let inside = self.place.get(&id).map(|at| at + self.into.kinds.shapes().len() as u32);
        self.outside.get(&id).copied().or(inside)
    }

    fn shapes(&mut self) {
        // Every record a list names is in the order too, so each has its place before the first shape is made.
        for id in self.order.clone() {
            for field in own::children(self.source, id, own::FIELD).collect::<Vec<_>>() {
                if field_of(&self.bytes(field)).is_some_and(|says| says.holds == own::SHAPE) {
                    self.held_by(field);
                }
            }
        }
        if !self.faults.is_empty() {
            return;
        }
        let mut shapes = self.into.kinds.shapes().to_vec();
        let all = shapes.len() + self.order.len();
        for id in self.order.clone() {
            let shape = match own::kind(self.source, id) {
                own::ENUM => self.enum_of(id, &shapes),
                _ => self.record(id, &shapes),
            };
            if let Err(why) = check(&shape, shapes.len(), &shapes, all) {
                self.fault(id, why.0);
            }
            self.into.shapes.insert(id, shapes.len() as u32);
            shapes.push(shape);
        }
        if self.faults.is_empty()
            && let Err(why) = self.into.kinds.set_shapes(shapes)
        {
            self.fault(self.source.root(), why.0);
        }
    }

    fn identity(&self, id: Id) -> Option<Identity> {
        Some(Identity::new(self.source.id, id.number()))
    }

    /// A record, or the fields of a case as one.
    fn record(&mut self, id: Id, shapes: &[Shape]) -> Shape {
        let mut record = Record::default();
        let bytes = self.bytes(id);
        let of_case = own::kind(self.source, id) == own::CASE;
        let (mut size, mut align) = (0, 0);
        if of_case {
            record.name = self.text(id, 8);
        } else if bytes.len() < 16 {
            self.fault(id, "it has no room for what a record says");
        } else {
            size = u64::from_le_bytes(bytes[..8].try_into().unwrap());
            align = bytes[8];
            (record.atomic, record.partial) = (bytes[9] != 0, bytes[10] != 0);
            (record.identity, record.name) = (self.identity(id), self.text(id, 16));
        }
        let fields: Vec<Id> = own::children(self.source, id, own::FIELD).collect();
        if let Some(first) = self.begins_with(id) {
            match self.at(first).and_then(|at| shapes.get(at as usize)) {
                Some(Shape::Record(first)) => record.fields = first.fields.clone(),
                _ => self.fault(id, "it begins with the fields of something that is no record"),
            }
        }
        let before = record.fields.len();
        let mut given = vec![-1; before];
        for &field in &fields {
            let Some(says) = field_of(&self.bytes(field)) else {
                self.fault(field, "it has no room for what a field says");
                continue;
            };
            let Some(holds) = self.holds(field, &says) else { continue };
            let value = |kind: u64| own::children(self.source, field, kind).next().map(|id| self.bytes(id));
            let words = |kind: u64| own::children(self.source, field, kind).next().map(|id| self.text(id, 0));
            let sides = own::targets(self.source, field, own::SIDE);
            let sides = sides.map(|side| (before + fields.iter().position(|&one| one == side).unwrap_or(fields.len())) as u32);
            given.push(says.offset);
            record.fields.push(Field {
                identity: self.identity(field),
                name: says.name.clone(),
                holds,
                offset: 0,
                count: says.count,
                body: says.body,
                apart: says.apart || self.is_open(field, &says),
                says: Says {
                    normalised: says.normalised,
                    default: value(own::DEFAULT),
                    min: value(own::MIN),
                    max: value(own::MAX),
                    sides: sides.collect(),
                    required: says.required,
                    deprecated: says.deprecated,
                    unit: words(own::UNIT),
                    note: words(own::NOTE),
                    number: u64::try_from(says.number).ok(),
                    to: if says.holds == own::REFERENCE { self.points_at(field) } else { None },
                },
            });
        }
        lay_out(&mut record, shapes, &|place| u64::try_from(given[place]).ok());
        if size > 0 {
            record.size = size;
        }
        if align > 0 {
            record.align = align;
        }
        Shape::Record(record)
    }

    fn holds(&mut self, field: Id, says: &FieldSays) -> Option<Type> {
        let mut holds = match says.holds {
            own::RAW => Type::Raw(says.raw),
            own::TEXT => Type::Text,
            own::BYTES => Type::Bytes,
            own::REFERENCE => Type::Reference,
            own::SHAPE => {
                let target = self.held_by(field)?;
                Type::Shape(self.at(target)?)
            }
            code => match Number::from_code(code) {
                Some(number) => Type::Number(number),
                None => {
                    self.fault(field, format!("it holds a type {code}, which there is none of"));
                    return None;
                }
            },
        };
        for _ in 0..says.lists {
            holds = Type::List(Box::new(holds));
        }
        Some(holds)
    }

    /// The kind that a reference field says it points at.
    fn points_at(&mut self, field: Id) -> Option<Identity> {
        let target = own::targets(self.source, field, own::HOLDS).next()?;
        match own::kind(self.source, target) {
            own::KIND => self.identity(target),
            own::EXTERNAL => external::read(self.source, target).map(|there| Identity::new(there.source, there.node.number())),
            _ => {
                self.fault(field, format!("it points at nodes of the kind {target}, which is no kind"));
                None
            }
        }
    }

    fn enum_of(&mut self, id: Id, shapes: &[Shape]) -> Shape {
        let bytes = self.bytes(id);
        let mut enum_ = Enum {
            identity: self.identity(id),
            name: self.text(id, 24),
            tag: Number::U8,
            size: 0,
            align: 1,
            room: 0,
            cases: Vec::new(),
        };
        if bytes.len() < 24 {
            self.fault(id, "it has no room for what an enum says");
            return Shape::Enum(enum_);
        }
        for case in own::children(self.source, id, own::CASE) {
            let bytes = self.bytes(case);
            let Some(value) = bytes.get(..8) else {
                self.fault(case, "it has no room for its value");
                continue;
            };
            enum_.cases.push(Case {
                identity: self.identity(case),
                name: self.text(case, 8),
                value: i64::from_le_bytes(value.try_into().unwrap()),
                record: self.at(case),
            });
        }
        let mut values: Vec<i64> = enum_.cases.iter().map(|case| case.value).collect();
        enum_.tag = Number::from_code(bytes[17]).unwrap_or_else(|| smallest(values.iter().copied()));
        values.sort_unstable();
        if values.windows(2).any(|two| two[0] == two[1]) {
            self.fault(id, "two of its cases have one value");
        }
        if values.iter().any(|&value| enum_.tag.of_whole(value as i128).is_none()) {
            self.fault(id, format!("a case has a value that {} has no place for", enum_.tag.word()));
        }
        lay_out_enum(&mut enum_, shapes);
        let size = u64::from_le_bytes(bytes[..8].try_into().unwrap());
        if size > 0 {
            (enum_.size, enum_.room) = (size, u64::from_le_bytes(bytes[8..16].try_into().unwrap()));
        }
        if bytes[16] > 0 {
            enum_.align = bytes[16];
        }
        Shape::Enum(enum_)
    }

    /// How a payload without bytes reads.
    fn nothing(&mut self) -> Reads {
        let empty = Shape::Record(Record { align: 1, ..Record::default() });
        let shapes = self.into.kinds.shapes();
        let there = shapes.iter().position(|shape| *shape == empty).map(|at| at as u32);
        Reads::Shape(there.unwrap_or_else(|| self.into.kinds.add_shape(empty).expect("a record without fields can be")))
    }

    /// Makes a kind of each field that is a node of its own, and a relation of each that is a reference.
    fn fields_apart(&mut self) {
        for id in self.order.clone() {
            let at = match self.into.shapes.get(&id) {
                Some(&at) if own::kind(self.source, id) != own::ENUM => at,
                _ => continue,
            };
            let references = self.into.kinds.reference_fields(Reads::Shape(at)).into_iter();
            let references: Vec<_> = references.filter_map(|field| Some((field.identity?, field.name.clone()))).collect();
            for (identity, name) in references {
                if self.into.kinds.relations().len() >= crate::kinds::MOST {
                    return self.fault(Id::new(identity.number), "there are more relations than one source has room for");
                }
                let nothing = self.nothing();
                let relation = self.into.kinds.use_relation(identity, &name);
                self.into.kinds.describe_relation(relation, nothing);
            }
            let fields: Vec<Field> = self.into.kinds.fields_apart(Reads::Shape(at)).into_iter().cloned().collect();
            for field in fields {
                let Some(name) = field.identity.filter(|name| self.into.kinds.find(*name).is_none()) else { continue };
                let is_many = field.is_many(self.into.kinds.shapes());
                let holds = match field.holds {
                    Type::List(item) if is_many => *item,
                    holds => holds,
                };
                if self.into.kinds.kinds().len() >= crate::kinds::MOST {
                    return self.fault(Id::new(name.number), "there are more kinds than one source has room for");
                }
                match self.alone(holds) {
                    Ok(at) => {
                        let kind = self.into.kinds.use_kind(name, &field.name);
                        self.into.kinds.describe(kind, if is_many { 0 } else { facts::SINGLE }, Reads::Shape(at));
                    }
                    Err(why) => self.fault(Id::new(name.number), why.0),
                }
            }
        }
    }

    /// The shape of a node that holds a value of a type and nothing else.
    fn alone(&mut self, holds: Type) -> Result<u32, ShapeError> {
        if let Type::Shape(at) = holds {
            return Ok(at);
        }
        if let Some((_, at)) = self.alone.iter().find(|(one, _)| *one == holds) {
            return Ok(*at);
        }
        let body = matches!(holds, Type::Text | Type::Bytes | Type::List(_));
        let mut record = Record { fields: vec![Field { body, ..Field::new("", holds.clone(), 0) }], ..Record::default() };
        lay_out(&mut record, self.into.kinds.shapes(), &|_| None);
        let at = self.into.kinds.add_shape(Shape::Record(record))?;
        self.alone.push((holds, at));
        Ok(at)
    }

    fn kind(&mut self, id: Id) {
        let what = own::kind(self.source, id);
        if what != own::KIND && what != own::RELATION {
            return;
        }
        let target = own::targets(self.source, id, own::HOLDS).next();
        let reads = match target {
            // One that holds nothing has no bytes, and one that waits for what it holds is told as it is.
            None => self.nothing(),
            Some(target) if target.is_none() => Reads::Unknown,
            Some(_) => {
                let target = self.held_by(id);
                let place = target.and_then(|target| self.outside.get(&target).or_else(|| self.into.shapes.get(&target)));
                place.map_or(Reads::Unknown, |&at| Reads::Shape(at))
            }
        };
        let identity = Identity::new(self.source.id, id.number());
        if self.into.kinds.kinds().len().max(self.into.kinds.relations().len()) >= crate::kinds::MOST {
            return self.fault(id, "there are more kinds than one source has room for");
        }
        if what == own::RELATION {
            let relation = self.into.kinds.use_relation(identity, &self.text(id, 0));
            return self.into.kinds.describe_relation(relation, reads);
        }
        let bytes = self.bytes(id);
        let Some(says) = bytes.get(..facts::EACH.len()) else {
            return self.fault(id, "it has no room for what a kind says");
        };
        let facts = facts::EACH.iter().zip(says).filter(|(_, says)| **says != 0).map(|(fact, _)| fact).sum();
        let kind = self.into.kinds.use_kind(identity, &self.text(id, facts::EACH.len()));
        self.into.kinds.describe(kind, facts, reads);
    }
}

/// Makes the kinds of a source what they are declared as now, with each payload and what each reference carries put into the new
/// shape. Answers the step it made. A value that has no place in the new shape is a fault, and nothing is changed then.
pub fn migrate(source: &mut Source, declared: &Declared) -> Result<Made, Vec<Fault>> {
    let root = source.root();
    let whole = |why: Refused| vec![Fault { node: root, why: why.0 }];
    if source.is_partly_read() {
        return Err(whole(Refused("chunks of the source are not read yet".into())));
    }
    let (mut after, mut faults) = (source.clone(), Vec::new());
    let kinds = (0..source.kinds.kinds().len() as u16).map(|at| Of::Kind(Kind(at)));
    let relations = (0..source.kinds.relations().len() as u16).map(|at| Of::Relation(Relation(at)));
    for of in kinds.chain(relations) {
        let was = source.kinds.about(of);
        let place = match of {
            Of::Kind(_) => declared.kinds.find(was.identity).map(Of::Kind),
            Of::Relation(_) => declared.kinds.find_relation(was.identity).map(Of::Relation),
        };
        let Some(now) = place.map(|of| declared.kinds.about(of)).filter(|now| !source.kinds.same(was, &declared.kinds, now)) else {
            continue;
        };
        let now = after.kinds.adopt_about(&declared.kinds, now);
        let (from, to) = (after.kinds.adopt_about(&source.kinds, was).reads, now.reads);
        // Bytes nobody could read before are taken to be what is declared now.
        let is_moved = from != Reads::Unknown && after.kinds.layout_of(from) != after.kinds.layout_of(to);
        let kinds = after.kinds.clone();
        let mut convert = |node: Id, bytes: &[u8]| {
            let made = kinds.convert(from, to, bytes);
            if made.is_none() {
                faults.push(Fault { node, why: format!("what it says by `{}` has no place in the new record", was.name) });
            }
            made
        };
        match of {
            _ if !is_moved => {}
            Of::Kind(kind) => {
                for id in source.of_kind(kind).filter(|&id| !source.payload(id).is_empty()) {
                    let bytes = source.payload(id).to_vec().map_err(|lost| whole(Refused(lost.to_string())))?;
                    if let Some(bytes) = convert(id, &bytes) {
                        after.set_payload(id, &bytes).map_err(whole)?;
                    }
                }
            }
            Of::Relation(relation) => {
                for id in source.walk(root) {
                    for (place, one) in source.references(id).enumerate() {
                        if one.relation != relation || one.target.is_none() || one.data.is_empty() {
                            continue;
                        }
                        if let Some(data) = convert(id, one.data) {
                            after.disconnect(id, place).map_err(whole)?;
                            after.connect(id, place, relation, one.target, &data).map_err(whole)?;
                        }
                    }
                }
            }
        }
        after.say(of, &now.name, now.facts, now.reads);
    }
    if !faults.is_empty() {
        return Err(faults);
    }
    between(source, &after).and_then(|step| step.make(source)).map_err(whole)
}

/// Makes nodes under `parent` that declare every shape, kind and relation of a list, and answers the node of each shape that has
/// one. The fields of a case are the case's own, so the record they are in has none. A reference to nodes of a kind that the list
/// lacks is declared as one to any node.
pub fn write(source: &mut Source, parent: Id, kinds: &Kinds) -> Result<Vec<Id>, Refused> {
    let own = Own::of(&mut source.kinds);
    let shapes = kinds.shapes();
    let mut of_case = vec![false; shapes.len()];
    for shape in shapes {
        if let Shape::Enum(enum_) = shape {
            enum_.cases.iter().filter_map(|case| case.record).for_each(|at| of_case[at as usize] = true);
        }
    }
    let records = shapes.iter().filter_map(|shape| if let Shape::Record(record) = shape { Some(record) } else { None });
    let is_field: HashSet<Identity> = records.flat_map(|record| &record.fields).filter_map(|field| field.identity).collect();
    let mut nodes = vec![Id::NONE; shapes.len()];
    let mut pointing = Vec::new();
    for (at, shape) in shapes.iter().enumerate().filter(|&(at, _)| !of_case[at]) {
        nodes[at] = match shape {
            Shape::Record(record) => {
                let mut laid = record.clone();
                lay_out(&mut laid, shapes, &|place| Some(record.fields[place].offset));
                let is_by_rule = laid.size == record.size;
                let size = if is_by_rule { 0 } else { record.size };
                let align = if laid.align == record.align { 0 } else { record.align };
                let says = [align, record.atomic as u8, record.partial as u8, 0, 0, 0, 0, 0];
                let payload = [&size.to_le_bytes()[..], &says, record.name.as_bytes()].concat();
                source.add_last(parent, own.kind(own::RECORD), &payload)?
            }
            Shape::Enum(enum_) => {
                let mut laid = enum_.clone();
                lay_out_enum(&mut laid, shapes);
                let is_by_rule = (laid.size, laid.room) == (enum_.size, enum_.room);
                let (size, room) = if is_by_rule { (0, 0) } else { (enum_.size, enum_.room) };
                let align = if laid.align == enum_.align { 0 } else { enum_.align };
                let tag = enum_.tag as u8;
                let says = [align, tag, 0, 0, 0, 0, 0, 0];
                let payload = [&size.to_le_bytes()[..], &room.to_le_bytes(), &says, enum_.name.as_bytes()].concat();
                source.add_last(parent, own.kind(own::ENUM), &payload)?
            }
        };
    }
    for (at, shape) in shapes.iter().enumerate().filter(|&(at, _)| !of_case[at]) {
        match shape {
            Shape::Record(record) => write_fields(source, &own, nodes[at], record, shapes, &nodes, &mut pointing)?,
            Shape::Enum(enum_) => {
                for case in &enum_.cases {
                    let payload = [&case.value.to_le_bytes()[..], case.name.as_bytes()].concat();
                    let node = source.add_last(nodes[at], own.kind(own::CASE), &payload)?;
                    if let Some(Shape::Record(record)) = case.record.map(|at| &shapes[at as usize]) {
                        write_fields(source, &own, node, record, shapes, &nodes, &mut pointing)?;
                    }
                }
            }
        }
    }
    let kinds_here = (0..kinds.kinds().len() as u16).map(|at| Of::Kind(crate::Kind(at)));
    let relations = (0..kinds.relations().len() as u16).map(|at| Of::Relation(crate::Relation(at)));
    let mut kind_of: HashMap<Identity, Id> = HashMap::new();
    for of in kinds_here.chain(relations) {
        let about = kinds.about(of);
        // A field is a kind or a relation already.
        if is_field.contains(&about.identity) {
            continue;
        }
        let node = if let Of::Kind(_) = of {
            let says = facts::EACH.map(|fact| (about.facts & fact != 0) as u8);
            source.add_last(parent, own.kind(own::KIND), &[&says[..], about.name.as_bytes()].concat())?
        } else {
            source.add_last(parent, own.kind(own::RELATION), about.name.as_bytes())?
        };
        let target = if let Reads::Shape(at) = about.reads { nodes[at as usize] } else { Id::NONE };
        source.connect(node, 0, own.relation(own::HOLDS), target, &[])?;
        if let Of::Kind(_) = of {
            kind_of.insert(about.identity, node);
        }
    }
    for (field, to) in pointing {
        if let Some(&kind) = kind_of.get(&to) {
            source.connect(field, 0, own.relation(own::HOLDS), kind, &[])?;
        }
    }
    Ok(nodes)
}

fn write_fields(
    source: &mut Source,
    own: &Own,
    parent: Id,
    record: &Record,
    shapes: &[Shape],
    nodes: &[Id],
    pointing: &mut Vec<(Id, Identity)>,
) -> Result<(), Refused> {
    // Where a field lies is said when the rule would put it elsewhere, and those after it follow it then.
    let mut given: Vec<Option<u64>> = vec![None; record.fields.len()];
    let mut laid = record.clone();
    loop {
        lay_out(&mut laid, shapes, &|place| given[place]);
        let mut pairs = record.fields.iter().zip(&laid.fields);
        let Some(place) = pairs.position(|(field, laid)| !field.body && field.offset != laid.offset) else { break };
        given[place] = Some(record.fields[place].offset);
    }
    let mut made = Vec::new();
    for (field, given) in record.fields.iter().zip(given) {
        let (mut holds, mut lists) = (&field.holds, 0u8);
        while let Type::List(item) = holds {
            (holds, lists) = (item, lists + 1);
        }
        let (code, raw, target) = match holds {
            Type::Number(number) => (*number as u8, 0, None),
            Type::Raw(size) => (own::RAW, *size, None),
            Type::Shape(at) => (own::SHAPE, 0, Some(nodes[*at as usize])),
            Type::Text => (own::TEXT, 0, None),
            Type::Bytes => (own::BYTES, 0, None),
            Type::Reference => (own::REFERENCE, 0, None),
            Type::List(_) => unreachable!("every list was taken off"),
        };
        let says = &field.says;
        let offset = given.map_or(-1, |offset| offset as i64);
        let other = says.number.map_or(-1, |number| number as i64);
        let bits = [field.body, says.normalised, says.required, says.deprecated, field.apart].map(|says| says as u8);
        let mut payload = Vec::with_capacity(40 + field.name.len());
        for number in [offset as u64, field.count, raw, other as u64] {
            payload.extend_from_slice(&number.to_le_bytes());
        }
        payload.extend_from_slice(&[code, lists]);
        payload.extend_from_slice(&bits);
        payload.push(0);
        payload.extend_from_slice(field.name.as_bytes());
        let node = source.add_last(parent, own.kind(own::FIELD), &payload)?;
        if let Some(target) = target {
            source.connect(node, 0, own.relation(own::HOLDS), target, &[])?;
        }
        pointing.extend(says.to.map(|to| (node, to)));
        let values = [(own::DEFAULT, &says.default), (own::MIN, &says.min), (own::MAX, &says.max)];
        let words = [(own::UNIT, &says.unit), (own::NOTE, &says.note)];
        for (kind, value) in values {
            value.as_ref().map(|value| source.add_last(node, own.kind(kind), value)).transpose()?;
        }
        for (kind, text) in words {
            text.as_ref().map(|text| source.add_last(node, own.kind(kind), text.as_bytes())).transpose()?;
        }
        made.push(node);
    }
    for (field, &node) in record.fields.iter().zip(&made) {
        for &side in &field.says.sides {
            source.connect(node, usize::MAX, own.relation(own::SIDE), made[side as usize], &[])?;
        }
    }
    Ok(())
}
