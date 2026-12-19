//! Two changes to one payload as one. A record goes field by field, a list item by item and a text word by word.

use super::compare::{item_regions, text_regions};
use super::regions::{Part, Region, together};
use crate::kinds::units::{Body, Units};

/// What came of it.
#[derive(Default)]
pub(super) struct Joined {
    pub bytes: Vec<u8>,
    /// The fields both changed to something else, where ours stands, by their places from the record down. None is the whole.
    pub apart: Vec<Vec<u32>>,
    /// Whether a change of each is in it.
    pub both: bool,
}

/// Which of the two a part is taken from.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Takes {
    Same,
    Ours,
    Theirs,
    Apart,
}

fn takes<T: PartialEq + ?Sized>(was: &T, ours: &T, theirs: &T) -> Takes {
    if theirs == was {
        if ours == was { Takes::Same } else { Takes::Ours }
    } else if ours == was {
        Takes::Theirs
    } else if ours == theirs {
        Takes::Same
    } else {
        Takes::Apart
    }
}

pub(super) fn join(units: Option<&Units>, was: &[u8], ours: &[u8], theirs: &[u8]) -> Joined {
    let fits = |units: &&Units| [was, ours, theirs].iter().all(|bytes| units.fits(bytes.len() as u64));
    let Some(units) = units.filter(fits) else {
        let takes = takes(was, ours, theirs);
        let bytes = if takes == Takes::Theirs { theirs } else { ours }.to_vec();
        return Joined { bytes, apart: if takes == Takes::Apart { vec![Vec::new()] } else { Vec::new() }, both: false };
    };
    let size = units.size as usize;
    let mut joined = Joined { bytes: ours[..size].to_vec(), ..Joined::default() };
    let (mut of_ours, mut of_theirs) = (false, false);
    let mut note = |takes: Takes| {
        of_ours |= takes == Takes::Ours;
        of_theirs |= takes == Takes::Theirs;
    };

    // Bits that say a field is set are worked out again from where each field was taken. One that holds others is set when one
    // of those is.
    for &(at, bit) in units.head.iter().flat_map(|unit| &unit.set).chain(&units.body_set) {
        joined.bytes[at as usize] &= !bit;
    }
    // The sides of a grid and its items are one change when either side changed how long a side is.
    let side = |at: usize| &units.head[at];
    let same_side = |bytes: &[u8], at: usize| bytes[span(side(at))] == was[span(side(at))];
    let grid = units.sides.iter().any(|&at| !same_side(ours, at) || !same_side(theirs, at));
    let grid = grid.then(|| {
        let of = |bytes: &[u8]| -> Vec<u8> {
            let sides = units.sides.iter().flat_map(|&at| bytes[span(side(at))].to_vec());
            sides.chain(bytes[size..].iter().copied()).collect()
        };
        takes(&of(was), &of(ours), &of(theirs))
    });

    for (at, unit) in units.head.iter().enumerate() {
        let of = |bytes: &'_ [u8]| -> (Vec<u8>, bool) {
            (bytes[span(unit)].to_vec(), unit.set.iter().all(|&(at, bit)| bytes[at as usize] & bit != 0))
        };
        let of_grid = grid.filter(|_| units.sides.contains(&at));
        let takes = of_grid.unwrap_or_else(|| takes(&of(was), &of(ours), &of(theirs)));
        note(takes);
        if takes == Takes::Apart && of_grid.is_none() {
            joined.apart.push(unit.path.clone());
        }
        let from = if takes == Takes::Theirs { theirs } else { ours };
        joined.bytes[span(unit)].copy_from_slice(&from[span(unit)]);
        for &(at, bit) in &unit.set {
            joined.bytes[at as usize] |= from[at as usize] & bit;
        }
    }

    let (was, mine, yours) = (&was[size..], &ours[size..], &theirs[size..]);
    let whole = grid.unwrap_or_else(|| takes(was, mine, yours));
    let mut body_from = if whole == Takes::Theirs { theirs } else { ours };
    if whole != Takes::Apart || grid.is_some() {
        note(whole);
        joined.bytes.extend_from_slice(if whole == Takes::Theirs { yours } else { mine });
        if whole == Takes::Apart {
            joined.apart.push(vec![units.body_field]);
        }
    } else {
        let (bytes, left_out, used) = body(&units.body, was, mine, yours);
        joined.bytes.extend_from_slice(&bytes);
        if left_out {
            joined.apart.push(vec![units.body_field]);
        }
        note(Takes::Ours);
        if used {
            note(Takes::Theirs);
            body_from = theirs;
        }
    }
    if let Some((at, bit)) = units.body_set {
        joined.bytes[at as usize] |= body_from[at as usize] & bit;
    }
    joined.both = of_ours && of_theirs;
    joined
}

fn span(unit: &crate::kinds::units::Unit) -> std::ops::Range<usize> {
    unit.at as usize..(unit.at + unit.size) as usize
}

