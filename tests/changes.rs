//! Changes as things of their own: what makes one state of another, what takes it back, and how it lies in bytes and in a file.

mod common;

use common::{BYTES, ByHand, Chance, FOLDER, PLACE, TAG, edit, empty, made, same};
use supersource::change::{Change, Changes, Known, Note, Over, Step, between, graft};
use supersource::kinds::shape::{Field, Number, Record, Shape, Type};
use supersource::kinds::{Name, Of, Reads, facts};
use supersource::{Id, Kind, Relation, Source, SourceId, file, file::state, tree};

#[test]
fn the_step_between_two_states_makes_the_second_and_takes_itself_back() {
    let mut chance = Chance::new(11);
    for turn in 0..60 {
        let (mut first, before) = made(20 + turn * 3, &mut chance);
        let (mut second, mut after) = (first.clone(), before.clone());
        edit(&mut second, &mut after, &mut chance, [1, 5, 60, 400][turn % 4]);
        let state = (file::state(&first).unwrap(), file::state(&second).unwrap());

        let step = between(&mut first, &second).unwrap();
        let back = step.apply(&mut first).unwrap();
        same(&first, &after);
        assert_eq!(file::state(&first).unwrap(), state.1);
        let again = back.apply(&mut first).unwrap();
        same(&first, &before);
        assert_eq!(file::state(&first).unwrap(), state.0);
        again.apply(&mut first).unwrap();
        same(&first, &after);
        assert!(between(&mut first, &second).unwrap().is_empty());
    }
}

#[test]
fn a_step_is_the_same_after_its_bytes_also_in_a_source_that_knows_none_of_its_kinds() {
    let mut chance = Chance::new(12);
    for turn in 0..40 {
        let (mut first, _) = made(30, &mut chance);
        let (mut second, mut after) = (first.clone(), ByHand::of(&first));
        edit(&mut second, &mut after, &mut chance, 1 + turn * 4);
        let mut step = between(&mut first, &second).unwrap();
        step.note = Some(Note { kind: FOLDER, payload: b"Moved the door"[..].into() });

        let bytes = step.write(&first.kinds, &mut Known::of(&first)).unwrap();
        assert_eq!(Step::read(&bytes, &mut first.kinds).unwrap(), step);
        let mut strange = Source::new(SourceId([1; 16]));
        let told = step.write(&first.kinds, &mut Known::default()).unwrap();
        let read = Step::read(&told, &mut strange.kinds).unwrap();
        assert_eq!(read.write(&strange.kinds, &mut Known::default()).unwrap(), told);

        // No bytes make the reader do worse than refuse.
        for _ in 0..60 {
            let mut broken = bytes.clone();
            let at = chance.up_to(broken.len() as u64) as usize;
            match chance.up_to(3) {
                0 => broken[at] = chance.next() as u8,
                1 => broken[at] ^= 1 << chance.up_to(8),
                _ => broken.truncate(at),
            }
            let mut source = first.clone();
            if let Ok(step) = Step::read(&broken, &mut source.kinds) {
                let _ = step.apply(&mut source);
            }
        }
    }
}

#[test]
fn a_step_that_is_refused_leaves_the_source_as_it_was() {
    let mut chance = Chance::new(13);
    for turn in 0..40 {
        let (mut source, hand) = made(40, &mut chance);
        let (mut other, mut after) = (source.clone(), hand.clone());
        edit(&mut other, &mut after, &mut chance, 30);
        let mut step = between(&mut source, &other).unwrap();
        let state = file::state(&source).unwrap();
        let place = turn * step.changes.len() / 40;
        step.changes.insert(place, Change::Move { id: source.root(), parent: source.root(), place: 0 });
        assert!(step.apply(&mut source).is_err());
        same(&source, &hand);
        assert_eq!(file::state(&source).unwrap(), state);
    }
}

/// A folder with this many children, numbered from 2 up.
fn folder(children: u64) -> Source {
    let mut source = empty(1);
    for at in 0..children {
        source.add_last(source.root(), FOLDER, format!("file {at}").as_bytes()).unwrap();
    }
    source
}

