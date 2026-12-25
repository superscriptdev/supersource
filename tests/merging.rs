//! Two states that came from one, merged: what only one side changed is taken, and nothing of either is lost without a word.

mod common;

use common::{BYTES, ByHand, Chance, FOLDER, LIBRARY, PLACE, TAG, edit, empty, made, same};
use std::cell::Cell;
use std::collections::HashSet;
use supersource::change::{Decision, How, Merged, What, merge};
use supersource::file::{self, How as Written};
use supersource::kinds::shape::{Field, Number, Record, Shape, Type};
use supersource::kinds::{Identity, Of, Reads, facts};
use supersource::{Id, Kind, Payload, Relation, Source};

const USES: Relation = Relation(1);

/// Merges what two people did to one source, each in a copy of it. Theirs gives out ids from 1000.
fn merged(common: &Source, ours: impl FnOnce(&mut Source), theirs: impl FnOnce(&mut Source)) -> Merged {
    let (mut one, mut two) = (common.clone(), common.clone());
    two.number_from(1000).unwrap();
    ours(&mut one);
    theirs(&mut two);
    merge(common, &one, &two).unwrap()
}

fn add(source: &mut Source, parent: Id, place: usize, name: &[u8]) {
    source.add(parent, place, FOLDER, name).unwrap();
}

fn text(source: &Source, id: Id) -> String {
    String::from_utf8(source.payload(id).to_vec().unwrap()).unwrap()
}

/// The children of a node by what they are called.
fn row(source: &Source, id: Id) -> String {
    source.children(id).map(|child| text(source, child)).collect::<Vec<_>>().join(" ")
}

fn said(merged: &Merged) -> Vec<(Id, What, How)> {
    merged.decisions.iter().map(|one| (one.node, one.what.clone(), one.how)).collect()
}

/// A root with a folder for each word, and the ids of those.
fn folders(words: &str) -> (Source, Id, [Id; 5]) {
    let mut source = empty(1);
    let root = source.root();
    let mut ids = [Id::NONE; 5];
    for (id, word) in ids.iter_mut().zip(words.split_whitespace()) {
        *id = source.add_last(root, FOLDER, word.as_bytes()).unwrap();
    }
    (source, root, ids)
}

#[test]
fn what_one_side_changed_is_taken_and_needs_no_word() {
    let (mut common, root, ids) = folders("a b c d e");
    common.connect(ids[4], 0, USES, Id::NONE, b"lamp").unwrap();
    let result = merged(
        &common,
        |ours| {
            ours.set_payload(ids[0], b"A").unwrap();
            ours.delete(ids[1]).unwrap();
        },
        |theirs| {
            theirs.set_payload(ids[2], b"C").unwrap();
            theirs.retype(ids[2], BYTES).unwrap();
            theirs.move_to(ids[3], ids[0], 0).unwrap();
            theirs.disconnect(ids[4], 0).unwrap();
            theirs.connect(ids[4], 0, USES, ids[0], b"lamp").unwrap();
        },
    );
    let here = &result.source;
    assert_eq!((row(here, root), row(here, ids[0])), ("A C e".into(), "d".into()));
    assert_eq!(here.kind(ids[2]), Some(BYTES));
    assert_eq!(here.references(ids[4]).map(|one| (one.target, one.data)).collect::<Vec<_>>(), [(ids[0], &b"lamp"[..])]);
    assert_eq!(said(&result), []);
}

