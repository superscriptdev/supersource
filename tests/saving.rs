//! A file holds the source that was saved, whatever happens to it.

mod common;

use common::*;
use supersource::file::{self, Described, File, How};
use supersource::source::{Held, Lost};
use supersource::{Id, Source};

const PLAIN: How = How { described: Described::Shapes, compression: 0 };

fn read(bytes: &[u8]) -> Source {
    let (mut file, mut source) = File::from_bytes(bytes.to_vec()).unwrap();
    assert!(file.read_all(&mut source).is_empty());
    assert_eq!(file::state(&source).unwrap(), file.state());
    source
}

#[test]
fn a_source_comes_back_from_its_file() {
    for (start, nodes) in [(1, 1), (2, 40), (3, 900), (4, 5_000)] {
        let (source, hand) = made(nodes, &mut Chance::new(start));
        let state = file::state(&source).unwrap();
        for compression in [0, 1, 7] {
            for described in [Described::Sealed, Described::ByReference, Described::Shapes, Described::Everything] {
                let bytes = file::write(&source, How { described, compression }).unwrap();
                let back = read(&bytes);
                same(&back, &hand);
                // The state is the same however it is written, and writing it again writes the same bytes.
                assert_eq!(file::state(&back).unwrap(), state);
                assert_eq!(back.next_id(), source.next_id());
                if described >= Described::Shapes {
                    assert!(file::write(&back, How { described, compression }).unwrap() == bytes);
                    // The kinds its nodes have are there with all that is said of them, and no others.
                    for about in back.kinds.kinds() {
                        let mine = source.kinds.find(about.name).unwrap();
                        assert!(source.of_kind(mine).next().is_some());
                        assert!(source.kinds.same(source.kinds.kind(mine), &back.kinds, about));
                    }
                }
            }
        }
    }
}

#[test]
fn a_source_with_no_node_is_a_file_too() {
    let source = Source::new(supersource::SourceId([3; 16]));
    let back = read(&file::write(&source, PLAIN).unwrap());
    assert!(back.is_empty() && back.root().is_none() && back.id == source.id);
}

#[test]
fn a_save_adds_what_changed_and_the_file_is_as_one_written_whole() {
    for start in 0..4 {
        let mut chance = Chance::new(start + 20);
        let (first, mut hand) = made(4_000, &mut chance);
        let (mut file, mut source) = File::from_bytes(file::write(&first, PLAIN).unwrap()).unwrap();
        for round in 0..8 {
            file.read_all(&mut source);
            edit(&mut source, &mut hand, &mut chance, if round % 2 == 0 { 3 } else { 400 });
            if round == 5 {
                source.tidy().unwrap();
            }
            let before = file.bytes().unwrap().len() as u64;
            let added = file.save(&mut source, PLAIN).unwrap();
            assert_eq!(file.bytes().unwrap().len() as u64, before + added);
            assert_eq!(file.save(&mut source, PLAIN).unwrap(), 0);
            let back = read(file.bytes().unwrap());
            same(&back, &hand);
            // Every block a whole write would make is here, and no other is used.
            let whole = File::from_bytes(file::write(&back, PLAIN).unwrap()).unwrap().0;
            let hashes = |file: &File| file.index().iter().map(|entry| entry.place.hash).collect::<Vec<_>>();
            assert_eq!(hashes(&file), hashes(&whole));
        }
        assert!(file.dead().unwrap() > 0);
    }
}

#[test]
fn one_change_writes_a_small_part_of_a_large_source() {
    let mut chance = Chance::new(5);
    let (source, _) = made(30_000, &mut chance);
    let bytes = file::write(&source, PLAIN).unwrap();
    let (mut file, mut source) = File::from_bytes(bytes.clone()).unwrap();
    file.read_all(&mut source);
    let id = source.of_kind(PLACE).nth(200).unwrap();
    source.set_payload(id, &[7; 12]).unwrap();
    let added = file.save(&mut source, PLAIN).unwrap();
    assert!(added > 0 && added < 250_000, "{added} bytes of {} were written", bytes.len());
}

