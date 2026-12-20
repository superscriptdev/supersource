//! Changes as things of their own: what makes one state of another, and what takes it back.

mod common;

use common::{BYTES, ByHand, Chance, FOLDER, PLACE, TAG, edit, empty, made, same};
use supersource::change::{Change, between, follow, graft};
use supersource::kinds::shape::{Field, Number, Record, Shape, Type};
use supersource::kinds::{Identity, Of, Reads, facts};
use supersource::{Id, Relation, Source, SourceId, file, file::state, tree};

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

/// A copy is brought up to its source by looking at what changed alone, as often as somebody asks.
#[test]
fn a_copy_follows_its_source() {
    let mut chance = Chance::new(17);
    for turn in 0..60 {
        let (mut source, mut hand) = made(20 + turn * 3, &mut chance);
        let mut copy = source.clone();
        for count in [1, 0, 5, 60, 200] {
            let (since, before) = (source.now(), hand.clone());
            let states = (file::state(&source).unwrap(), copy.next_id());
            edit(&mut source, &mut hand, &mut chance, count);
            let changed = source.since(since).unwrap();
            assert!(count > 0 || changed.is_empty());
            let now = file::state(&source).unwrap();
            let whole = between(&mut copy.clone(), &source).unwrap();
            let made = follow(&mut copy, &source, since).unwrap();
            assert_eq!(made.step.changes.len(), whole.changes.len());
            same(&copy, &hand);
            assert_eq!(file::state(&copy).unwrap(), now);
            let mut other = copy.clone();
            made.back.apply(&mut other).unwrap();
            same(&other, &before);
            assert_eq!(file::state(&other).unwrap(), states.0);
            assert!(other.since(since).is_none(), "a copy has moments of its own");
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
    assert_eq!(step.changes, [Change::Splice { id: blob, at: 1_500_000, count: 1, bytes: [1, 2, 3].into() }]);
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
    second.say(Of::Kind(PLACE), "spot", facts::ORDERED, Reads::Shape(shape));
    second.set_payload(place, &[1; 16]).unwrap();
    let new = second.kinds.use_kind(Identity::made(SourceId([9; 16]), "lamp"), "lamp");
    second.add_last(root, new, &[]).unwrap();

    let states = [file::state(&first).unwrap(), file::state(&second).unwrap()];
    let step = between(&mut first, &second).unwrap();
    assert!(matches!(&step.changes[0], Change::Say { of: Of::Kind(PLACE), about } if about.name == "spot"));
    let back = step.apply(&mut first).unwrap();
    assert_eq!(file::state(&first).unwrap(), states[1]);
    assert_eq!(first.kinds.kind(PLACE).name, "spot");
    assert!(between(&mut first, &second).unwrap().is_empty());
    back.apply(&mut first).unwrap();
    assert_eq!(file::state(&first).unwrap(), states[0]);
    assert_eq!(first.kinds.kind(PLACE).name, "place");

    // A kind can't be told to be another.
    let about = first.kinds.kind(TAG).clone();
    assert!(Change::Say { of: Of::Kind(PLACE), about: Box::new(about) }.apply(&mut first).is_err());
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
                Ok(done) => {
                    made += 1;
                    assert_eq!(tree::hash(&into, root).unwrap(), tree::hash(&from, root).unwrap());
                    assert_eq!(into.parent(root), from.parent(root));
                    // What is neither the chunk nor was it is as before.
                    let chunk: Vec<Id> = from.walk(root).chain(before.walk(root)).collect();
                    for id in before.walk(before.root()).filter(|id| !chunk.contains(id)) {
                        assert!(into.payload(id) == before.payload(id) && into.parent(id) == before.parent(id));
                    }
                    let mut again = into.clone();
                    done.back.apply(&mut again).unwrap();
                    assert_eq!(state(&again).unwrap(), state(&before).unwrap());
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