#[test]
fn a_node_they_made_keeps_its_id_where_ours_has_no_use_for_it() {
    let (common, root, ids) = folders("a");
    let mut ours = common.clone();
    let mut theirs = common.clone();
    let mine = ours.add_last(root, FOLDER, b"mine").unwrap();
    let yours = theirs.add_last(root, FOLDER, b"yours").unwrap();
    let inside = theirs.add_last(yours, FOLDER, b"inside").unwrap();
    theirs.connect(ids[0], 0, USES, inside, &[]).unwrap();
    theirs.connect(inside, 0, USES, yours, b"up").unwrap();
    assert_eq!(mine, yours);
    let result = merge(&common, &ours, &theirs).unwrap();
    let new = result.ids[&yours];
    assert_eq!(new.number(), theirs.next_id());
    assert_eq!(result.ids.len(), 1);
    let here = &result.source;
    assert_eq!((row(here, root), row(here, new)), ("a mine yours".into(), "inside".into()));
    assert_eq!(here.references(ids[0]).next().unwrap().target, inside);
    assert_eq!(here.references(inside).next().unwrap().target, new);

    // An id that a reference here names belonged to a node that is gone, and stays that one's.
    let mut ours = common.clone();
    ours.connect(ids[0], 0, USES, yours, &[]).unwrap();
    let result = merge(&common, &ours, &theirs).unwrap();
    assert!(result.ids.contains_key(&yours));
}

#[test]
fn work_that_both_took_in_is_there_once() {
    let (common, root, _) = folders("a");
    let mut ours = common.clone();
    let lamp = ours.add_last(root, FOLDER, b"lamp").unwrap();
    ours.add_last(lamp, FOLDER, b"bulb").unwrap();
    let mut theirs = ours.clone();
    theirs.number_from(1000).unwrap();
    theirs.add_last(root, FOLDER, b"door").unwrap();
    ours.add_last(root, FOLDER, b"key").unwrap();
    let result = merge(&common, &ours, &theirs).unwrap();
    assert_eq!(row(&result.source, root), "a lamp key door");
    assert_eq!(result.source.children(lamp).len(), 1);
}

#[test]
fn a_child_they_added_keeps_its_place_and_ours_comes_first_where_both_added_one() {
    let (common, root, ids) = folders("a b c d");
    for (place, wanted) in [(0, "X Y a b c d"), (1, "a X Y b c d"), (2, "a b X Y c d"), (4, "a b c d X Y")] {
        let add = |name: &'static [u8]| move |side: &mut Source| drop(side.add(root, place, FOLDER, name));
        assert_eq!(row(&merged(&common, add(b"X"), add(b"Y")).source, root), wanted);
    }
    // After one that is gone, it follows the nearest before it that is left.
    let result = merged(
        &common,
        |ours| ours.delete(ids[2]).unwrap(),
        |theirs| {
            for name in [b"3", b"2", b"1"] {
                theirs.add(root, 3, FOLDER, name).unwrap();
            }
        },
    );
    assert_eq!(row(&result.source, root), "a b 1 2 3 d");
    // Their reorder stands beside what either added.
    let result = merged(
        &common,
        |ours| add(ours, root, 2, b"X"),
        |theirs| {
            theirs.move_to(ids[0], root, 4).unwrap();
            theirs.add(root, 1, FOLDER, b"Y").unwrap();
        },
    );
    assert_eq!(row(&result.source, root), "b X Y c d a");
    assert_eq!(said(&result), []);
    // Two different orders are one conflict, on the node whose children they are.
    let result = merged(&common, |ours| ours.move_to(ids[0], root, 4).unwrap(), |theirs| theirs.move_to(ids[3], root, 0).unwrap());
    assert_eq!((row(&result.source, root), said(&result)), ("b c d a".into(), vec![(root, What::Order, How::Conflict)]));
}