/// A body both changed. Answers it, whether something of theirs was left out, and whether something of theirs is in it.
///
/// Items of a list are things of their own, so where both changed the same ones the others of theirs are still taken. A text
/// makes sense as a whole, so one with a place both changed stays ours.
fn body(body: &Body, was: &[u8], ours: &[u8], theirs: &[u8]) -> (Vec<u8>, bool, bool) {
    let texts = (std::str::from_utf8(was), std::str::from_utf8(ours), std::str::from_utf8(theirs));
    let regions: (Vec<Region>, Vec<Region>) = match (body, texts) {
        (Body::Text, (Ok(was), Ok(ours), Ok(theirs))) => (text_regions(was, ours), text_regions(was, theirs)),
        (Body::Items(size), _) => (item_regions(was, ours, *size as usize), item_regions(was, theirs, *size as usize)),
        _ => return (ours.to_vec(), true, false),
    };
    let alike = |one: &Region, two: &Region| ours[one.from..][..one.added] == theirs[two.from..][..two.added];
    let (parts, left_out) = together(was.len(), &regions.0, &regions.1, &alike);
    if left_out > 0 && *body == Body::Text {
        return (ours.to_vec(), true, false);
    }
    let mut bytes = Vec::with_capacity(ours.len() + theirs.len() - was.len().min(theirs.len()));
    for part in &parts {
        bytes.extend_from_slice(match *part {
            Part::Was(from, to) => &was[from..to],
            Part::Ours(from, to) => &ours[from..to],
            Part::Theirs(from, to) => &theirs[from..to],
        });
    }
    let used = left_out < regions.1.len();
    (bytes, left_out > 0, used)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kinds::shape::{Field, Number, Record, Shape, Type};
    use crate::kinds::{Kinds, Reads};

    fn units(records: Vec<Record>) -> Units {
        let mut kinds = Kinds::default();
        let last = records.into_iter().map(|record| kinds.add_shape(Shape::Record(record)).unwrap()).last().unwrap();
        Units::of(&kinds, Reads::Shape(last)).unwrap()
    }

    fn number(name: &str, number: Number, at: u64) -> Field {
        Field::new(name, Type::Number(number), at)
    }

    #[test]
    fn a_record_goes_field_by_field_and_one_that_changes_as_one_goes_whole() {
        let point = |together| Record {
            together,
            size: 4,
            align: 2,
            fields: vec![number("x", Number::I16, 0), number("y", Number::I16, 2)],
            ..Record::default()
        };
        let node = Record {
            size: 6,
            align: 2,
            fields: vec![Field::new("at", Type::Shape(0), 0), number("turn", Number::I16, 4), Field::body("name", Type::Text)],
            ..Record::default()
        };
        let apart = units(vec![point(false), node.clone()]);
        let joined = join(Some(&apart), b"aabbccred door", b"AAbbccred gate", b"aaBBccblue door");
        assert_eq!((joined.bytes.as_slice(), joined.apart.len(), joined.both), (b"AABBccblue gate".as_slice(), 0, true));
        let joined = join(Some(&apart), b"aabbcc", b"AAbbcc", b"XXbbCC");
        assert_eq!((joined.bytes.as_slice(), joined.apart), (b"AAbbCC".as_slice(), vec![vec![0, 0]]));
        let whole = units(vec![point(true), node]);
        let joined = join(Some(&whole), b"aabbcc", b"AAbbcc", b"aaBBCC");
        assert_eq!((joined.bytes.as_slice(), joined.apart), (b"AAbbCC".as_slice(), vec![vec![0]]));
        // Bytes nothing is said of go whole, and so does a text with one place both changed.
        assert_eq!(join(None, b"aabbcc", b"AAbbcc", b"aabbCC").apart, [vec![]]);
        let joined = join(Some(&whole), b"aabbccthe red door", b"aabbccthe blue door", b"aabbccthe green gate");
        assert_eq!((joined.bytes.as_slice(), joined.apart), (b"aabbccthe blue door".as_slice(), vec![vec![2]]));
    }

    #[test]
    fn unset_fields_are_changes_like_others() {
        let fields = vec![number("x", Number::U8, 1), number("y", Number::U8, 2), Field::body("name", Type::Text)];
        let units = units(vec![Record { partial: true, size: 3, align: 1, fields, ..Record::default() }]);
        // We set y and they unset x.
        assert_eq!(join(Some(&units), &[1, 5, 0], &[3, 5, 7], &[0, 0, 0]).bytes, [2, 0, 7]);
        // We set y and they set y to something else, and gave it a name.
        let joined = join(Some(&units), &[1, 5, 0], &[3, 5, 7], &[7, 5, 8, b'n']);
        assert_eq!((joined.bytes, joined.apart), (vec![7, 5, 7, b'n'], vec![vec![1]]));
    }

    #[test]
    fn a_picture_goes_by_its_pixels_until_its_size_changes() {
        let mut pixels = Field::body("pixels", Type::List(Box::new(Type::Number(Number::U16))));
        pixels.says.sides = vec![0, 1];
        let fields = vec![number("width", Number::U8, 0), number("height", Number::U8, 1), pixels];
        let units = units(vec![Record { size: 2, align: 2, fields, ..Record::default() }]);
        let was = [2, 2, 0, 0, 0, 0, 0, 0, 0, 0];
        let ours = [2, 2, 1, 1, 0, 0, 1, 1, 0, 0];
        let theirs = [2, 2, 0, 0, 0, 0, 2, 2, 2, 2];
        let joined = join(Some(&units), &was, &ours, &theirs);
        assert_eq!((joined.bytes, joined.apart), (vec![2, 2, 1, 1, 0, 0, 1, 1, 2, 2], vec![vec![2]]));
        // A picture they made smaller is one change, which our stroke does not go into.
        let joined = join(Some(&units), &was, &ours, &[1, 2, 0, 0, 0, 0]);
        assert_eq!((joined.bytes, joined.apart), (ours.to_vec(), vec![vec![2]]));
        assert_eq!(join(Some(&units), &was, &was, &[1, 2, 0, 0, 0, 0]).bytes, [1, 2, 0, 0, 0, 0]);
    }
}