#[test]
fn a_step_says_no_more_than_what_changed() {
    let mut first = folder(100);
    let mut second = first.clone();
    let root = first.root();
    // One child taken to the front is one move, however many it passes.
    second.move_to(Id::new(90), root, 0).unwrap();
    let step = between(&mut first, &second).unwrap();
    assert_eq!(step.changes, [Change::Move { id: Id::new(90), parent: root, place: 0 }]);

    // A field of a record is the bytes of that field.
    let mut first = empty(1);
    let place = first.add_last(root, PLACE, &[7; 12]).unwrap();
    let mut second = first.clone();
    second.set_payload(place, &[7, 7, 7, 7, 1, 2, 3, 4, 7, 7, 7, 7]).unwrap();
    let step = between(&mut first, &second).unwrap();
    assert_eq!(step.changes, [Change::Splice { id: place, at: 4, count: 4, bytes: [1, 2, 3, 4].into() }]);

    // A text changes by its words.
    let was = "The door at the end of the hall is shut, and nobody has opened it since the winter.";
    first.set_payload(root, was.as_bytes()).unwrap();
    let mut second = first.clone();
    second.set_payload(root, was.replace("shut", "open").replace("winter", "spring").as_bytes()).unwrap();
    second.set_payload(place, &[7; 12]).unwrap();
    let step = between(&mut first, &second).unwrap();
    assert_eq!(step.changes.len(), 2);
    assert!(matches!(&step.changes[0], Change::Splice { bytes, .. } if **bytes == *b"spring"));
    assert!(matches!(&step.changes[1], Change::Splice { bytes, .. } if **bytes == *b"open"));

    // One byte of a large payload does not bring the rest along.
    let blob = first.add_last(root, BYTES, &Chance::new(1).bytes(3_000_000)).unwrap();
    let mut second = first.clone();
    second.splice(blob, 1_500_000, 1, &[1, 2, 3]).unwrap();
    let step = between(&mut first, &second).unwrap();
    assert!(step.write(&first.kinds, &mut Known::of(&first)).unwrap().len() < 120);
}

#[test]
fn a_node_that_goes_takes_nothing_along_that_stays() {
    let mut first = folder(0);
    let root = first.root();
    let outer = first.add_last(root, FOLDER, b"outer").unwrap();
    let inner = first.add_last(outer, FOLDER, b"inner").unwrap();
    let leaf = first.add_last(inner, FOLDER, b"leaf").unwrap();
    // The inner one now holds the outer, and the leaf is out of both.
    let mut second = first.clone();
    second.move_to(inner, root, 0).unwrap();
    second.move_to(outer, inner, 0).unwrap();
    second.move_to(leaf, root, 0).unwrap();
    let wanted = ByHand::of(&second);
    between(&mut first, &second).unwrap().apply(&mut first).unwrap();
    same(&first, &wanted);
    second.delete(inner).unwrap();
    let wanted = ByHand::of(&second);
    let step = between(&mut first, &second).unwrap();
    assert_eq!(step.changes, [Change::Delete { id: inner }]);
    step.apply(&mut first).unwrap();
    same(&first, &wanted);
}

#[test]
fn what_is_said_of_a_kind_is_a_change_too() {
    let mut first = empty(1);
    let root = first.root();
    let place = first.add_last(root, PLACE, &[1; 12]).unwrap();
    let mut second = first.clone();
    // The record gets a field, and its nodes their bytes.
    let fields = ["x", "y", "z", "turn"];
    let fields = fields.iter().zip(0..).map(|(name, at)| Field::new(name, Type::Number(Number::F32), at * 4)).collect();
    let shape = Record { size: 16, align: 4, fields, name: "Place".into(), ..Record::default() };
    let shape = second.kinds.add_shape(Shape::Record(shape)).unwrap();
    second.say(Of::Kind(PLACE), "spot", facts::ABOUT, Reads::Shape(shape));
    second.set_payload(place, &[1; 16]).unwrap();
    let new = second.kinds.use_kind(Name::made(SourceId([9; 16]), "lamp"), "lamp");
    second.add_last(root, new, &[]).unwrap();

    let states = [file::state(&first).unwrap(), file::state(&second).unwrap()];
    let step = between(&mut first, &second).unwrap();
    assert!(matches!(&step.changes[0], Change::Say { of: Of::Kind(PLACE), about } if about.label == "spot"));
    let bytes = step.write(&first.kinds, &mut Known::of(&first)).unwrap();
    let mut far = empty(1);
    far.add_as(place, root, 0, PLACE, &[1; 12]).unwrap();
    let read = Step::read(&bytes, &mut far.kinds).unwrap();
    let back = read.apply(&mut far).unwrap();
    assert_eq!(file::state(&far).unwrap(), states[1]);
    assert_eq!(far.kinds.kind(PLACE).label, "spot");
    assert!(between(&mut far, &second).unwrap().is_empty());
    back.apply(&mut far).unwrap();
    assert_eq!(file::state(&far).unwrap(), states[0]);
    assert_eq!(far.kinds.kind(PLACE).label, "place");

    // A kind can't be told to be another.
    let about = first.kinds.kind(TAG).clone();
    assert!(Change::Say { of: Of::Kind(PLACE), about: Box::new(about) }.apply(&mut first).is_err());
}

