//! A payload put together from the one before it by parts: exact or refused, and taken back by a step no longer than what it was.

mod common;

use common::{BYTES, Chance, empty};
use supersource::change::{Change, Part, Step, parts};
use supersource::file::state;
use supersource::{Hash, Id, Source};

/// A part that fits a payload of these bytes.
fn part(chance: &mut Chance, before: &[u8]) -> Part {
    let length = before.len() as u64;
    match chance.up_to(5) {
        0 | 1 if length > 0 => {
            let from = chance.up_to(length);
            Part::Keep { from, count: chance.up_to(length - from + 1) }
        }
        2 if length > 0 => {
            let width = chance.one(&[1u8, 2, 4, 8]);
            let from = chance.up_to(length);
            let numbers = chance.up_to((length - from) / width as u64 + 1).min(80);
            Part::Add { from, width, differences: chance.bytes((numbers * width as u64) as usize).into() }
        }
        3 => {
            let (times, count) = (chance.up_to(60), 1 + chance.up_to(6) as usize);
            Part::Fill { times, bytes: chance.bytes(count).into() }
        }
        _ => {
            let count = chance.up_to(40) as usize;
            Part::New(chance.bytes(count).into())
        }
    }
}

/// What the parts make, worked out apart from the library: numbers are added byte by byte, with what carries.
fn by_hand(before: &[u8], parts: &[Part]) -> Vec<u8> {
    let mut out = Vec::new();
    for part in parts {
        match part {
            Part::Keep { from, count } => out.extend_from_slice(&before[*from as usize..(from + count) as usize]),
            Part::New(bytes) => out.extend_from_slice(bytes),
            Part::Fill { times, bytes } => (0..*times).for_each(|_| out.extend_from_slice(bytes)),
            Part::Add { from, width, differences } => {
                let (width, count) = (*width as usize, differences.len() / *width as usize);
                for number in 0..count {
                    let mut carry = 0;
                    for byte in 0..width {
                        let sum = before[*from as usize + number * width + byte] as u16
                            + differences[byte * count + number] as u16
                            + carry;
                        out.push(sum as u8);
                        carry = sum >> 8;
                    }
                }
            }
        }
    }
    out
}

/// The payload a turn starts from: by chance, or a run that repeats, or now and then one of chunks.
fn payload(chance: &mut Chance, turn: u64) -> Vec<u8> {
    match turn % 500 {
        0 => {
            let count = 70_000 + chance.up_to(200_000) as usize;
            chance.bytes(count)
        }
        _ if turn % 3 == 0 => {
            let times = chance.up_to(60) as usize;
            chance.bytes(8).repeat(times)
        }
        _ => {
            let count = chance.up_to(400) as usize;
            chance.bytes(count)
        }
    }
}

/// Makes one wrong thing of a right change: another payload to start from, another length, or a part that reaches outside, is no
/// number, fills with nothing or asks for more than a reader allows.
fn damaged(chance: &mut Chance, change: &Change) -> Change {
    let Change::Arrange { id, length, from, parts } = change.clone() else { unreachable!() };
    let (mut length, mut from, mut parts) = (length, from, parts);
    match chance.up_to(8) {
        0 => from.0[chance.up_to(32) as usize] ^= 1 + chance.up_to(255) as u8,
        1 => length += 1 + chance.up_to(3),
        2 if length > 0 => length -= 1,
        2 => length = 1,
        3 => {
            let place = chance.up_to(parts.len() as u64 + 1) as usize;
            parts.insert(place, Part::Keep { from: u64::MAX - chance.up_to(4), count: 9 });
            length += 9;
        }
        4 => {
            parts.push(Part::Keep { from: chance.up_to(5), count: 1 << 20 });
            length += 1 << 20;
        }
        5 => {
            parts.push(Part::Add { from: 0, width: chance.one(&[0, 3, 5, 16]), differences: vec![1; 48].into() });
            length += 48;
        }
        6 => parts.push(Part::Fill { times: 1, bytes: Box::new([]) }),
        _ => {
            let times = (1 << 40) + chance.up_to(1 << 20);
            parts.push(Part::Fill { times, bytes: vec![0; 4].into() });
            length = length.wrapping_add(times * 4);
        }
    }
    Change::Arrange { id, length, from, parts }
}

/// The node of a source that holds a payload.
fn holding(before: &[u8]) -> (Source, Id) {
    let mut source = empty(1);
    let id = source.add_last(source.root(), BYTES, before).unwrap();
    (source, id)
}

