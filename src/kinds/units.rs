//! The parts of a payload that change on their own. A record's fields are such parts, so two people who change two of them have
//! changed two things, and a step that changes one says that one.

use super::shape::{Number, Shape, Type, size_of};
use super::{Kinds, Reads};

/// One part: bytes that change as one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unit {
    pub at: u64,
    pub size: u64,
    /// Where a record whose fields may be unset says that this one is set: the byte, and its bit.
    pub set: Vec<(u64, u8)>,
    /// The places of the fields it lies in, from the payload's record down.
    pub path: Vec<u32>,
}

/// How a payload divides.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Units {
    /// The parts of what comes before the body, by where they lie.
    pub head: Vec<Unit>,
    /// The bytes that say which fields are set: where they begin, and how many.
    pub masks: Vec<(u64, u64)>,
    /// The bytes before the body.
    pub size: u64,
    pub body: Body,
    /// The parts of the head, by their place there, that say how long each side of a grid in the body is.
    pub sides: Vec<usize>,
    /// The place of the body's field.
    pub body_field: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Body {
    #[default]
    None,
    Text,
    /// Bytes that change as one.
    Bytes,
    /// Items of one size.
    Items(u64),
}

/// A record whose parts take more looking than this changes as one, so a record inside a record many times over can't be made to
/// take forever.
const MOST: usize = 4096;

impl Units {
    /// The parts of a kind's payload, or `None` when nothing says how it reads.
    pub fn of(kinds: &Kinds, reads: Reads) -> Option<Units> {
        let Reads::Shape(at) = reads else { return None };
        let shapes = kinds.shapes();
        let mut units = Units { size: shapes[at as usize].size(), ..Units::default() };
        let mut left = MOST;
        let Shape::Record(record) = &shapes[at as usize] else {
            units.as_one();
            return Some(units);
        };
        if record.together || !units.inside(shapes, at, 0, &[], &[], &mut left) {
            units.as_one();
        }
        units.head.sort_by_key(|unit| unit.at);
        // Two fields over the same bytes, as a record for another program's may have, can't change apart.
        if units.head.windows(2).any(|two| two[0].at + two[0].size > two[1].at) {
            units.as_one();
        }
        for (place, field) in record.fields.iter().enumerate().filter(|(_, field)| field.body) {
            units.body_field = place as u32;
            units.body = match &field.holds {
                Type::Text => Body::Text,
                Type::List(item) => Body::Items(size_of(item, shapes).unwrap_or(1)),
                _ => Body::Bytes,
            };
            let is_side = |unit: &Unit| unit.path.is_empty() || field.says.sides.contains(&unit.path[0]);
            if !field.says.sides.is_empty() {
                units.sides = (0..units.head.len()).filter(|&at| is_side(&units.head[at])).collect();
            }
        }
        Some(units)
    }

    fn as_one(&mut self) {
        self.masks.clear();
        self.head.clear();
        if self.size > 0 {
            self.head.push(Unit { at: 0, size: self.size, set: Vec::new(), path: Vec::new() });
        }
    }

    /// Whether a payload is long enough to divide so.
    pub fn fits(&self, length: u64) -> bool {
        match self.body {
            Body::None => length == self.size,
            Body::Items(size) => length >= self.size && (length - self.size).is_multiple_of(size),
            Body::Text | Body::Bytes => length >= self.size,
        }
    }

    /// Adds the parts of a record that lies at `base`. Answers whether looking took no longer than it may.
    fn inside(&mut self, shapes: &[Shape], at: u32, base: u64, set: &[(u64, u8)], path: &[u32], left: &mut usize) -> bool {
        let Shape::Record(record) = &shapes[at as usize] else { return true };
        if record.partial {
            self.masks.push((base, record.mask()));
        }
        for (place, field) in record.fields.iter().enumerate().filter(|(_, field)| !field.body) {
            let Some(size) = size_of(&field.holds, shapes).filter(|&size| size > 0) else { continue };
            let path = [path, &[place as u32]].concat();
            let mut set = set.to_vec();
            if record.partial {
                set.push((base + place as u64 / 8, 1 << (place % 8)));
            }
            let parts = match &field.holds {
                Type::Shape(at) => match &shapes[*at as usize] {
                    Shape::Record(inner) if !inner.together && !inner.fields.is_empty() => Some(*at),
                    _ => None,
                },
                _ => None,
            };
            for one in 0..if parts.is_some() { field.count } else { 1 } {
                if *left == 0 {
                    return false;
                }
                *left -= 1;
                let Some(inner) = parts else {
                    self.head.push(Unit {
                        at: base + field.offset,
                        size: size * field.count,
                        set: set.clone(),
                        path: path.clone(),
                    });
                    continue;
                };
                if !self.inside(shapes, inner, base + field.offset + one * size, &set, &path, left) {
                    return false;
                }
            }
        }
        true
    }
}

impl Kinds {
    /// What a part of a payload is called, as `place.x`, or `its body` where a record has a body without a name.
    pub fn name_of(&self, reads: Reads, path: &[u32]) -> String {
        let mut name = String::new();
        let Reads::Shape(mut at) = reads else { return name };
        for &place in path {
            let Shape::Record(record) = &self.shapes()[at as usize] else { break };
            let field = &record.fields[place as usize];
            if !name.is_empty() && !field.name.is_empty() {
                name.push('.');
            }
            name.push_str(&field.name);
            if let Type::Shape(next) = field.holds {
                at = next;
            }
        }
        name
    }
}

/// A whole number from the bytes of one, or `None` for another type of number.
pub fn whole(number: Number, bytes: &[u8]) -> Option<i128> {
    Some(match number {
        Number::I8 => i8::from_le_bytes(bytes.try_into().ok()?) as i128,
        Number::I16 => i16::from_le_bytes(bytes.try_into().ok()?) as i128,
        Number::I32 => i32::from_le_bytes(bytes.try_into().ok()?) as i128,
        Number::I64 => i64::from_le_bytes(bytes.try_into().ok()?) as i128,
        Number::U8 | Number::Bool => *bytes.first()? as i128,
        Number::U16 => u16::from_le_bytes(bytes.try_into().ok()?) as i128,
        Number::U32 => u32::from_le_bytes(bytes.try_into().ok()?) as i128,
        Number::U64 => u64::from_le_bytes(bytes.try_into().ok()?) as i128,
        Number::F16 | Number::F32 | Number::F64 => return None,
    })
}
