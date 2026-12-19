//! Shapes: what a record is. One declaration says where its fields lie, what they are called and what they
//! mean, for a payload in a source, a value in memory and a file of another program alike. `FORMAT.md`, "A
//! shape", has the rules and the bytes.

use super::Name;
use crate::bytes::{Read, Reader, Writer};
use crate::{Hash, SourceId, corrupt};
use std::fmt;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
#[repr(u8)]
pub enum Number {
    I8 = 1,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F16,
    F32,
    F64,
    Bool,
}

impl Number {
    pub const ALL: [Number; 12] = [
        Number::I8,
        Number::I16,
        Number::I32,
        Number::I64,
        Number::U8,
        Number::U16,
        Number::U32,
        Number::U64,
        Number::F16,
        Number::F32,
        Number::F64,
        Number::Bool,
    ];

    pub fn from_code(code: u8) -> Option<Number> {
        Number::ALL.get((code as usize).checked_sub(1)?).copied()
    }

    pub fn size(self) -> u64 {
        match self {
            Number::I8 | Number::U8 | Number::Bool => 1,
            Number::I16 | Number::U16 | Number::F16 => 2,
            Number::I32 | Number::U32 | Number::F32 => 4,
            Number::I64 | Number::U64 | Number::F64 => 8,
        }
    }

    /// The whole number some bytes are, or `None` for a number with a fraction.
    pub fn whole(self, bytes: &[u8]) -> Option<i128> {
        let mut all = [0; 16];
        all[..bytes.len()].copy_from_slice(bytes);
        let unsigned = u128::from_le_bytes(all) as i128;
        match self {
            Number::F16 | Number::F32 | Number::F64 => None,
            Number::I8 | Number::I16 | Number::I32 | Number::I64 => {
                let unused = 128 - 8 * bytes.len() as u32;
                Some(unsigned << unused >> unused)
            }
            _ => Some(unsigned),
        }
    }

    /// The bytes of a whole number, or `None` where it has no place.
    pub fn of_whole(self, whole: i128) -> Option<Vec<u8>> {
        let bytes = whole.to_le_bytes()[..self.size() as usize].to_vec();
        (self.whole(&bytes) == Some(whole) && (self != Number::Bool || whole < 2)).then_some(bytes)
    }

    pub fn word(self) -> &'static str {
        ["i8", "i16", "i32", "i64", "u8", "u16", "u32", "u64", "f16", "f32", "f64", "bool"][self as usize - 1]
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Type {
    Number(Number),
    /// That many bytes nothing is said of.
    Raw(u64),
    /// A record or a choice in the list of shapes.
    Shape(u32),
    Text,
    Bytes,
    List(Box<Type>),
}

#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    Record(Record),
    Choice(Choice),
}

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Record {
    pub identity: Option<Name>,
    pub name: String,
    /// Its fields change as one, so a merge takes it whole.
    pub together: bool,
    /// Any of its fields may be unset. It begins with a bit for each, as `mask` says.
    pub partial: bool,
    pub size: u64,
    pub align: u8,
    pub fields: Vec<Field>,
}