#[test]
fn a_file_of_changes_holds_every_step_that_was_written_whole() {
    let path = std::env::temp_dir().join(format!("supersource-changes-{}.ssc", std::process::id()));
    let mut chance = Chance::new(14);
    let (start, _) = made(60, &mut chance);
    let (mut source, mut hand) = (start.clone(), ByHand::of(&start));
    let mut changes = Changes::create(&path, &source, Over::of(&source).unwrap()).unwrap();
    let mut states = vec![(file::state(&source).unwrap(), std::fs::metadata(&path).unwrap().len())];
    for _ in 0..12 {
        let mut after = source.clone();
        if chance.up_to(3) == 0 {
            let kind = after.kinds.use_kind(Name::new(SourceId([8; 16]), chance.up_to(4)), "new");
            let id = after.add_last(after.root(), kind, b"!").unwrap();
            after.connect(id, 0, Relation(1), id, &[]).unwrap();
            hand = ByHand::of(&after);
        }
        edit(&mut after, &mut hand, &mut chance, 10);
        let step = between(&mut source, &after).unwrap();
        step.apply(&mut source).unwrap();
        changes.append(&step, &source).unwrap();
        states.push((file::state(&source).unwrap(), std::fs::metadata(&path).unwrap().len()));
    }
    drop(changes);

    let whole = std::fs::read(&path).unwrap();
    let mut read = Changes::open(&path).unwrap();
    let mut again = start.clone();
    let back = read.replay(&mut again).unwrap();
    same(&again, &hand);
    assert!(read.replay(&mut again).is_err(), "the changes stand on another state");
    for step in back.iter().rev() {
        step.apply(&mut again).unwrap();
    }
    assert_eq!(file::state(&again).unwrap(), states[0].0);

    // Cut anywhere, it reads as the last step that was whole, and goes on from there.
    for _ in 0..60 {
        let cut = states[0].1 + chance.up_to(whole.len() as u64 - states[0].1);
        std::fs::write(&path, &whole[..cut as usize]).unwrap();
        let steps = states.iter().rposition(|&(_, length)| length <= cut).unwrap();
        let mut read = Changes::open(&path).unwrap();
        assert_eq!((read.len(), read.torn), (steps, cut - states[steps].1));
        let mut again = start.clone();
        read.replay(&mut again).unwrap();
        assert_eq!(file::state(&again).unwrap(), states[steps].0);
        let step = Step { note: None, changes: vec![Change::Retype { id: again.root(), kind: Kind(2) }] };
        step.apply(&mut again).unwrap();
        read.append(&step, &again).unwrap();
        drop(read);
        let read = Changes::open(&path).unwrap();
        assert_eq!((read.len(), read.torn), (steps + 1, 0));
    }
    assert!(file::File::open(&path).is_err());
    std::fs::remove_file(&path).unwrap();
}

#[test]
fn a_part_of_one_state_goes_into_another_under_its_ids() {
    let mut chance = Chance::new(95);
    for _ in 0..40 {
        let mut common = empty(1);
        let mut by_hand = ByHand::of(&common);
        edit(&mut common, &mut by_hand, &mut chance, 150);
        let (mut into, mut from) = (common.clone(), common.clone());
        edit(&mut into, &mut by_hand.clone(), &mut chance, 20);
        edit(&mut from, &mut by_hand.clone(), &mut chance, 20);
        let mut made = 0;
        let ids: Vec<Id> = from.walk(from.root()).skip(1).collect();
        for _ in 0..60 {
            let root = chance.one(&ids);
            let before = into.clone();
            match graft(&mut into, &from, &[root]) {
                Ok(step) => {
                    made += 1;
                    assert_eq!(tree::hash(&into, root).unwrap(), tree::hash(&from, root).unwrap());
                    assert_eq!(into.parent(root), from.parent(root));
                    // What is neither the part nor was it is as before.
                    let part: Vec<Id> = from.walk(root).chain(before.walk(root)).collect();
                    for id in before.walk(before.root()).filter(|id| !part.contains(id)) {
                        assert!(into.payload(id) == before.payload(id) && into.parent(id) == before.parent(id));
                    }
                    let back = before.clone();
                    let mut again = back.clone();
                    step.apply(&mut again).unwrap();
                    assert_eq!(state(&again).unwrap(), state(&into).unwrap());
                }
                Err(why) => {
                    assert!(!why.is_empty());
                    assert_eq!(state(&into).unwrap(), state(&before).unwrap());
                }
            }
        }
        assert!(made > 5, "{made} of 60");
    }
}

#[test]
fn a_part_that_would_leave_something_dangling_is_refused_with_every_reason() {
    let mut into = empty(1);
    let root = into.root();
    let add = |source: &mut Source, under: Id, text: &str| source.add_last(under, FOLDER, text.as_bytes()).unwrap();
    let (one, two) = (add(&mut into, root, "one"), add(&mut into, root, "two"));
    let inside = add(&mut into, one, "inside");
    let mut from = into.clone();
    let new = add(&mut from, two, "new");
    from.connect(one, 0, Relation(0), new, &[]).unwrap();
    from.delete(inside).unwrap();
    into.connect(two, 0, Relation(0), inside, &[]).unwrap();
    let why = graft(&mut into, &from, &[one]).unwrap_err();
    assert_eq!(why, [format!("{one} points at {new}, which is not there"), format!("{two} points at {inside}, which would go")]);
    assert!(graft(&mut into, &from, &[new, new]).unwrap_err()[0].contains("named twice"));
    assert!(graft(&mut into, &from, &[Id::new(99)]).unwrap_err()[0].contains("neither"));
    assert!(graft(&mut into, &empty(2), &[one]).unwrap_err()[0].contains("two sources"));
    // With both of them nothing is left dangling.
    graft(&mut into, &from, &[one, two]).unwrap();
    assert_eq!(state(&into).unwrap(), state(&from).unwrap());
}