#[test]
fn a_move_that_cannot_be_made_is_said() {
    let (common, root, ids) = folders("a b c");
    let result =
        merged(&common, |ours| ours.move_to(ids[0], ids[1], 0).unwrap(), |theirs| theirs.move_to(ids[1], ids[0], 0).unwrap());
    assert_eq!((row(&result.source, root), said(&result)), ("b c".into(), vec![(ids[1], What::Parent, How::Impossible)]));
    let result =
        merged(&common, |ours| ours.move_to(ids[0], ids[1], 0).unwrap(), |theirs| theirs.move_to(ids[0], ids[2], 0).unwrap());
    assert_eq!((row(&result.source, ids[1]), said(&result)), ("a".into(), vec![(ids[0], What::Parent, How::Conflict)]));
    // What they made in a node of ours that is gone goes to the root, with what is in it.
    let mut new = Id::NONE;
    let result = merged(
        &common,
        |ours| ours.delete(ids[2]).unwrap(),
        |theirs| {
            new = theirs.add_last(ids[2], FOLDER, b"lamp").unwrap();
            theirs.add_last(new, FOLDER, b"bulb").unwrap();
        },
    );
    assert_eq!((row(&result.source, root), row(&result.source, new)), ("a b lamp".into(), "bulb".into()));
    let gone = (ids[2], What::Existence, How::Conflict);
    assert_eq!(said(&result), [(new, What::Parent, How::Impossible), gone]);
}

#[test]
fn a_delete_takes_nothing_that_the_other_changed() {
    let (mut common, root, ids) = folders("a b");
    let inner = common.add_last(ids[0], FOLDER, b"inner").unwrap();
    let leaf = common.add_last(inner, FOLDER, b"leaf").unwrap();
    let delete = |side: &mut Source| side.delete(ids[0]).unwrap();
    let stays = vec![(ids[0], What::Existence, How::Conflict)];
    let result = merged(&common, |ours| ours.set_payload(leaf, b"LEAF").unwrap(), delete);
    assert_eq!((text(&result.source, leaf), said(&result)), ("LEAF".into(), stays.clone()));
    let result = merged(&common, |ours| add(ours, leaf, 0, b"new"), delete);
    assert_eq!((result.source.children(leaf).len(), said(&result)), (1, stays));
    // They moved the leaf out, and we moved it deeper, so the delete would take it from both.
    let deep = common.add_last(ids[0], FOLDER, b"deep").unwrap();
    let result = merged(
        &common,
        |ours| ours.move_to(leaf, deep, 0).unwrap(),
        |theirs| {
            theirs.move_to(leaf, root, 0).unwrap();
            theirs.delete(ids[0]).unwrap();
        },
    );
    assert_eq!(row(&result.source, deep), "leaf");
    // The other way round ours is gone, and it is said that they changed it.
    let result = merged(&common, delete, |theirs| theirs.set_payload(leaf, b"LEAF").unwrap());
    assert_eq!((row(&result.source, root), said(&result)), ("b".into(), vec![(leaf, What::Existence, How::Conflict)]));
    // A folder they took away from around its content leaves the content.
    let result = merged(
        &common,
        |ours| ours.set_payload(ids[1], b"B").unwrap(),
        |theirs| {
            theirs.move_to(inner, root, 0).unwrap();
            theirs.delete(ids[0]).unwrap();
        },
    );
    assert_eq!((row(&result.source, root), said(&result)), ("inner B".into(), vec![]));
}