impl Record {
    /// The bytes at its start that say which of its fields are set: a bit for each in their order, from the lowest up.
    pub fn mask(&self) -> u64 {
        if self.partial { self.fields.len().div_ceil(8) as u64 } else { 0 }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Field {
    pub identity: Option<Name>,
    pub name: String,
    pub holds: Type,
    pub offset: u64,
    /// How many lie side by side.
    pub count: u64,
    /// It lies after the record's size and goes on to the end of the payload.
    pub body: bool,
    /// It is a node of its own, in the record's node. Text, bytes and a list are, also where this does not say so, unless they
    /// are the body.
    pub apart: bool,
    pub says: Says,
}

impl Field {
    pub fn new(name: &str, holds: Type, offset: u64) -> Field {
        Field { identity: None, name: name.to_string(), holds, offset, count: 1, body: false, apart: false, says: Says::default() }
    }

    pub fn body(name: &str, holds: Type) -> Field {
        Field { body: true, ..Field::new(name, holds, 0) }
    }

    /// Whether it is a node of its own.
    pub fn is_apart(&self) -> bool {
        !self.body && (self.apart || matches!(self.holds, Type::Text | Type::Bytes | Type::List(_)))
    }

    /// The bytes that one of it takes, when it lies in its record.
    pub fn in_place(&self, shapes: &[Shape]) -> Option<u64> {
        if self.body || self.apart { None } else { size_of(&self.holds, shapes) }
    }

    /// Whether it is a list that has a node for each item, since the items have no size to lie side by side.
    pub fn is_many(&self, shapes: &[Shape]) -> bool {
        matches!(&self.holds, Type::List(item) if self.is_apart() && size_of(item, shapes).is_none_or(|size| size == 0))
    }
}

/// What a field says beyond where it lies. Every part may be left out.
#[derive(Clone, PartialEq, Debug, Default)]
pub struct Says {
    /// Its whole number stands for 0 to 1, or -1 to 1 when it has a sign.
    pub normalised: bool,
    pub usual: Option<Vec<u8>>,
    pub least: Option<Vec<u8>>,
    pub greatest: Option<Vec<u8>>,
    /// For a list that is a grid read row by row, the fields that hold its sides.
    pub sides: Vec<u32>,
    pub required: bool,
    pub retired: bool,
    pub unit: Option<String>,
    pub note: Option<String>,
    /// Its number in another system, such as a FlatBuffers or Protocol Buffers definition.
    pub elsewhere: Option<u64>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Choice {
    pub identity: Option<Name>,
    pub name: String,
    pub tag: Number,
    pub size: u64,
    pub align: u8,
    /// Where the fields of a case begin.
    pub room: u64,
    pub cases: Vec<Case>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Case {
    pub identity: Option<Name>,
    pub name: String,
    pub value: i64,
    /// The record of the fields it holds.
    pub record: Option<u32>,
}

impl Shape {
    /// The bytes it takes in place, without a body.
    pub fn size(&self) -> u64 {
        match self {
            Shape::Record(record) => record.size,
            Shape::Choice(choice) => choice.size,
        }
    }

    /// Which record or choice it is, when it was declared as a node.
    pub fn identity(&self) -> Option<Name> {
        match self {
            Shape::Record(record) => record.identity,
            Shape::Choice(choice) => choice.identity,
        }
    }

    /// Each place in the list of shapes that this one names.
    pub(super) fn each_shape(&mut self, what: &mut dyn FnMut(&mut u32)) {
        match self {
            Shape::Record(record) => {
                for field in &mut record.fields {
                    let mut holds = &mut field.holds;
                    while let Type::List(item) = holds {
                        holds = item;
                    }
                    if let Type::Shape(at) = holds {
                        what(at);
                    }
                }
            }
            Shape::Choice(choice) => choice.cases.iter_mut().filter_map(|case| case.record.as_mut()).for_each(what),
        }
    }

    pub fn is_text(&self) -> bool {
        matches!(self, Shape::Record(r) if r.size == 0 && matches!(&r.fields[..], [f] if f.body && f.holds == Type::Text))
    }
}

/// A shape and all it names, in the order they have in the list.
pub(crate) fn reached(shapes: &[Shape], from: u32) -> Vec<u32> {
    let mut all = std::collections::BTreeSet::new();
    let mut left = vec![from];
    while let Some(at) = left.pop() {
        if all.insert(at) {
            shapes[at as usize].clone().each_shape(&mut |at| left.push(*at));
        }
    }
    all.into_iter().collect()
}

/// Why a shape can't be what it says.
#[derive(Clone, PartialEq, Debug)]
pub struct ShapeError(pub String);

impl fmt::Display for ShapeError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ShapeError {}

fn no<T>(why: String) -> Result<T, ShapeError> {
    Err(ShapeError(why))
}

/// The bytes a type takes in place, or `None` for one that has no fixed size or has fields that are nodes of their own.
pub fn size_of(holds: &Type, shapes: &[Shape]) -> Option<u64> {
    match holds {
        Type::Number(number) => Some(number.size()),
        Type::Raw(size) => Some(*size),
        Type::Shape(at) => {
            let shape = shapes.get(*at as usize)?;
            let goes_on = |record: &Record| record.fields.iter().any(|field| field.body || field.is_apart());
            let case_goes_on = |case: &Case| match case.record.and_then(|at| shapes.get(at as usize)) {
                Some(Shape::Record(record)) => goes_on(record),
                _ => false,
            };
            let goes_on = match shape {
                Shape::Record(record) => goes_on(record),
                Shape::Choice(choice) => choice.cases.iter().any(case_goes_on),
            };
            (!goes_on).then(|| shape.size())
        }
        Type::Text | Type::Bytes | Type::List(_) => None,
    }
}

/// Whether a shape at a place in the list holds together: its fields lie inside it, what lies in place names a
/// shape before it, and a list names one of `known`.
pub(crate) fn check(shape: &Shape, at: usize, shapes: &[Shape], known: usize) -> Result<(), ShapeError> {
    let flat = |holds: &Type, whose: &str| match holds {
        Type::Shape(s) if *s as usize >= at => no(format!("{whose} lies in place and names shape {s}, which comes later")),
        _ => Ok(()),
    };
    match shape {
        Shape::Record(record) => {
            let mut bodies = 0;
            if record.mask() > record.size {
                return no(format!("`{}` has no room to say which of its fields are set", record.name));
            }
            for field in &record.fields {
                let whose = || format!("field `{}` of `{}`", field.name, record.name);
                let mut item = &field.holds;
                while let Type::List(inner) = item {
                    item = inner;
                }
                if matches!(item, Type::Shape(s) if *s as usize >= known) {
                    return no(format!("{} names a shape there is none of", whose()));
                }
                let one = if field.apart { None } else { size_of(&field.holds, shapes) };
                if field.body && field.apart {
                    return no(format!("{} is the body and a node of its own", whose()));
                }
                if let Type::List(item) = &field.holds
                    && let Type::List(inner) = &**item
                    && size_of(inner, shapes).is_none()
                {
                    return no(format!(
                        "{} is a list of lists of what has no fixed size. A record around the inner list is",
                        whose()
                    ));
                }
                if field.body {
                    bodies += 1;
                    let ends = match &field.holds {
                        Type::Text | Type::Bytes => true,
                        Type::List(item) => {
                            flat(item, &whose())?;
                            size_of(item, shapes).is_some_and(|size| size > 0)
                        }
                        _ => false,
                    };
                    if !ends || field.count != 1 || bodies > 1 {
                        return no(format!("{} can't be the body", whose()));
                    }
                } else if let Some(one) = one {
                    flat(&field.holds, &whose())?;
                    let end = one.checked_mul(field.count).and_then(|size| size.checked_add(field.offset));
                    if field.count == 0 || end.is_none_or(|end| end > record.size) {
                        return no(format!("{} reaches past its record's {} bytes", whose(), record.size));
                    }
                    if field.offset < record.mask() && one > 0 {
                        return no(format!("{} lies over the bits that say which fields are set", whose()));
                    }
                } else if field.count != 1 {
                    return no(format!("{} is a node of its own, so it can't lie side by side", whose()));
                } else if !field.is_apart() {
                    return no(format!("{} goes on in nodes of its own, and the record says it lies in place", whose()));
                }
                let says = &field.says;
                let single =
                    if let Type::List(item) = &field.holds { size_of(item, shapes) } else { size_of(&field.holds, shapes) };
                let wrong = |value: &Option<Vec<u8>>, count: u64| {
                    value.as_ref().is_some_and(|v| single.and_then(|s| s.checked_mul(count)) != Some(v.len() as u64))
                };
                if wrong(&says.usual, field.count) || wrong(&says.least, 1) || wrong(&says.greatest, 1) {
                    return no(format!("{} is given a value of another size", whose()));
                }
                if says.sides.iter().any(|&side| side as usize >= record.fields.len()) {
                    return no(format!("{} names a side there is no field for", whose()));
                }
            }
            Ok(())
        }
        Shape::Choice(choice) => {
            if choice.tag.size() > choice.size || choice.room > choice.size {
                return no(format!("choice `{}` takes more than its {} bytes", choice.name, choice.size));
            }
            for case in &choice.cases {
                let Some(record) = case.record else { continue };
                flat(&Type::Shape(record), &format!("case `{}` of `{}`", case.name, choice.name))?;
                let fits =
                    |record: &Record| record.size <= choice.size - choice.room && !record.fields.iter().any(|field| field.body);
                match &shapes[record as usize] {
                    Shape::Record(record) if fits(record) => {}
                    _ => {
                        return no(format!("case `{}` of `{}` holds what doesn't fit there", case.name, choice.name));
                    }
                }
            }
            Ok(())
        }
    }
}

/// The hash of how a shape lays its bytes out, from those of the shapes before it. Two shapes that lay them out
/// alike have one. A field that is a node of its own has no place in the bytes, so it has none here.
pub(super) fn layout(shape: &Shape, layouts: &[Hash]) -> Hash {
    let mut w = Writer::new();
    match shape {
        Shape::Record(record) => {
            let here: Vec<&Field> = record.fields.iter().filter(|field| !field.is_apart()).collect();
            w.u8(1);
            w.u8(record.partial as u8);
            w.uvar(record.size);
            w.uvar(here.len() as u64);
            for field in here {
                w.text(&field.name);
                lay(&mut w, &field.holds, layouts);
                w.uvar(field.offset);
                w.uvar(field.count);
                w.u8(field.body as u8 | (field.says.normalised as u8) << 1);
            }
        }
        Shape::Choice(choice) => {
            w.u8(2);
            w.u8(choice.tag as u8);
            w.uvar(choice.size);
            w.uvar(choice.room);
            w.uvar(choice.cases.len() as u64);
            for case in &choice.cases {
                w.text(&case.name);
                w.svar(case.value);
                w.raw(&case.record.map_or(Hash::default(), |at| layouts[at as usize]).0);
            }
        }
    }
    Hash::of(&w.bytes)
}

fn lay(w: &mut Writer, holds: &Type, layouts: &[Hash]) {
    match holds {
        Type::Number(number) => w.u8(*number as u8),
        Type::Raw(size) => {
            w.u8(16);
            w.uvar(*size);
        }
        Type::Shape(at) => {
            w.u8(17);
            w.raw(&layouts[*at as usize].0);
        }
        Type::Text => w.u8(18),
        Type::Bytes => w.u8(19),
        Type::List(item) => {
            w.u8(20);
            lay(w, item, layouts);
        }
    }
}

// ---- the bytes of a shape -----------------------------------------------------------------------------

const BODY: u64 = 1;
const NORMALISED: u64 = 2;
const USUAL: u64 = 4;
const LEAST: u64 = 8;
const GREATEST: u64 = 16;
const SIDES: u64 = 32;
const REQUIRED: u64 = 64;
const RETIRED: u64 = 128;
const UNIT: u64 = 256;
const NOTE: u64 = 512;
const ELSEWHERE: u64 = 1024;
const APART: u64 = 2048;

/// Writes shapes with the libraries they name as places in a list.
pub(crate) struct ShapeWriter<'a> {
    pub library: &'a dyn Fn(SourceId) -> u64,
    /// Where each shape of the source is in the list that is written.
    pub place: &'a [u32],
    /// Write the notes and the units of fields.
    pub notes: bool,
}

impl ShapeWriter<'_> {
    fn identity(&self, w: &mut Writer, identity: Option<Name>) {
        match identity {
            Some(name) => {
                w.uvar((self.library)(name.library) + 1);
                w.uvar(name.number);
            }
            None => w.uvar(0),
        }
    }

    pub fn write(&self, w: &mut Writer, shape: &Shape) {
        match shape {
            Shape::Record(record) => {
                w.u8(1);
                self.identity(w, record.identity);
                w.text(&record.name);
                w.u8(record.together as u8 | (record.partial as u8) << 1);
                w.uvar(record.size);
                w.u8(record.align);
                w.uvar(record.fields.len() as u64);
                record.fields.iter().for_each(|field| self.field(w, field));
            }
            Shape::Choice(choice) => {
                w.u8(2);
                self.identity(w, choice.identity);
                w.text(&choice.name);
                w.u8(choice.tag as u8);
                w.uvar(choice.size);
                w.u8(choice.align);
                w.uvar(choice.room);
                w.uvar(choice.cases.len() as u64);
                for case in &choice.cases {
                    self.identity(w, case.identity);
                    w.text(&case.name);
                    w.svar(case.value);
                    w.uvar(case.record.map_or(0, |at| self.place[at as usize] as u64 + 1));
                }
            }
        }
    }

    fn holds(&self, w: &mut Writer, holds: &Type) {
        match holds {
            Type::Number(number) => w.u8(*number as u8),
            Type::Raw(size) => {
                w.u8(16);
                w.uvar(*size);
            }
            Type::Shape(at) => {
                w.u8(17);
                w.uvar(self.place[*at as usize] as u64);
            }
            Type::Text => w.u8(18),
            Type::Bytes => w.u8(19),
            Type::List(item) => {
                w.u8(20);
                self.holds(w, item);
            }
        }
    }

    fn field(&self, w: &mut Writer, field: &Field) {
        self.identity(w, field.identity);
        w.text(&field.name);
        self.holds(w, &field.holds);
        w.uvar(field.offset);
        w.uvar(field.count);
        let says = &field.says;
        let (unit, note) = (says.unit.as_ref().filter(|_| self.notes), says.note.as_ref().filter(|_| self.notes));
        let mut bits = 0;
        for (there, bit) in [
            (field.body, BODY),
            (says.normalised, NORMALISED),
            (says.usual.is_some(), USUAL),
            (says.least.is_some(), LEAST),
            (says.greatest.is_some(), GREATEST),
            (!says.sides.is_empty(), SIDES),
            (says.required, REQUIRED),
            (says.retired, RETIRED),
            (unit.is_some(), UNIT),
            (note.is_some(), NOTE),
            (says.elsewhere.is_some(), ELSEWHERE),
            (field.apart, APART),
        ] {
            bits |= if there { bit } else { 0 };
        }
        w.uvar(bits);
        [&says.usual, &says.least, &says.greatest].into_iter().flatten().for_each(|value| w.raw(value));
        if !says.sides.is_empty() {
            w.uvar(says.sides.len() as u64);
            says.sides.iter().for_each(|&side| w.uvar(side as u64));
        }
        [unit, note].into_iter().flatten().for_each(|text| w.text(text));
        if let Some(number) = says.elsewhere {
            w.uvar(number);
        }
    }
}

/// How deep a list of lists may go, so a few bytes can't make a reader call itself without end.
const DEEPEST: usize = 64;

pub(crate) fn read_shapes(r: &mut Reader, libraries: &[SourceId]) -> Read<Vec<Shape>> {
    let count = r.count(6, "the list of shapes")?;
    let mut shapes: Vec<Shape> = Vec::with_capacity(count);
    for _ in 0..count {
        let what = r.u8()?;
        let identity = read_identity(r, libraries)?;
        let name = r.text()?.to_string();
        let shape = match what {
            1 => {
                let facts = r.u8()?;
                if facts > 3 {
                    return corrupt!("record `{name}` has the facts {facts}");
                }
                let (together, partial) = (facts & 1 != 0, facts & 2 != 0);
                let (size, align) = (r.uvar()?, r.u8()?);
                let fields = r.count(6, "a record's fields")?;
                let mut record = Record { identity, name, together, partial, size, align, fields: Vec::with_capacity(fields) };
                for _ in 0..fields {
                    let field = read_field(r, libraries, &shapes)?;
                    record.fields.push(field);
                }
                Shape::Record(record)
            }
            2 => {
                let code = r.u8()?;
                let Some(tag) = Number::from_code(code) else {
                    return corrupt!("choice `{name}` has a tag of type {code}");
                };
                let (size, align, room) = (r.uvar()?, r.u8()?, r.uvar()?);
                let cases = r.count(4, "a choice's cases")?;
                let mut choice = Choice { identity, name, tag, size, align, room, cases: Vec::with_capacity(cases) };
                for _ in 0..cases {
                    let (identity, name, value) = (read_identity(r, libraries)?, r.text()?.to_string(), r.svar()?);
                    let record = match r.uvar()? {
                        0 => None,
                        at => Some(shape_at(at - 1)?),
                    };
                    choice.cases.push(Case { identity, name, value, record });
                }
                Shape::Choice(choice)
            }
            _ => return corrupt!("a shape is neither a record nor a choice but {what}"),
        };
        shapes.push(shape);
    }
    Ok(shapes)
}

fn shape_at(at: u64) -> Read<u32> {
    if at >= u32::MAX as u64 { corrupt!("there is no shape {at}") } else { Ok(at as u32) }
}

fn read_identity(r: &mut Reader, libraries: &[SourceId]) -> Read<Option<Name>> {
    let library = r.uvar()?;
    if library == 0 {
        return Ok(None);
    }
    match libraries.get(library as usize - 1) {
        Some(&library) => Ok(Some(Name { library, number: r.uvar()? })),
        None => corrupt!("an identity names library {library} of {}", libraries.len()),
    }
}

fn read_type(r: &mut Reader, deep: usize) -> Read<Type> {
    let code = r.u8()?;
    Ok(match code {
        1..=12 => Type::Number(Number::from_code(code).unwrap()),
        16 => Type::Raw(r.uvar()?),
        17 => Type::Shape(shape_at(r.uvar()?)?),
        18 => Type::Text,
        19 => Type::Bytes,
        20 if deep < DEEPEST => Type::List(Box::new(read_type(r, deep + 1)?)),
        _ => return corrupt!("a field holds type {code}, which there is none of"),
    })
}

fn read_field(r: &mut Reader, libraries: &[SourceId], before: &[Shape]) -> Read<Field> {
    let identity = read_identity(r, libraries)?;
    let name = r.text()?.to_string();
    let holds = read_type(r, 0)?;
    let (offset, count, bits) = (r.uvar()?, r.uvar()?, r.uvar()?);
    if bits >= APART * 2 {
        return corrupt!("field `{name}` says {bits}, which this version has no meaning for");
    }
    let has = |bit| bits & bit != 0;
    let item = if let Type::List(item) = &holds { size_of(item, before) } else { size_of(&holds, before) };
    let mut value = |there: bool, count: u64| -> Read<Option<Vec<u8>>> {
        if !there {
            return Ok(None);
        }
        match item.and_then(|one| one.checked_mul(count)) {
            Some(size) if size <= r.left() as u64 => Ok(Some(r.take(size as usize)?.to_vec())),
            _ => corrupt!("field `{name}` is given a value and has no size for it"),
        }
    };
    let (usual, least, greatest) = (value(has(USUAL), count)?, value(has(LEAST), 1)?, value(has(GREATEST), 1)?);
    let mut sides = Vec::new();
    if has(SIDES) {
        for _ in 0..r.count(1, "a grid's sides")? {
            sides.push(shape_at(r.uvar()?)?);
        }
        if sides.is_empty() {
            return corrupt!("field `{name}` is a grid with no sides");
        }
    }
    let unit = if has(UNIT) { Some(r.text()?.to_string()) } else { None };
    let note = if has(NOTE) { Some(r.text()?.to_string()) } else { None };
    let elsewhere = if has(ELSEWHERE) { Some(r.uvar()?) } else { None };
    let says = Says {
        normalised: has(NORMALISED),
        usual,
        least,
        greatest,
        sides,
        required: has(REQUIRED),
        retired: has(RETIRED),
        unit,
        note,
        elsewhere,
    };
    Ok(Field { identity, name, holds, offset, count, body: has(BODY), apart: has(APART), says })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn point() -> Shape {
        let float = || Type::Number(Number::F32);
        Shape::Record(Record {
            name: "Point".into(),
            size: 8,
            align: 4,
            fields: vec![Field::new("x", float(), 0), Field::new("y", float(), 4)],
            ..Record::default()
        })
    }

    #[test]
    fn a_shape_comes_back_as_it_was_written() {
        let library = SourceId([7; 16]);
        let name = |number| Some(Name { library, number });
        let choice = Shape::Choice(Choice {
            identity: name(4),
            name: "Fill".into(),
            tag: Number::U8,
            size: 12,
            align: 4,
            room: 4,
            cases: vec![
                Case { identity: name(5), name: "none".into(), value: 0, record: None },
                Case { identity: None, name: "at".into(), value: -1, record: Some(0) },
            ],
        });
        let mut list = Field::body("steps", Type::List(Box::new(Type::Shape(0))));
        list.says = Says { sides: vec![0], note: Some("A grid.".into()), unit: Some("px".into()), ..Says::default() };
        let mut wide = Field::new("wide", Type::Number(Number::U16), 0);
        wide.count = 2;
        wide.says = Says {
            normalised: true,
            usual: Some(vec![1, 0, 2, 0]),
            least: Some(vec![0, 0]),
            greatest: Some(vec![9, 0]),
            required: true,
            elsewhere: Some(3),
            ..Says::default()
        };
        let children = Field::new("children", Type::List(Box::new(Type::Shape(2))), 0);
        let record = Shape::Record(Record {
            identity: name(9),
            name: "Tree".into(),
            together: true,
            partial: false,
            size: 16,
            align: 4,
            fields: vec![wide, Field::new("fill", Type::Shape(1), 4), list, Field::new("title", Type::Text, 0), children],
        });
        let shapes = vec![point(), choice, record];
        for (at, shape) in shapes.iter().enumerate() {
            check(shape, at, &shapes, shapes.len()).unwrap();
        }
        let mut w = Writer::new();
        w.uvar(3);
        let writer = ShapeWriter { library: &|_| 0, place: &[0, 1, 2], notes: true };
        shapes.iter().for_each(|shape| writer.write(&mut w, shape));
        assert_eq!(read_shapes(&mut Reader::new(&w.bytes), &[library]).unwrap(), shapes);
        for end in 0..w.len() {
            assert!(read_shapes(&mut Reader::new(&w.bytes[..end]), &[library]).is_err());
        }
    }

    #[test]
    fn a_layout_is_where_the_bytes_lie_and_nothing_else() {
        let mut noted = point();
        if let Shape::Record(record) = &mut noted {
            record.name = "Place".into();
            record.identity = Some(Name::new(SourceId([1; 16]), 3));
            record.fields[0].says.note = Some("From the left.".into());
        }
        let mut turned = point();
        if let Shape::Record(record) = &mut turned {
            record.fields.swap(0, 1);
        }
        let shapes = [point(), noted, turned];
        let mut titled = point();
        if let Shape::Record(record) = &mut titled {
            record.fields.push(Field::new("title", Type::Text, 0));
        }
        let of = |shape: &Shape| layout(shape, &[]);
        assert_eq!(of(&shapes[0]), of(&shapes[1]));
        assert_ne!(of(&shapes[0]), of(&shapes[2]));
        assert_eq!(of(&shapes[0]), of(&titled));
    }

    #[test]
    fn a_record_that_does_not_hold_together_is_refused() {
        let refused = |change: &dyn Fn(&mut Record)| {
            let Shape::Record(mut record) = point() else { unreachable!() };
            change(&mut record);
            let shapes = [Shape::Record(record)];
            check(&shapes[0], 0, &shapes, 1).is_err()
        };
        assert!(refused(&|r| r.size = 7));
        assert!(refused(&|r| r.partial = true));
        assert!(refused(&|r| r.fields[0].count = u64::MAX));
        assert!(refused(&|r| r.fields[0].holds = Type::Shape(0)));
        assert!(refused(&|r| r.fields[0].holds = Type::Shape(1)));
        assert!(refused(&|r| r.fields[0].says.usual = Some(vec![0; 3])));
        assert!(refused(&|r| r.fields.push(Field::body("b", Type::Number(Number::I8)))));
        assert!(refused(&|r| r.fields.extend([Field::body("b", Type::Text), Field::body("c", Type::Text)])));
        assert!(!refused(&|r| r.fields.push(Field::body("b", Type::Text))));
    }
}
