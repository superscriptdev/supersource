//! Whether a source holds what its kinds say it does. A file and an edit refuse none of this, since a source that is being worked on
//! may be short of a lot. Each finding names the node it is about, and what to make of it is the caller's.

use crate::kinds::shape::{Field, Number, Record, Shape, Type, size_of};
use crate::kinds::{Identity, Kinds, Reads, Relation, facts};
use crate::source::{CHUNK, Held, Lost};
use crate::{Id, Payload, Source, external, own};
use std::borrow::Cow;
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum What {
    /// A reference to a node that is gone.
    Dangling,
    /// A reference that has no target yet.
    Unbound,
    /// Nobody says how the payload reads.
    Unknown,
    /// The payload is not what its kind says.
    Payload,
    /// What a reference carries is not what its relation says.
    Data,
    /// A node has two of something it may have one of.
    Twice,
    /// Something is not there that has to be.
    Missing,
    /// A field points at a node of another kind than it says.
    Target,
    /// The bytes lie in a file that can't be read.
    Lost,
}

impl What {
    pub const ALL: [What; 9] = [
        What::Dangling,
        What::Unbound,
        What::Unknown,
        What::Payload,
        What::Data,
        What::Twice,
        What::Missing,
        What::Target,
        What::Lost,
    ];

    pub fn word(self) -> &'static str {
        ["dangling", "unbound", "unknown", "payload", "data", "twice", "missing", "target", "lost"][self as usize]
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Finding {
    pub node: Id,
    /// Which of its references it is about.
    pub reference: Option<usize>,
    pub what: What,
    pub why: String,
}

/// Everything that is not as the kinds say, in the order of the tree. Parts that are not read yet are left out.
pub fn check(source: &Source) -> Vec<Finding> {
    check_each(source, source.walk(source.root()))
}

/// The same of some nodes alone, as those that were just changed.
pub fn check_some(source: &Source, ids: &[Id]) -> Vec<Finding> {
    check_each(source, ids.iter().copied())
}

fn check_each(source: &Source, ids: impl Iterator<Item = Id>) -> Vec<Finding> {
    let mut found = Vec::new();
    let kinds = &source.kinds;
    let mut bytes = Bytes::new(kinds);
    // What has to be in each kind's nodes.
    let needs: Vec<Vec<(Identity, &str)>> = kinds.kinds().iter().map(|about| needed(kinds, about.reads)).collect();
    let points: Vec<Vec<Points>> = kinds.kinds().iter().map(|about| points(kinds, about.reads)).collect();
    for id in ids.filter(|&id| source.held(id) == Held::Here) {
        let mut say = |reference, what, why: String| found.push(Finding { node: id, reference, what, why });
        let kind = source.kind(id).unwrap();
        let about = kinds.kind(kind);
        let payload = source.payload(id);
        if !matches!(about.reads, Reads::Shape(_)) {
            say(None, What::Unknown, format!("nothing says how `{}` reads", about.name));
        } else if !payload.is_empty() {
            match bytes.wrong(about.reads, payload) {
                Ok(None) => {}
                Ok(Some(why)) => say(None, What::Payload, format!("`{}` {why}", about.name)),
                Err(lost) => say(None, What::Lost, lost.to_string()),
            }
        }
        for (at, one) in source.references(id).enumerate() {
            let relation = kinds.relation(one.relation);
            if one.target.is_none() {
                let waits = String::from_utf8_lossy(one.data);
                say(Some(at), What::Unbound, format!("`{}` waits for \"{waits}\"", relation.name));
                continue;
            }
            if source.held(one.target) == Held::Gone {
                say(Some(at), What::Dangling, format!("`{}` points at {}, which is gone", relation.name, one.target));
            }
            if let Ok(Some(why)) = bytes.wrong(relation.reads, Payload::Small(one.data)) {
                say(Some(at), What::Data, format!("`{}` {why}", relation.name));
            }
        }
        if own::kind(source, id) == own::EXTERNAL && external::read(source, id).is_none() {
            say(None, What::Missing, "it doesn't say which source its node is in".into());
        }
        for &(field, word) in &needs[kind.0 as usize] {
            if !source.children(id).any(|child| kinds.kind(source.kind(child).unwrap()).identity == field) {
                say(None, What::Missing, format!("`{}` has no `{word}`", about.name));
            }
        }
        for field in &points[kind.0 as usize] {
            let mine = || source.references(id).enumerate().filter(|(_, one)| Some(one.relation) == field.relation);
            if field.is_required && mine().next().is_none() {
                say(None, What::Missing, format!("`{}` has no `{}`", about.name, field.name));
            }
            if let Some((at, _)) = mine().nth(1).filter(|_| !field.is_list) {
                say(Some(at), What::Twice, format!("`{}` has another `{}` already", about.name, field.name));
            }
            let Some(to) = field.to else { continue };
            for (at, one) in mine() {
                // A node that stands for one in another source doesn't say which kind that one has.
                let Some(its) = source.kind(one.target).filter(|_| own::kind(source, one.target) != own::EXTERNAL) else {
                    continue;
                };
                if kinds.kind(its).identity != to {
                    let wanted = kinds.find(to).map_or("another kind".to_string(), |to| format!("a `{}`", kinds.kind(to).name));
                    let why =
                        format!("`{}` points at {}, a `{}`, and is for {wanted}", field.name, one.target, kinds.kind(its).name);
                    say(Some(at), What::Target, why);
                }
            }
        }
        let mut met = Vec::new();
        for child in source.children(id) {
            let kind = source.kind(child).unwrap();
            let about = kinds.kind(kind);
            if about.facts & facts::SINGLE == 0 {
                continue;
            }
            if met.contains(&kind) {
                let why = format!("{id} has another `{}` already", about.name);
                found.push(Finding { node: child, reference: None, what: What::Twice, why });
            }
            met.push(kind);
        }
    }
    found
}

/// A field that is a reference, by the relation it is.
struct Points<'a> {
    name: &'a str,
    relation: Option<Relation>,
    to: Option<Identity>,
    is_list: bool,
    is_required: bool,
}