#[test]
fn a_kind_a_node_has_one_of_at_most_is_never_there_twice() {
    let (mut common, _, ids) = folders("a b");
    let place = |side: &mut Source, value: u8| side.add_last(ids[0], PLACE, &[value; 12]).unwrap();
    let values = |source: &Source| -> Vec<u8> {
        let places = source.children(ids[0]).filter(|&id| source.kind(id) == Some(PLACE));
        places.map(|id| source.payload(id).to_vec().unwrap()[0]).collect()
    };
    let mut mine = Id::NONE;
    // Both gave it a place, the same or another.
    let result = merged(&common, |ours| mine = place(ours, 1), |theirs| assert!(place(theirs, 1).is_some()));
    assert_eq!((values(&result.source), said(&result)), (vec![1], vec![(mine, What::Existence, How::Agreed)]));
    let mut yours = Id::NONE;
    let result = merged(
        &common,
        |ours| mine = place(ours, 1),
        |theirs| {
            yours = place(theirs, 2);
            let inside = theirs.add_last(yours, TAG, &[]).unwrap();
            theirs.connect(ids[1], 0, USES, yours, &[]).unwrap();
            theirs.connect(ids[1], 1, USES, inside, &[]).unwrap();
        },
    );
    assert_eq!((values(&result.source), said(&result)), (vec![1], vec![(mine, What::Existence, How::Conflict)]));
    // What pointed at theirs points at the one that stands, and what was inside it is nowhere.
    assert_eq!(result.ids[&yours], mine);
    assert_eq!(result.source.references(ids[1]).map(|one| one.target).collect::<Vec<_>>(), [mine, Id::NONE]);

    // They replaced the one there was, which we changed or left alone.
    let first = place(&mut common, 7);
    let replace = |theirs: &mut Source| {
        theirs.delete(first).unwrap();
        place(theirs, 2);
    };
    let result = merged(&common, |ours| ours.set_payload(ids[1], b"B").unwrap(), replace);
    assert_eq!((values(&result.source), said(&result)), (vec![2], vec![]));
    let result = merged(&common, |ours| ours.set_payload(first, &[8; 12]).unwrap(), replace);
    assert_eq!((values(&result.source), said(&result)), (vec![8], vec![(first, What::Existence, How::Conflict)]));
}

#[test]
fn what_both_put_in_the_place_of_one_is_two_versions_of_it() {
    // The only one of its kind stays the only one.
    let mut common = empty(1);
    let root = common.root();
    let body = common.add_last(root, BYTES, b"body").unwrap();
    common.add_last(root, FOLDER, b"name").unwrap();
    let put = |name: &'static [u8]| {
        move |side: &mut Source| {
            side.delete(body).unwrap();
            side.add(root, 0, BYTES, name).unwrap();
        }
    };
    let result = merged(&common, put(b"ours"), put(b"theirs"));
    assert_eq!((row(&result.source, root), said(&result)[0].2), ("ours name".into(), How::Conflict));
    let result = merged(&common, put(b"one"), put(b"one"));
    assert_eq!((row(&result.source, root), said(&result)[0].2), ("one name".into(), How::Agreed));

    // Among several of a kind both stay.
    let (common, root, ids) = folders("a b c");
    let put = |name: &'static [u8]| {
        move |side: &mut Source| {
            side.delete(ids[1]).unwrap();
            side.add(root, 1, FOLDER, name).unwrap();
        }
    };
    let result = merged(&common, put(b"X"), put(b"Y"));
    assert_eq!((row(&result.source, root), said(&result).len()), ("a X Y c".into(), 1));
}

#[test]
fn a_payload_goes_by_its_fields_and_words_and_says_which_ones_conflict() {
    let (mut common, root, ids) = folders("a");
    let place = common.add_last(root, PLACE, &[0; 12]).unwrap();
    common.set_payload(ids[0], b"the red door is shut").unwrap();
    let set = |bytes: [u8; 12], words: &'static [u8]| {
        move |side: &mut Source| {
            side.set_payload(place, &bytes).unwrap();
            side.set_payload(ids[0], words).unwrap();
        }
    };
    let result = merged(
        &common,
        set([1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0, 0], b"the blue door is shut"),
        set([2, 2, 2, 2, 0, 0, 0, 0, 2, 2, 2, 2], b"the red door is open"),
    );
    assert_eq!(result.source.payload(place).to_vec().unwrap(), [1, 1, 1, 1, 0, 0, 0, 0, 2, 2, 2, 2]);
    assert_eq!(text(&result.source, ids[0]), "the blue door is open");
    let both = |id| (id, What::Payload(String::new()), How::Both);
    // Only theirs changed `z`, and nothing of ours is in what both changed but `x`, which stands.
    assert_eq!(said(&result), [both(ids[0]), (place, What::Payload("x".into()), How::Conflict)]);
}