#[test]
fn a_save_cut_short_leaves_the_file_as_it_was() {
    let mut chance = Chance::new(6);
    let (first, before) = made(600, &mut chance);
    let old = file::write(&first, PLAIN).unwrap();
    let (mut file, mut source) = File::from_bytes(old.clone()).unwrap();
    file.read_all(&mut source);
    let mut after = before.clone();
    edit(&mut source, &mut after, &mut chance, 60);
    file.save(&mut source, PLAIN).unwrap();
    let new = file.bytes().unwrap().to_vec();

    // Any part of what was added, with the header as it was.
    for _ in 0..60 {
        let end = old.len() + chance.up_to((new.len() - old.len()) as u64 + 1) as usize;
        let mut cut = new[..end].to_vec();
        cut[..144].copy_from_slice(&old[..144]);
        same(&read(&cut), &before);
    }
    // Any part of the slot that names the new head.
    for count in 0..=64 {
        let mut torn = new.clone();
        torn[16 + count..80].copy_from_slice(&old[16 + count..80]);
        let (mut file, mut source) = File::from_bytes(torn).unwrap();
        assert!(file.read_all(&mut source).is_empty());
        same(&source, if count == 64 { &after } else { &before });
    }
    // The new head is named and what it names is not all there.
    for lost in [1, 40, 400] {
        let (file, _) = File::from_bytes(new[..new.len() - lost].to_vec()).unwrap();
        assert!(file.fell_back);
    }
}

#[test]
fn a_damaged_part_is_named_and_the_others_are_read() {
    let mut chance = Chance::new(7);
    let (source, hand) = made(8_000, &mut chance);
    for compression in [0, 3] {
        let bytes = file::write(&source, How { compression, ..PLAIN }).unwrap();
        let (whole, _) = File::from_bytes(bytes.clone()).unwrap();
        for (block, entry) in whole.index().iter().enumerate().filter(|(_, entry)| entry.part.is_some()) {
            let mut bad = bytes.clone();
            bad[(entry.place.offset + chance.up_to(entry.place.takes())) as usize] ^= 0x10;
            let (mut file, mut source) = File::from_bytes(bad).unwrap();
            let lost = file.read_all(&mut source);
            assert!(matches!(&lost[..], [(at, Lost::Damaged(_))] if *at == block), "{lost:?}");
            let part = entry.part.as_ref().unwrap();
            let missing = part.nodes as usize - part.tops.len();
            assert_eq!(source.len(), hand.0.len() - missing);
            assert!(part.tops.iter().all(|top| source.held(top.id) == Held::NotRead));
            assert!(file.save(&mut source, PLAIN).is_err());
        }
    }
}

#[test]
fn a_part_is_read_alone_and_what_it_points_at_is_not_gone() {
    let mut chance = Chance::new(8);
    let (first, hand) = made(8_000, &mut chance);
    let (file, mut source) = File::from_bytes(file::write(&first, PLAIN).unwrap()).unwrap();
    // Nothing is read, and the source knows what it holds.
    assert_eq!(source.held(source.root()), Held::NotRead);
    let blocks = file.index().len();
    let mut read = 0;
    while read < blocks {
        let block = chance.up_to(blocks as u64) as usize;
        file.read_part(&mut source, block).unwrap();
        read += 1;
        for _ in 0..200 {
            let id = Id::new(chance.up_to(first.next_id()));
            match source.held(id) {
                Held::Here => {
                    let node = &hand.0[&id];
                    assert!(source.children(id).eq(node.children.iter().copied()) && source.parent(id) == node.parent);
                    assert_eq!(source.payload(id).to_vec().unwrap(), node.payload);
                }
                Held::NotRead => {
                    if let Some(block) = file.part_of(&source, id)
                        && hand.0.contains_key(&id)
                    {
                        file.read_part(&mut source, block).unwrap();
                        assert_eq!(source.held(id), Held::Here);
                    }
                }
                Held::Gone => assert!(!hand.0.contains_key(&id)),
            }
        }
    }
    // What is not read yet can't be edited.
    let (_, mut source) = File::from_bytes(file::write(&first, PLAIN).unwrap()).unwrap();
    let root = source.root();
    assert!(source.set_payload(root, b"x").is_err() && source.add(root, 0, TAG, b"").is_err() && source.tidy().is_err());
}