fn points(kinds: &Kinds, reads: Reads) -> Vec<Points<'_>> {
    // An enum may be a case that lacks the field.
    let is_enum = matches!(reads, Reads::Shape(at) if matches!(kinds.shapes()[at as usize], Shape::Enum(_)));
    let fields = kinds.reference_fields(reads).into_iter();
    let fields = fields.map(|field| Points {
        name: &field.name,
        relation: field.identity.and_then(|identity| kinds.find_relation(identity)),
        to: field.says.to,
        is_list: field.holds != Type::Reference,
        is_required: field.says.required && !is_enum,
    });
    fields.collect()
}

/// The fields of a record that are nodes of their own and have to be there.
fn needed(kinds: &Kinds, reads: Reads) -> Vec<(Identity, &str)> {
    // An enum has the fields of the case it is, which the bytes of each node say.
    if matches!(reads, Reads::Shape(at) if matches!(kinds.shapes()[at as usize], Shape::Enum(_))) {
        return Vec::new();
    }
    let needed = kinds.fields_apart(reads).into_iter().filter(|field| field.says.required);
    needed.filter_map(|field| Some((field.identity?, field.name.as_str()))).collect()
}

/// What is wrong with some bytes that are to read one way, or `None`.
pub fn wrong(kinds: &Kinds, reads: Reads, payload: Payload) -> Result<Option<String>, Lost> {
    Bytes::new(kinds).wrong(reads, payload)
}

struct Bytes<'a> {
    kinds: &'a Kinds,
    /// Where each shape has bytes that no field covers, once it was asked for.
    gaps: Vec<Option<Vec<(usize, usize)>>>,
}

type Fine = Result<(), String>;