#[test]
fn a_kind_and_what_it_holds_go_together() {
    let (common, _, ids) = folders("a b");
    // Text into text keeps both: they made it another kind, and we changed its words.
    let mut heading = Kind(0);
    let result = merged(
        &common,
        |ours| ours.set_payload(ids[0], b"words").unwrap(),
        |theirs| {
            heading = theirs.kinds.use_kind(Identity::made(LIBRARY, "heading"), "heading");
            let reads = theirs.kinds.kind(FOLDER).reads;
            theirs.kinds.describe(heading, 0, reads);
            theirs.retype(ids[0], heading).unwrap();
        },
    );
    let kind = result.source.kinds.find(Identity::made(LIBRARY, "heading"));
    assert_eq!((result.source.kind(ids[0]), text(&result.source, ids[0])), (kind, "words".into()));
    assert_eq!(said(&result), []);
    // A record has no place for our words.
    let result = merged(
        &common,
        |ours| ours.set_payload(ids[0], b"words").unwrap(),
        |theirs| {
            theirs.retype(ids[0], PLACE).unwrap();
            theirs.set_payload(ids[0], &[1; 12]).unwrap();
        },
    );
    assert_eq!((result.source.kind(ids[0]), text(&result.source, ids[0])), (Some(FOLDER), "words".into()));
    assert_eq!(said(&result), [(ids[0], What::Kind, How::Conflict)]);
}

#[test]
fn a_record_that_one_side_gave_a_field_takes_what_the_other_put_in_it() {
    let (mut common, root, _) = folders("a");
    let first = common.add_last(root, PLACE, &[0; 12]).unwrap();
    let wider = |side: &mut Source| {
        let fields = ["x", "y", "z", "turn"].iter().zip(0..);
        let fields = fields.map(|(name, at)| Field::new(name, Type::Number(Number::F32), at * 4)).collect();
        let shape = Record { size: 16, align: 4, fields, name: "Place".into(), ..Record::default() };
        let shape = side.kinds.add_shape(Shape::Record(shape)).unwrap();
        side.say(Of::Kind(PLACE), "place", facts::ORDERED, Reads::Shape(shape));
        side.set_payload(first, &[[0u8; 12].as_slice(), &[9; 4]].concat()).unwrap();
    };
    let new = Cell::new(Id::NONE);
    let plain = |side: &mut Source| {
        side.set_payload(first, &[0, 0, 0, 0, 5, 5, 5, 5, 0, 0, 0, 0]).unwrap();
        new.set(side.add_last(root, PLACE, &[3; 12]).unwrap());
    };
    for wider_is_theirs in [true, false] {
        let result = if wider_is_theirs { merged(&common, plain, wider) } else { merged(&common, wider, plain) };
        let here = &result.source;
        assert_eq!(here.payload(first).to_vec().unwrap(), [0, 0, 0, 0, 5, 5, 5, 5, 0, 0, 0, 0, 9, 9, 9, 9]);
        assert_eq!(here.payload(new.get()).to_vec().unwrap(), [[3u8; 12].as_slice(), &[0; 4]].concat());
        assert_eq!(said(&result), [(first, What::Payload(String::new()), How::Both)]);
    }
}

#[test]
fn references_both_added_are_all_there() {
    let (mut common, _, ids) = folders("a b c d");
    common.connect(ids[0], 0, USES, ids[1], &[]).unwrap();
    let targets = |source: &Source| source.references(ids[0]).map(|one| one.target).collect::<Vec<_>>();
    let connect = |place: usize, target: Id| move |side: &mut Source| side.connect(ids[0], place, USES, target, &[]).unwrap();
    let result = merged(&common, connect(0, ids[2]), connect(1, ids[3]));
    assert_eq!(
        (targets(&result.source), said(&result)),
        (vec![ids[2], ids[1], ids[3]], vec![(ids[0], What::References, How::Both)])
    );
    // One that both added is there once, wherever each put it.
    let result = merged(&common, connect(0, ids[2]), connect(1, ids[2]));
    assert_eq!(targets(&result.source), [ids[2], ids[1]]);
    let rebind = |target: Id| {
        move |side: &mut Source| {
            side.disconnect(ids[0], 0).unwrap();
            side.connect(ids[0], 0, USES, target, &[]).unwrap();
        }
    };
    let result = merged(&common, rebind(ids[2]), rebind(ids[3]));
    assert_eq!((targets(&result.source), said(&result)), (vec![ids[2]], vec![(ids[0], What::References, How::Conflict)]));
}

