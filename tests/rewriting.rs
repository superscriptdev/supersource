//! A tree read again from something that keeps no ids: it reads as what was read, and the nodes that were there keep theirs.

mod common;

use common::{BYTES, ByHand, Chance, FOLDER, PLACE, TAG, edit, empty, made};
use std::collections::HashMap;
use supersource::change::rewrite;
use supersource::{Id, Relation, Source, file, tree};

/// A tree by itself, with ids that the source it came from never had. Answers its top, and the id each node had.
fn read(from: &Source, top: Id, first: u64) -> (Source, Id, HashMap<Id, Id>) {
    let mut read = Source::new(from.id);
    read.number_from(first).unwrap();
    read.kinds = from.kinds.clone();
    let order: Vec<Id> = from.walk(top).collect();
    let mut new: HashMap<Id, Id> = HashMap::new();
    for &id in &order {
        let (at, parent) = (Id::new(read.next_id()), if id == top { Id::NONE } else { new[&from.parent(id)] });
        read.add_content(at, parent, usize::MAX, from.kind(id).unwrap(), from.payload(id)).unwrap();
        new.insert(id, at);
    }
    for &id in &order {
        for one in from.references(id) {
            let target = new.get(&one.target).copied().unwrap_or(one.target);
            read.connect(new[&id], usize::MAX, one.relation, target, one.data).unwrap();
        }
    }
    (read, new[&top], new.into_iter().map(|(was, new)| (new, was)).collect())
}

#[test]
fn what_is_read_again_is_what_is_there_and_the_step_takes_itself_back() {
    let mut chance = Chance::new(120);
    for turn in 0..150 {
        let (mut source, hand) = made(10 + turn, &mut chance);
        let mut after = source.clone();
        edit(&mut after, &mut hand.clone(), &mut chance, [0, 1, 4, 30][turn % 4]);
        // A tree in both, the root one time in three.
        let ids: Vec<Id> = source.walk(source.root()).filter(|&id| after.kind(id).is_some()).collect();
        let top = if turn % 3 == 0 { source.root() } else { chance.one(&ids) };
        source.number_from(after.next_id()).unwrap();
        let before = source.clone();
        let (again, its_top, _) = read(&after, top, source.next_id());
        let done = rewrite(&mut source, top, &again, its_top).unwrap();

        assert_eq!(done.ids[&its_top], top);
        assert_eq!(tree::hash(&source, top).unwrap(), tree::hash(&again, its_top).unwrap(), "turn {turn}");
        for id in before.walk(before.root()).filter(|&id| !before.walk(top).any(|inside| inside == id)) {
            assert!(source.payload(id) == before.payload(id) && source.kind(id) == before.kind(id));
        }
        let mut back = source.clone();
        done.made.back.apply(&mut back).unwrap();
        assert_eq!(file::state(&back).unwrap(), file::state(&before).unwrap());
        done.made.step.apply(&mut back).unwrap();
        assert_eq!(file::state(&back).unwrap(), file::state(&source).unwrap());

        // Read once more with nothing changed, it is no step.
        let (same, its_top, _) = read(&source, top, source.next_id());
        let done = rewrite(&mut source, top, &same, its_top).unwrap();
        assert!(done.made.step.is_empty(), "turn {turn}: {:?}", done.made.step);
        ByHand::of(&source);
    }
}

/// A list of folders, each with some places and tags.
fn rooms() -> (Source, Vec<Id>) {
    let mut source = empty(1);
    let root = source.root();
    let mut rooms = Vec::new();
    for (name, things) in [("hall", 3u8), ("kitchen", 4), ("garden", 2)] {
        let room = source.add_last(root, FOLDER, name.as_bytes()).unwrap();
        for thing in 0..things {
            source.add_last(room, PLACE, &[thing * 16 + name.len() as u8; 12]).unwrap();
        }
        rooms.push(room);
    }
    (source, rooms)
}

/// Reads the source again after an edit, and answers which of its nodes have another id than they had, with the id that each node
/// of the edit got.
fn after(source: &Source, edit: &dyn Fn(&mut Source)) -> (Vec<Id>, HashMap<Id, Id>) {
    let mut here = source.clone();
    let mut edited = source.clone();
    edit(&mut edited);
    here.number_from(edited.next_id()).unwrap();
    let (again, top, was) = read(&edited, edited.root(), here.next_id());
    let done = rewrite(&mut here, source.root(), &again, top).unwrap();
    let got: HashMap<Id, Id> = done.ids.iter().map(|(read, id)| (was[read], *id)).collect();
    let mut other: Vec<Id> = got.iter().filter(|(was, id)| was != id).map(|(was, _)| *was).collect();
    other.sort();
    (other, got)
}