impl<'a> Bytes<'a> {
    fn new(kinds: &'a Kinds) -> Bytes<'a> {
        Bytes { kinds, gaps: vec![None; kinds.shapes().len()] }
    }

    fn wrong(&mut self, reads: Reads, payload: Payload) -> Result<Option<String>, Lost> {
        let Reads::Shape(at) = reads else { return Ok(None) };
        let shape = &self.kinds.shapes()[at as usize];
        let (size, length) = (shape.size(), payload.len());
        let body = if let Shape::Record(record) = shape { record.fields.iter().find(|field| field.body) } else { None };
        if length < size || body.is_none() && length > size {
            let more = if body.is_some() { " or more" } else { "" };
            return Ok(Some(format!("takes {size} bytes{more} and has {length}")));
        }
        let take = |at: u64, count: u64| match payload {
            Payload::Small(bytes) => Ok(Cow::Borrowed(&bytes[at as usize..(at + count).min(length) as usize])),
            Payload::Large(large) => large.read(at, count).map(Cow::Owned),
        };
        let head = take(0, size)?;
        if let Err(why) = self.shape(at, &head) {
            return Ok(Some(why));
        }
        let (Some(field), Shape::Record(record)) = (body, shape) else { return Ok(None) };
        let place = record.fields.iter().position(|field| field.body).unwrap_or_default();
        if record.partial && head[place / 8] & 1 << (place % 8) == 0 && length > size {
            return Ok(Some(format!("has a value in `{}`, which is unset", field.name)));
        }
        let of_field = |why: String| {
            let name = if field.name.is_empty() { String::new() } else { format!("in `{}` ", field.name) };
            Ok(Some(format!("has {name}{why}")))
        };
        match &field.holds {
            Type::Text => {
                let (mut at, mut left) = (size, Vec::new());
                while at < length {
                    let window = take(at, CHUNK as u64)?;
                    at += window.len() as u64;
                    left.extend_from_slice(&window);
                    let valid = match std::str::from_utf8(&left) {
                        Ok(_) => left.len(),
                        // A letter may go on in the next window.
                        Err(why) if why.error_len().is_none() && at < length => why.valid_up_to(),
                        Err(_) => return of_field("bytes that are no UTF-8".into()),
                    };
                    left.drain(..valid);
                }
            }
            Type::List(item) => {
                let Some(one) = size_of(item, self.kinds.shapes()) else { return Ok(None) };
                let count = (length - size) / one;
                if (length - size) % one != 0 {
                    return of_field(format!("{} bytes, which are no whole number of items of {one}", length - size));
                }
                if let Some(cells) = cells(record, field, &head).filter(|&cells| cells != count as i128) {
                    return of_field(format!("{count} items, and its sides say {cells}"));
                }
                let can_be_wrong = matches!(**item, Type::Number(Number::Bool) | Type::Shape(_));
                if !can_be_wrong && field.says.min.is_none() && field.says.max.is_none() {
                    return Ok(None);
                }
                let (mut at, window) = (size, (CHUNK as u64 / one).max(1) * one);
                while at < length {
                    let bytes = take(at, window)?;
                    for (place, value) in bytes.chunks(one as usize).enumerate() {
                        if let Err(why) = self.value(item, field, value) {
                            return of_field(format!("item {}, which {why}", (at - size) / one + place as u64));
                        }
                    }
                    at += window;
                }
            }
            _ => {}
        }
        Ok(None)
    }

    fn shape(&mut self, at: u32, bytes: &[u8]) -> Fine {
        match &self.kinds.shapes()[at as usize] {
            Shape::Record(record) => self.record(at, record, bytes),
            Shape::Enum(enum_) => {
                let tag = enum_.tag.size() as usize;
                let value = enum_.tag.whole(&bytes[..tag]).unwrap_or_default();
                let Some(case) = enum_.cases.iter().find(|case| case.value as i128 == value) else {
                    return Err(format!("is {value}, which none of the cases of `{}` is", enum_.name));
                };
                let room = enum_.room as usize;
                let mut end = room;
                if let Some(record) = case.record {
                    end = room + self.kinds.shapes()[record as usize].size() as usize;
                    self.shape(record, &bytes[room..end])?;
                }
                if bytes[tag..room.max(tag)].iter().chain(&bytes[end.max(tag)..]).any(|&byte| byte != 0) {
                    return Err(format!("holds more than its case `{}` does", case.name));
                }
                Ok(())
            }
        }
    }

    fn record(&mut self, at: u32, record: &Record, bytes: &[u8]) -> Fine {
        let shapes = self.kinds.shapes();
        for (place, field) in record.fields.iter().enumerate() {
            let size = field.in_place(shapes);
            if record.partial {
                let is_set = bytes[place / 8] & 1 << (place % 8) != 0;
                if is_set && size.is_none() && !field.body {
                    return Err(format!("says that `{}` is set, which is a node of its own", field.name));
                }
                if !is_set {
                    let lies = field.offset as usize..(field.offset + size.unwrap_or(0) * field.count) as usize;
                    if size.is_some() && bytes[lies].iter().any(|&byte| byte != 0) {
                        return Err(format!("has a value in `{}`, which is unset", field.name));
                    }
                    continue;
                }
            }
            let Some(size) = size else { continue };
            for one in 0..field.count {
                let value = &bytes[(field.offset + one * size) as usize..][..size as usize];
                let name = || if field.name.is_empty() { "value".into() } else { format!("`{}`", field.name) };
                self.value(&field.holds, field, value).map_err(|why| format!("has a {} that {why}", name()))?;
            }
        }
        let gaps = self.gaps[at as usize].get_or_insert_with(|| gaps(record, shapes));
        let spare = if record.partial { record.fields.len() % 8 } else { 0 };
        let has_spare = spare > 0 && bytes[record.mask() as usize - 1] >> spare != 0;
        if has_spare || gaps.iter().any(|&(start, end)| bytes[start..end].iter().any(|&byte| byte != 0)) {
            return Err("has bytes that are not zero where it has no field".into());
        }
        Ok(())
    }

    fn value(&mut self, holds: &Type, field: &Field, bytes: &[u8]) -> Fine {
        let number = match holds {
            Type::Shape(at) => return self.shape(*at, bytes),
            Type::Number(number) => *number,
            _ => return Ok(()),
        };
        if number == Number::Bool && bytes[0] > 1 {
            return Err(format!("is {}, which is neither true nor false", bytes[0]));
        }
        for (limit, side, words) in
            [(&field.says.min, Ordering::Less, "below the min"), (&field.says.max, Ordering::Greater, "above the max")]
        {
            if let Some(limit) = limit.as_ref().filter(|limit| number.compare(bytes, limit) == Some(side)) {
                return Err(format!("is {}, {words}, {}", number.text(bytes), number.text(limit)));
            }
        }
        Ok(())
    }
}

/// How many items a grid has by the fields that say its sides, or `None` for a list that is no grid.
fn cells(record: &Record, field: &Field, head: &[u8]) -> Option<i128> {
    let sides = field.says.sides.iter().map(|&side| {
        let side = &record.fields[side as usize];
        let Type::Number(number) = side.holds else { return None };
        number.whole(&head[side.offset as usize..][..number.size() as usize])
    });
    let sides: Vec<i128> = sides.collect::<Option<_>>()?;
    if sides.is_empty() { None } else { sides.iter().try_fold(1i128, |all, &side| all.checked_mul(side)) }
}

/// The runs of a record's bytes that no field covers.
fn gaps(record: &Record, shapes: &[Shape]) -> Vec<(usize, usize)> {
    let end = |field: &Field| Some(field.offset + field.in_place(shapes)? * field.count);
    let mut lies: Vec<(u64, u64)> = record.fields.iter().filter_map(|field| Some((field.offset, end(field)?))).collect();
    lies.sort_unstable();
    let (mut at, mut gaps) = (record.mask(), Vec::new());
    for (start, end) in lies.into_iter().chain([(record.size, record.size)]) {
        if start > at {
            gaps.push((at as usize, start as usize));
        }
        at = at.max(end);
    }
    gaps
}