#[test]
fn one_large_payload_in_two_places_is_stored_once() {
    let mut chance = Chance::new(10);
    let mut source = empty(1);
    let root = source.root();
    let large = chance.bytes(5_000_000);
    let one = source.add(root, 0, BYTES, &large).unwrap();
    let alone = file::write(&source, PLAIN).unwrap().len();
    source.add(root, 0, BYTES, &large).unwrap();
    let bytes = file::write(&source, PLAIN).unwrap();
    assert!(bytes.len() < alone + 1000);

    // A pixel changed in it writes the piece it lies in.
    let (mut file, mut source) = File::from_bytes(bytes).unwrap();
    file.read_all(&mut source);
    assert!(!is_small(source.payload(one)));
    source.splice(one, 2_500_000, 4, &[1, 2, 3, 4]).unwrap();
    let added = file.save(&mut source, PLAIN).unwrap();
    assert!((1_048_576..1_060_000).contains(&added), "{added}");
    let back = read(file.bytes().unwrap()).payload(one).to_vec().unwrap();
    assert!(
        back[..2_500_000] == large[..2_500_000]
            && back[2_500_000..2_500_004] == [1, 2, 3, 4]
            && back[2_500_004..] == large[2_500_004..]
    );
}

#[test]
fn a_copy_of_a_source_is_not_taken_for_the_one_the_file_was_read_into() {
    let (first, _) = made(500, &mut Chance::new(12));
    let (mut file, mut source) = File::from_bytes(file::write(&first, PLAIN).unwrap()).unwrap();
    file.read_all(&mut source);
    let mut copy = source.clone();
    let mut hand = ByHand::of(&copy);
    edit(&mut source, &mut ByHand::of(&first), &mut Chance::new(1), 20);
    file.save(&mut source, PLAIN).unwrap();
    // The copy changed less, so its own count of changes is below what the file was last saved at.
    edit(&mut copy, &mut hand, &mut Chance::new(2), 3);
    file.save(&mut copy, PLAIN).unwrap();
    same(&read(file.bytes().unwrap()), &hand);
}

#[test]
fn a_file_on_the_disk_is_saved_and_opened() {
    let path = std::env::temp_dir().join(format!("supersource-saving-{}.ss", std::process::id()));
    let mut chance = Chance::new(13);
    let (mut source, mut hand) = made(2_000, &mut chance);
    let mut file = file::create(&path, &source, PLAIN).unwrap();
    for _ in 0..3 {
        edit(&mut source, &mut hand, &mut chance, 40);
        file.save(&mut source, PLAIN).unwrap();
        let (_, back) = File::read(&path).unwrap();
        same(&back, &hand);
    }
    // Writing it whole takes the place of the file, while this one is still open.
    file::create(&path, &source, How { compression: 1, ..PLAIN }).unwrap();
    same(&File::read(&path).unwrap().1, &hand);
    drop(file);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn bytes_by_chance_are_refused_and_never_stop_the_program() {
    let mut chance = Chance::new(14);
    let (source, _) = made(150, &mut chance);
    let plain = file::write(&source, PLAIN).unwrap();
    let packed = file::write(&source, How { compression: 1, described: Described::Everything }).unwrap();
    for turn in 0..1_500 {
        let mut bytes = if turn % 2 == 0 { plain.clone() } else { packed.clone() };
        for _ in 0..1 + chance.up_to(3) {
            let at = chance.up_to(bytes.len() as u64) as usize;
            match chance.up_to(3) {
                0 => bytes[at] = chance.next() as u8,
                1 => bytes.truncate(at.max(1)),
                _ => bytes[at] ^= 1 << chance.up_to(8),
            }
        }
        if let Ok((mut file, mut source)) = File::from_bytes(bytes) {
            file.read_all(&mut source);
        }
    }
    for bytes in [&[][..], b"SSSRC", &plain[..100], &[0; 300]] {
        assert!(File::from_bytes(bytes.to_vec()).is_err());
    }
}