#[test]
fn a_node_keeps_its_id_through_what_a_person_does_to_the_text() {
    let (source, rooms) = rooms();
    let [hall, kitchen, garden] = rooms[..] else { unreachable!() };
    let things: Vec<Id> = source.children(kitchen).collect();

    // Another value, another name, another order, and one that goes.
    let none: Vec<Id> = Vec::new();
    assert_eq!(after(&source, &|s| s.set_payload(things[1], &[9; 12]).unwrap()).0, none);
    assert_eq!(after(&source, &|s| s.set_payload(kitchen, b"scullery").unwrap()).0, none);
    assert_eq!(after(&source, &|s| s.move_to(garden, s.root(), 0).unwrap()).0, none);
    assert_eq!(after(&source, &|s| s.delete(things[0]).unwrap()).0, none);
    // A whole room into another. One thing alone says too little to be known by elsewhere, and stays a new one.
    assert_eq!(after(&source, &|s| s.move_to(hall, garden, 0).unwrap()).0, none);
    assert_eq!(after(&source, &|s| s.move_to(things[2], hall, 1).unwrap()).0, [things[2]]);

    // Something is put around a node. That one is new, and the node inside is who it was, though they are of one kind.
    let around = |s: &mut Source| {
        let new = s.add(s.root(), 1, FOLDER, b"a house").unwrap();
        s.move_to(kitchen, new, 0).unwrap();
    };
    let (other, got) = after(&source, &around);
    assert_eq!(other.len(), 1);
    assert_eq!((got[&kitchen], got[&things[3]]), (kitchen, things[3]));

    // A room that has nothing of the one it took the place of is another room.
    let instead = |s: &mut Source| {
        s.delete(kitchen).unwrap();
        let new = s.add(s.root(), 1, FOLDER, b"an attic").unwrap();
        for at in 0..3u8 {
            s.add_last(new, TAG, &[]).unwrap();
            s.add_last(new, BYTES, &[200 + at; 5]).unwrap();
        }
    };
    let (other, got) = after(&source, &instead);
    assert_eq!(other.len(), 7);
    assert!(got.values().all(|&id| id != kitchen && !things.contains(&id)));
}

#[test]
fn a_reference_in_what_is_read_means_a_node_of_it_or_one_that_was_there() {
    let (mut source, rooms) = rooms();
    let thing = source.children(rooms[0]).next().unwrap();
    source.connect(thing, 0, Relation(1), rooms[2], &[]).unwrap();
    let first = source.next_id();
    let (mut again, top, _) = read(&source, rooms[0], first);
    let things: Vec<Id> = again.children(top).collect();
    let new = again.add_last(top, PLACE, &[77; 12]).unwrap();
    again.connect(things[1], 0, Relation(1), new, &[]).unwrap();
    let done = rewrite(&mut source, rooms[0], &again, top).unwrap();
    assert_eq!(source.references(thing).next().unwrap().target, rooms[2]);
    let new = done.ids[&new];
    assert_eq!((new.number(), source.next_id()), (first, first + 1));
    assert_eq!(source.references(done.ids[&things[1]]).next().unwrap().target, new);

    // An id that is the source's own, and one that nobody has.
    let (wrong, its_top, _) = read(&source, rooms[0], 1);
    assert!(rewrite(&mut source, rooms[0], &wrong, its_top).unwrap_err().0.contains("is an id of the source"));
    let (mut wrong, its_top, _) = read(&source, rooms[0], source.next_id());
    let nobody = Id::new(wrong.next_id() + 5);
    wrong.connect(its_top, 0, Relation(1), nobody, &[]).unwrap();
    let before = file::state(&source).unwrap();
    assert!(rewrite(&mut source, rooms[0], &wrong, its_top).unwrap_err().0.contains("nor was ever in the source"));
    assert_eq!(file::state(&source).unwrap(), before);
}

#[test]
fn a_paragraph_is_known_by_its_words() {
    let mut source = empty(1);
    let root = source.root();
    let parts = ["one", "two"].map(|name| source.add_last(root, FOLDER, name.as_bytes()).unwrap());
    let first = "The door at the end of the hall is shut, and nobody has opened it since the winter.";
    let second = "Two people live upstairs, and neither of them has ever asked what is behind it.";
    let [first, second] = [first, second].map(|text| source.add_last(parts[0], BYTES, text.as_bytes()).unwrap());

    // Into another part as it is.
    assert!(after(&source, &|s| s.move_to(first, parts[1], 0).unwrap()).0.is_empty());
    // Changed in place, with a new one on each side of it and none to count by.
    let edit = |s: &mut Source| {
        s.set_payload(second, b"Two people live upstairs now, and neither of them has ever asked me what is behind it.").unwrap();
        s.add(parts[0], 0, BYTES, b"It was never a large house, whatever they say in the village.").unwrap();
        s.set_payload(first, b"The garden was gone by then.").unwrap();
        s.add(parts[0], 3, BYTES, b"And so it went on for a year or more.").unwrap();
    };
    let (_, got) = after(&source, &edit);
    assert_eq!(got[&second], second);
    assert!(got.iter().all(|(was, id)| *was == second || *id != second));
}
