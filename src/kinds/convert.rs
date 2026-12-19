//! A payload of one shape as another: what follows when a record gets a field, loses one or moves one.

use super::shape::{Field, Number, Record, Shape, Type, size_of};
use super::{Kinds, Reads};

impl Kinds {
    /// Bytes that read one way as they are when read another, field by field. Two fields are one when both say the same
    /// identity, or have the same name where either says none. A new field has its usual value, and what a field that is gone
    /// held goes with it. `None` when a value has no place in the other, or when nothing says how one of the two reads.
    pub fn convert(&self, from: Reads, to: Reads, bytes: &[u8]) -> Option<Vec<u8>> {
        if self.layout_of(from) == self.layout_of(to) {
            return Some(bytes.to_vec());
        }
        let (Reads::Shape(from), Reads::Shape(to)) = (from, to) else { return None };
        let (was, now) = (&self.shapes[from as usize], &self.shapes[to as usize]);
        let (head, tail) = bytes.split_at_checked(was.size() as usize)?;
        let mut made = vec![0; now.size() as usize];
        self.flat(from, to, head, &mut made)?;
        let body = |shape: &'_ Shape| match shape {
            Shape::Record(record) => record.fields.iter().position(|field| field.body),
            Shape::Choice(_) => None,
        };
        let (Some(one), Some(two)) = (body(was), body(now)) else { return Some(made) };
        let (Shape::Record(was), Shape::Record(now)) = (was, now) else { return None };
        if !is_one(&was.fields[one], &now.fields[two]) {
            return Some(made);
        }
        match (&was.fields[one].holds, &now.fields[two].holds) {
            (one, two) if one == two => made.extend_from_slice(tail),
            (_, Type::Bytes) => made.extend_from_slice(tail),
            (Type::List(one), Type::List(two)) => {
                let (from, to) = (size_of(one, &self.shapes)? as usize, size_of(two, &self.shapes)? as usize);
                for item in tail.chunks(from) {
                    let mut new = vec![0; to];
                    self.value(one, two, item, &mut new)?;
                    made.extend_from_slice(&new);
                }
            }
            _ => return None,
        }
        if now.partial && (!was.partial || is_set(head, one)) {
            made[two / 8] |= 1 << (two % 8);
        }
        Some(made)
    }

    fn flat(&self, from: u32, to: u32, bytes: &[u8], into: &mut [u8]) -> Option<()> {
        match (&self.shapes[from as usize], &self.shapes[to as usize]) {
            (Shape::Record(was), Shape::Record(now)) => self.record(was, now, bytes, into),
            (Shape::Choice(was), Shape::Choice(now)) => {
                let value = was.tag.whole(bytes.get(..was.tag.size() as usize)?)?;
                let one = was.cases.iter().find(|case| case.value as i128 == value)?;
                let same = |case: &&super::shape::Case| match (case.identity, one.identity) {
                    (Some(a), Some(b)) => a == b,
                    _ => case.name == one.name,
                };
                let two = now.cases.iter().find(same)?;
                into[..now.tag.size() as usize].copy_from_slice(&now.tag.of_whole(two.value as i128)?);
                match (one.record, two.record) {
                    (Some(one), Some(two)) => self.flat(one, two, &bytes[was.room as usize..], &mut into[now.room as usize..]),
                    _ => Some(()),
                }
            }
            _ => None,
        }
    }

    fn record(&self, was: &Record, now: &Record, bytes: &[u8], into: &mut [u8]) -> Option<()> {
        for (at, field) in now.fields.iter().enumerate().filter(|(_, field)| !field.body) {
            let Some(size) = size_of(&field.holds, &self.shapes) else { continue };
            let (start, size) = (field.offset as usize, size as usize);
            let old = was.fields.iter().position(|old| !old.body && is_one(old, field));
            let Some(old) = old.filter(|&old| !was.partial || is_set(bytes, old)) else {
                if let Some(usual) = field.says.usual.as_ref().filter(|_| !now.partial) {
                    into[start..start + usual.len()].copy_from_slice(usual);
                }
                continue;
            };
            let old = &was.fields[old];
            let old_size = size_of(&old.holds, &self.shapes)? as usize;
            if old.count > field.count {
                return None;
            }
            for one in 0..old.count as usize {
                let from = &bytes[old.offset as usize + one * old_size..][..old_size];
                self.value(&old.holds, &field.holds, from, &mut into[start + one * size..][..size])?;
            }
            if now.partial {
                into[at / 8] |= 1 << (at % 8);
            }
        }
        Some(())
    }

    fn value(&self, from: &Type, to: &Type, bytes: &[u8], into: &mut [u8]) -> Option<()> {
        match (from, to) {
            (one, two) if one == two => into.copy_from_slice(bytes),
            (Type::Number(Number::F32), Type::Number(Number::F64)) => {
                into.copy_from_slice(&(f32::from_le_bytes(bytes.try_into().ok()?) as f64).to_le_bytes());
            }
            (Type::Number(one), Type::Number(two)) => into.copy_from_slice(&two.of_whole(one.whole(bytes)?)?),
            (Type::Shape(one), Type::Shape(two)) if self.layouts[*one as usize] == self.layouts[*two as usize] => {
                into.copy_from_slice(bytes);
            }
            (Type::Shape(one), Type::Shape(two)) => self.flat(*one, *two, bytes, into)?,
            _ => return None,
        }
        Some(())
    }
}