#[test]
fn what_is_said_of_a_relation_is_kept_from_either_side_as_of_a_kind() {
    let (mut common, _, ids) = folders("a b");
    common.connect(ids[0], 0, USES, ids[1], &[]).unwrap();
    let (relation, kind) = (Of::Relation(USES), Of::Kind(FOLDER));
    let name = |source: &Source, of: Of| source.kinds.about(of).name.clone();
    let call = |of: Of, name: &'static str| {
        move |side: &mut Source| {
            let about = side.kinds.about(of).clone();
            side.say(of, name, about.facts, about.reads);
        }
    };
    let words = |side: &mut Source| side.set_payload(ids[1], b"B").unwrap();
    for of in [relation, kind] {
        // Beside an edit of the other side, and beside nothing.
        for result in [
            merged(&common, words, call(of, "theirs")),
            merged(&common, call(of, "theirs"), words),
            merged(&common, |_| (), call(of, "theirs")),
            merged(&common, call(of, "theirs"), |_| ()),
        ] {
            assert_eq!((name(&result.source, of), said(&result)), ("theirs".into(), vec![]), "{of:?}");
        }
        let result = merged(&common, words, call(of, "theirs"));
        assert_eq!(text(&result.source, ids[1]), "B");
        // Two that say something else are a conflict, and two that say the same are not.
        let result = merged(&common, call(of, "ours"), call(of, "theirs"));
        assert_eq!((name(&result.source, of), said(&result)), ("ours".into(), vec![(Id::NONE, What::Said(of), How::Conflict)]));
        let result = merged(&common, call(of, "same"), call(of, "same"));
        assert_eq!((name(&result.source, of), said(&result)), ("same".into(), vec![]));
    }

    // How the bytes of a relation read is said of it too.
    let reads = |side: &mut Source| side.say(relation, "uses", 0, side.kinds.kind(FOLDER).reads);
    for result in [merged(&common, words, reads), merged(&common, reads, words)] {
        let kinds = &result.source.kinds;
        assert_eq!((kinds.about(relation).reads, said(&result)), (kinds.kind(FOLDER).reads, vec![]));
    }

    // A side that says the same as before counts as unchanged, so the other is the merge as it stands.
    let result = merged(&common, words, |_| ());
    assert_eq!((name(&result.source, relation), text(&result.source, ids[1])), (name(&common, relation), "B".into()));
    assert_eq!((said(&result), result.ids.len()), (vec![], 0));
}

#[test]
fn states_of_two_sources_are_not_merged() {
    assert!(merge(&empty(1), &empty(1), &empty(2)).is_err());
}