#[test]
fn a_hundred_thousand_lists_of_parts_make_what_they_say_or_are_refused_and_change_nothing() {
    let mut chance = Chance::new(108);
    let (mut source, id) = holding(&[]);
    let (mut made, mut refused) = (0, 0);
    for turn in 0..100_000u64 {
        let before = payload(&mut chance, turn);
        source.set_payload(id, &before).unwrap();
        let list: Vec<Part> = (0..chance.up_to(9)).map(|_| part(&mut chance, &before)).collect();
        let after = by_hand(&before, &list);
        let right = Change::Arrange { id, length: after.len() as u64, from: Hash::of(&before), parts: list.clone() };

        // What travels reads as it was written.
        let bytes = parts::write(after.len() as u64, Hash::of(&before), &list);
        assert_eq!(parts::read(&bytes).unwrap(), (after.len() as u64, Hash::of(&before), list));

        if chance.up_to(3) == 0 {
            let wrong = damaged(&mut chance, &right);
            let was = state(&source).unwrap();
            let step = Step { changes: vec![Change::Set { id, payload: b"in between"[..].into() }, wrong.clone()] };
            assert!(step.apply(&mut source).is_err(), "{wrong:?} of {} bytes", before.len());
            assert!(wrong.apply(&mut source).is_err());
            assert!(source.payload(id).to_vec().unwrap() == before);
            assert_eq!(state(&source).unwrap(), was);
            refused += 1;
            continue;
        }
        let back = right.apply(&mut source).unwrap();
        assert!(source.payload(id).to_vec().unwrap() == after, "turn {turn}: {right:?}");
        // The step back is never longer than the payload before.
        let [back] = &back[..] else { panic!("one change takes an arrangement back") };
        match back {
            Change::Set { payload, .. } => assert!(payload.payload().to_vec().unwrap() == before),
            Change::Arrange { length, parts, .. } => assert!(parts::size(*length, parts) < before.len() as u64),
            other => panic!("{other}"),
        }
        let again = back.apply(&mut source).unwrap();
        assert!(source.payload(id).to_vec().unwrap() == before);
        again[0].apply(&mut source).unwrap();
        assert!(source.payload(id).to_vec().unwrap() == after);
        made += 1;
    }
    assert!(made > 60_000 && refused > 30_000, "{made} made and {refused} refused");
}

#[test]
fn a_step_and_its_step_back_give_the_same_source_for_every_part() {
    let mut chance = Chance::new(7);
    let before = chance.bytes(3000);
    let lists: Vec<Vec<Part>> = vec![
        vec![Part::Keep { from: 1000, count: 2000 }, Part::Keep { from: 0, count: 1000 }],
        vec![Part::New(chance.bytes(500).into())],
        vec![Part::Add { from: 0, width: 4, differences: chance.bytes(3000).into() }],
        vec![Part::Fill { times: 750, bytes: vec![0, 0, 0, 255].into() }],
        vec![
            Part::Keep { from: 8, count: 992 },
            Part::Fill { times: 2, bytes: vec![1, 2].into() },
            Part::Add { from: 1000, width: 2, differences: vec![1; 1000].into() },
            Part::New(vec![9; 3].into()),
            Part::Keep { from: 1000, count: 2000 },
        ],
    ];
    for list in lists {
        let (mut source, id) = holding(&before);
        let was = state(&source).unwrap();
        let after = by_hand(&before, &list);
        let step = Step { changes: vec![Change::Arrange { id, length: after.len() as u64, from: Hash::of(&before), parts: list }] };
        let back = step.apply(&mut source).unwrap();
        let now = state(&source).unwrap();
        assert!(source.payload(id).to_vec().unwrap() == after);
        let again = back.apply(&mut source).unwrap();
        assert_eq!(state(&source).unwrap(), was);
        again.apply(&mut source).unwrap();
        assert_eq!(state(&source).unwrap(), now);
    }
    // Kept bytes that moved are found where they went, so taking a move back costs a few parts.
    let (mut source, id) = holding(&before);
    let moved = Change::Arrange {
        id,
        length: 3000,
        from: Hash::of(&before),
        parts: vec![Part::Keep { from: 1000, count: 2000 }, Part::Keep { from: 0, count: 1000 }],
    };
    let back = moved.apply(&mut source).unwrap();
    assert!(
        matches!(&back[..], [Change::Arrange { parts, .. }] if *parts == [Part::Keep { from: 2000, count: 1000 }, Part::Keep { from: 0, count: 2000 }])
    );
}