fn is_set(bytes: &[u8], field: usize) -> bool {
    bytes[field / 8] & 1 << (field % 8) != 0
}

fn is_one(one: &Field, two: &Field) -> bool {
    match (one.identity, two.identity) {
        (Some(one), Some(two)) => one == two,
        _ => one.name == two.name,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(records: Vec<Record>) -> Kinds {
        let mut kinds = Kinds::default();
        records.into_iter().for_each(|record| assert!(kinds.add_shape(Shape::Record(record)).is_ok()));
        kinds
    }

    #[test]
    fn a_record_that_changed_keeps_what_its_fields_held() {
        let number = |name: &str, number, at| Field::new(name, Type::Number(number), at);
        let was = vec![number("x", Number::I16, 0), number("gone", Number::U8, 2), Field::body("name", Type::Text)];
        let mut width = number("width", Number::F32, 4);
        width.says.usual = Some(2f32.to_le_bytes().to_vec());
        let now = vec![Field::body("name", Type::Text), width, number("x", Number::I64, 8)];
        let part = vec![number("width", Number::F32, 4), number("x", Number::I32, 8), Field::body("name", Type::Text)];
        let record = |size, align, partial, fields| Record { size, align, partial, fields, ..Record::default() };
        let kinds = kinds(vec![record(4, 2, false, was), record(16, 8, false, now), record(12, 4, true, part)]);
        let old = [[0xFE, 0xFF, 9, 0].as_slice(), b"door"].concat();
        let new = [[0, 0, 0, 0].as_slice(), &2f32.to_le_bytes(), &(-2i64).to_le_bytes(), b"door"].concat();
        assert_eq!(kinds.convert(Reads::Shape(0), Reads::Shape(1), &old), Some(new));

        // Into a record whose fields may be unset, what was not there is unset, and it comes back as its usual value.
        let part = kinds.convert(Reads::Shape(0), Reads::Shape(2), &old).unwrap();
        assert_eq!(part, [[0b110, 0, 0, 0, 0, 0, 0, 0, 0xFE, 0xFF, 0xFF, 0xFF].as_slice(), b"door"].concat());
        let back = kinds.convert(Reads::Shape(2), Reads::Shape(1), &part);
        assert_eq!(back, kinds.convert(Reads::Shape(0), Reads::Shape(1), &old));

        // A number with no place in the smaller type is not cut short.
        let large = [[0, 0, 0, 0].as_slice(), &2f32.to_le_bytes(), &70_000i64.to_le_bytes()].concat();
        assert_eq!(kinds.convert(Reads::Shape(1), Reads::Shape(0), &large), None);
        assert_eq!(kinds.convert(Reads::Unknown, Reads::Shape(0), &old), None);
    }
}
