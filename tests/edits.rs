//! A source is what its edits made it, compared with one kept by hand.

mod common;

use common::*;
use supersource::source::Incoming;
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

/// States of a source, each with the nodes it should read as, while the source and the states are changed in every way.
#[test]
fn a_state_reads_as_the_source_did_whatever_is_done_to_either() {
    for start in 0..4 {
        let mut chance = Chance::new(100 + start);
        let (mut source, mut hand) = made(1500, &mut chance);
        let mut held: Vec<(Source, ByHand, String)> = Vec::new();
        for round in 0..12 {
            held.push((source.state(), hand.clone(), source.kinds.kind(PLACE).name.clone()));
            edit(&mut source, &mut hand, &mut chance, 150);
            match round % 4 {
                1 => source.tidy().unwrap(),
                2 => {
                    // A source in order has its records as one run while they are as long as each other, and a program may
                    // change them all at once.
                    source.tidy().unwrap();
                    if let Some((_, values)) = source.column_mut(PLACE) {
                        values.fill(round as u8);
                        for node in hand.0.values_mut().filter(|node| node.kind == PLACE.0) {
                            node.payload = vec![round as u8; node.payload.len()];
                        }
                    }
                }
                3 => {
                    let renamed = format!("place {round}");
                    let (facts, reads) = (source.kinds.kind(PLACE).facts, source.kinds.kind(PLACE).reads);
                    source.say(supersource::kinds::Of::Kind(PLACE), &renamed, facts, reads);
                    // A state that is changed leaves the source and the other states as they are, and a state of it does too.
                    let (state, was, name) = held.iter_mut().nth(round % 3).unwrap();
                    let of_it = (state.state(), was.clone(), name.clone());
                    edit(state, was, &mut chance, 50);
                    held.push(of_it);
                }
                _ => {}
            }
            same(&source, &hand);
            if round % 5 == 4 {
                held.remove(1);
            }
            for (state, was, name) in &held {
                same(state, was);
                assert_eq!(&state.kinds.kind(PLACE).name, name);
            }
        }
        assert_ne!(held[0].0.kinds.kind(PLACE).name, source.kinds.kind(PLACE).name);
    }
}

#[test]
fn a_state_is_read_on_another_thread_while_the_source_changes() {
    fn shared_between_threads<T: Send + Sync>(_: &T) {}
    let mut chance = Chance::new(7);
    let (mut source, mut hand) = made(4000, &mut chance);
    let (state, was) = (source.state(), hand.clone());
    shared_between_threads(&state);
    std::thread::scope(|scope| {
        let reader = scope.spawn(|| (0..10).for_each(|_| same(&state, &was)));
        for round in 0..10 {
            edit(&mut source, &mut hand, &mut chance, 200);
            if round == 5 {
                source.tidy().unwrap();
            }
        }
        reader.join().unwrap();
    });
    same(&source, &hand);
    same(&state, &was);
}

/// A state of a large source, and a change to the source after it, cost what the change touches. Going through every node once
/// is the measure of its size.
#[test]
fn a_state_and_an_edit_cost_what_the_edit_touches_whatever_the_size() {
    let fastest = |times: usize, mut run: Box<dyn FnMut() + '_>| {
        (0..times)
            .map(|_| {
                let start = std::time::Instant::now();
                run();
                start.elapsed()
            })
            .min()
            .unwrap()
    };
    let mut source = empty(1);
    let root = source.root();
    let groups: Vec<Id> = (0..500).map(|_| source.add_last(root, FOLDER, b"group").unwrap()).collect();
    for at in 0..400_000 {
        source.add_last(groups[at % 500], FOLDER, format!("node {at}").as_bytes()).unwrap();
    }
    let some = source.children(groups[7]).nth(300).unwrap();
    let was = source.payload(some).to_vec().unwrap();
    let whole = fastest(5, Box::new(|| assert!(source.walk(root).map(|id| source.payload(id).len()).sum::<u64>() > 0)));
    let mut held = Vec::new();
    let edited = fastest(
        9,
        Box::new(|| {
            held.push(source.state());
            source.set_payload(some, b"changed").unwrap();
            source.add_last(groups[300], TAG, b"").unwrap();
            source.connect(some, 0, supersource::Relation(0), root, b"why").unwrap();
        }),
    );
    assert!(edited * 20 < whole, "a state and three edits took {edited:?}, and going through the source {whole:?}");
    assert_eq!(held[0].payload(some).to_vec().unwrap(), was);
    assert!(held[1..].iter().all(|one| one.payload(some).to_vec().unwrap() == b"changed"));
    assert!(held.iter().zip(1..).all(|(one, added)| one.children(groups[300]).len() == 800 + added - 1));
}

#[test]
fn the_caller_says_where_new_numbers_start() {
    let mut source = empty(1);
    source.number_from(1 << 50).unwrap();
    let root = source.root();
    assert_eq!(source.add(root, 0, TAG, b"").unwrap(), Id::new(1 << 50));
    assert_eq!(source.next_id(), (1 << 50) + 1);
}