#[test]
fn however_two_people_go_their_ways_nothing_is_lost_unsaid() {
    let mut chance = Chance::new(21);
    for turn in 0..150 {
        let (common, hand) = made(10 + turn, &mut chance);
        let (mut ours, mut our_hand) = (common.clone(), hand.clone());
        let (mut theirs, mut their_hand) = (common.clone(), hand.clone());
        // Half of them number their new nodes apart, as people in one session do.
        if turn % 2 == 0 {
            theirs.number_from(theirs.next_id() + 10_000).unwrap();
        }
        let times = [2, 10, 60][turn % 3];
        edit(&mut ours, &mut our_hand, &mut chance, times);
        edit(&mut theirs, &mut their_hand, &mut chance, times);
        let result = merge(&common, &ours, &theirs).unwrap();
        let here = &result.source;

        // It is a source like any other, which its file gives back.
        let all = ByHand::of(here);
        let (_, mut back) = file::File::from_bytes(file::write(here, Written::default()).unwrap()).unwrap();
        assert!(back.read_all().is_empty());
        same(&back, &all);
        assert_eq!(file::state(&merge(&common, &ours, &common).unwrap().source).unwrap(), file::state(&ours).unwrap());
        assert_eq!(file::state(&merge(&common, &common, &theirs).unwrap().source).unwrap(), file::state(&theirs).unwrap());
        assert_eq!(file::state(&merge(&common, &ours, &ours).unwrap().source).unwrap(), file::state(&ours).unwrap());

        let told: HashSet<Id> = result.decisions.iter().map(|one| one.node).collect();
        let told_above = |mut id: Id, side: &Source| {
            while id.is_some() && !told.contains(&id) && !result.ids.get(&id).is_some_and(|here| told.contains(here)) {
                id = side.parent(id);
            }
            id.is_some()
        };
        let text = |why: &str, id: Id| format!("turn {turn}, {id}: {why}\n{:#?}", about(&result.decisions, id));
        for (&id, node) in &hand.0 {
            let (one, two) = (our_hand.0.get(&id), their_hand.0.get(&id));
            let Some(now) = all.0.get(&id) else {
                // It is gone because one of them deleted it, and the other had changed nothing in it or was told.
                assert!(one.is_none() || two.is_none(), "{}", text("nobody deleted it", id));
                for side in [(&ours, one), (&theirs, two)] {
                    let changed = side.1.is_some_and(|side| (&side.payload, side.kind) != (&node.payload, node.kind));
                    assert!(!changed || told_above(id, side.0) || told_above(id, &common), "{}", text("a change is lost", id));
                }
                continue;
            };
            if one.is_none() || two.is_none() {
                assert!(told_above(id, &common), "{}", text("it is here though one deleted it", id));
                continue;
            }
            let (one, two) = (one.unwrap(), two.unwrap());
            if told.contains(&id) {
                continue;
            }
            for (mine, yours) in [(one, two), (two, one)] {
                if (mine.kind, &mine.payload) == (node.kind, &node.payload) {
                    assert_eq!(now.kind, yours.kind, "{}", text("its kind", id));
                    assert!(now.payload == yours.payload, "{}", text("its payload", id));
                }
            }
            if two.parent == node.parent {
                assert_eq!(now.parent, one.parent, "{}", text("our move", id));
            }
        }
        // What either made is here, unless something stands in its place, which is said.
        for (id, node) in our_hand.0.iter().filter(|(id, _)| !hand.0.contains_key(id)) {
            let now = all.0.get(id).unwrap_or_else(|| panic!("{}", text("ours is gone", *id)));
            assert!(now.payload == node.payload && now.kind == node.kind);
        }
        for (&id, node) in their_hand.0.iter().filter(|(id, _)| !hand.0.contains_key(id)) {
            match all.0.get(result.ids.get(&id).unwrap_or(&id)) {
                Some(now) if now.payload == node.payload && now.kind == node.kind => {}
                _ => assert!(told_above(id, &theirs), "{}", text("theirs is gone", id)),
            }
        }
    }
}

fn about(decisions: &[Decision], id: Id) -> Vec<&Decision> {
    decisions.iter().filter(|one| one.node == id).collect()
}

#[test]
fn a_large_payload_only_they_changed_comes_across_in_its_pieces() {
    let (mut common, root, _) = folders("a");
    let blob = common.add_last(root, BYTES, &vec![5; 3_000_000]).unwrap();
    let result = merged(&common, |ours| add(ours, root, 1, b"mine"), |theirs| theirs.splice(blob, 1_000_000, 1, &[6]).unwrap());
    assert!(matches!(result.source.payload(blob), Payload::Large(large) if large.read(1_000_000, 2).unwrap() == [6, 5]));
}
