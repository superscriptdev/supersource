//! A source is what its edits made it, compared with one kept by hand.

mod common;

use common::*;
use supersource::source::incoming::Incoming;
use supersource::{Id, Source};

#[test]
fn edits_by_chance_make_the_source_they_make_by_hand() {
    for start in 0..6 {
        let mut chance = Chance::new(start);
        let mut source = empty(1);
        let mut hand = ByHand::of(&source);
        for round in 0..12 {
            edit(&mut source, &mut hand, &mut chance, 150);
            same(&source, &hand);
            if round % 4 == 3 {
                source.tidy().unwrap();
                same(&source, &hand);
            }
        }
        of_each_kind(&source, &hand);
        pointing(&source, &hand);
    }
}

fn of_each_kind(source: &Source, hand: &ByHand) {
    for kind in [FOLDER, PLACE, BYTES, TAG] {
        let mut listed: Vec<Id> = source.of_kind(kind).collect();
        listed.sort_unstable();
        assert!(listed.iter().eq(hand.0.iter().filter(|(_, node)| node.kind == kind.0).map(|(id, _)| id)));
    }
}

fn pointing(source: &Source, hand: &ByHand) {
    let incoming = Incoming::of(source);
    assert!(incoming.is_fresh(source));
    for id in (0..source.next_id().min(3000)).map(Id::new) {
        let mut listed: Vec<(Id, usize)> = incoming.at(source, id).collect();
        listed.sort_unstable();
        let mut by_hand = Vec::new();
        for (from, node) in &hand.0 {
            by_hand.extend(node.links.iter().enumerate().filter(|(_, link)| link.1 == id).map(|(at, _)| (*from, at)));
        }
        assert_eq!(listed, by_hand);
    }
}

#[test]
fn a_number_rises_for_what_changed_and_everything_it_lies_in() {
    let mut source = empty(1);
    let root = source.root();
    let a = source.add(root, 0, FOLDER, b"a").unwrap();
    let b = source.add(root, 1, FOLDER, b"b").unwrap();
    let inside = source.add(a, 0, PLACE, &[0; 12]).unwrap();
    let before = [root, a, b, inside].map(|id| source.changed(id));
    source.set_payload(inside, &[1; 12]).unwrap();
    let after = [root, a, b, inside].map(|id| source.changed(id));
    assert!(after[0] > before[0] && after[1] > before[1] && after[3] > before[3]);
    assert_eq!(after[2], before[2]);
}

#[test]
fn the_values_of_a_kind_are_one_run_in_the_order_of_the_source() {
    let mut source = empty(1);
    let root = source.root();
    let things: Vec<Id> = (0..50).map(|_| source.add(root, 0, FOLDER, b"thing").unwrap()).collect();
    for (at, &thing) in things.iter().enumerate() {
        source.add(thing, 0, PLACE, &[(at as f32).to_le_bytes(); 3].concat()).unwrap();
    }
    source.delete(things[7]).unwrap();
    assert!(source.column(PLACE).is_none());
    source.tidy().unwrap();
    // Each thing went in before the one that was there, so the last comes first.
    let (size, values) = source.column(PLACE).unwrap();
    let first: Vec<f32> = values.chunks(size).map(|one| f32::from_le_bytes(one[..4].try_into().unwrap())).collect();
    assert!(first.iter().copied().eq((0..50).rev().filter(|&at| at != 7).map(|at| at as f32)));

    let before = source.changed(root);
    let (_, values) = source.column_mut(PLACE).unwrap();
    values[..4].copy_from_slice(&9f32.to_le_bytes());
    let top = source.of_kind(PLACE).next().unwrap();
    assert_eq!(source.payload(top).to_vec().unwrap()[..4], 9f32.to_le_bytes());
    assert!(source.changed(root) > before && source.changed(top) == source.changed(root));
}

#[test]
fn what_can_not_be_done_is_refused_and_changes_nothing() {
    let mut chance = Chance::new(9);
    let (mut source, hand) = made(200, &mut chance);
    let root = source.root();
    let gone = Id::new(source.next_id() + 5);
    let child = source.children(root).next().unwrap();
    assert!(source.add_root(FOLDER, b"").is_err());
    assert!(source.add(gone, 0, FOLDER, b"").is_err());
    assert!(source.add_as(child, root, 0, FOLDER, b"").is_err());
    assert!(source.move_to(root, child, 0).is_err());
    assert!(source.move_to(child, child, 0).is_err());
    assert!(source.splice(child, u64::MAX, 2, b"").is_err());
    let links = source.references(root).len();
    assert!(source.disconnect(root, links).is_err());
    assert!(source.connect(root, 0, supersource::Relation(0), root, &[0; 70_000]).is_err());
    assert!(source.number_from(3).is_err());
    same(&source, &hand);
}

#[test]
fn the_caller_says_where_new_numbers_start() {
    let mut source = empty(1);
    source.number_from(1 << 50).unwrap();
    let root = source.root();
    assert_eq!(source.add(root, 0, TAG, b"").unwrap(), Id::new(1 << 50));
    assert_eq!(source.next_id(), (1 << 50) + 1);
}
