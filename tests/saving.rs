//! A file holds the source that was saved, whatever happens to it.

mod common;

use common::{BYTES, ByHand, Chance, PLACE, TAG, edit, empty, is_small, made, same};
use supersource::file::{self, Described, File, Foreign, How, Keep, Place};
use supersource::kinds::shape::{Field, Number, Record, Shape, Type};
use supersource::kinds::{Identity, Reads};
use supersource::source::{Held, Lost};
use supersource::{Hash, Id, Source, SourceId};

const PLAIN: How = How { described: Described::Shapes, compression: 0 };

fn read(bytes: &[u8]) -> Source {
    let (file, mut source) = File::from_bytes(bytes.to_vec()).unwrap();
    assert!(source.read_all().is_empty());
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
                        let mine = source.kinds.find(about.identity).unwrap();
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
            source.read_all();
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
            let hashes = |file: &File| file.chunks().iter().map(|chunk| chunk.place.hash).collect::<Vec<_>>();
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
    source.read_all();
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
    source.read_all();
    let mut after = before.clone();
    edit(&mut source, &mut after, &mut chance, 60);
    file.save(&mut source, PLAIN).unwrap();
    let new = file.bytes().unwrap().to_vec();

    // Any chunk of what was added, with the header as it was.
    for _ in 0..60 {
        let end = old.len() + chance.up_to((new.len() - old.len()) as u64 + 1) as usize;
        let mut cut = new[..end].to_vec();
        cut[..144].copy_from_slice(&old[..144]);
        same(&read(&cut), &before);
    }
    // Any chunk of the slot that names the new head.
    for count in 0..=64 {
        let mut torn = new.clone();
        torn[16 + count..80].copy_from_slice(&old[16 + count..80]);
        let (_, mut source) = File::from_bytes(torn).unwrap();
        assert!(source.read_all().is_empty());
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
        for (at, chunk) in whole.chunks().iter().enumerate() {
            let mut bad = bytes.clone();
            bad[(chunk.place.offset + chance.up_to(chunk.place.takes())) as usize] ^= 0x10;
            let (_, mut source) = File::from_bytes(bad).unwrap();
            let lost = source.read_all();
            assert!(matches!(&lost[..], [(damaged, Lost::Damaged(_))] if *damaged == at), "{lost:?}");
            let missing = chunk.nodes as usize - chunk.tops.len();
            assert_eq!(source.len(), hand.0.len() - missing);
            assert!(chunk.tops.iter().all(|top| source.held(top.id) == Held::NotRead));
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
    let chunks = file.chunks().len();
    for _ in 0..chunks {
        source.read_chunk(chance.up_to(chunks as u64) as usize).unwrap();
        for _ in 0..200 {
            let id = Id::new(chance.up_to(first.next_id()));
            match source.held(id) {
                Held::Here => {
                    let node = &hand.0[&id];
                    assert!(source.children(id).eq(node.children.iter().copied()) && source.parent(id) == node.parent);
                    assert_eq!(source.payload(id).to_vec().unwrap(), node.payload);
                }
                Held::NotRead => {
                    if hand.0.contains_key(&id) {
                        assert!(source.read_node(id).unwrap());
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

    // A pixel changed in it writes the chunk it lies in.
    let (mut file, mut source) = File::from_bytes(bytes).unwrap();
    source.read_all();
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
    source.read_all();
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
        if let Ok((_, mut source)) = File::from_bytes(bytes) {
            source.read_all();
        }
    }
    for bytes in [&[][..], b"SSSRC", &plain[..100], &[0; 300]] {
        assert!(File::from_bytes(bytes.to_vec()).is_err());
    }
}

/// Everything in a file, read on its own.
fn whole(file: &File) -> Source {
    let mut source = file.source().unwrap();
    assert!(source.read_all().is_empty());
    assert_eq!(file::state(&source).unwrap(), file.state());
    source
}

#[test]
fn a_save_leaves_the_parts_nobody_read_as_they_are() {
    for start in 0..6 {
        let mut chance = Chance::new(start + 30);
        let (first, mut hand) = made(6_000, &mut chance);
        let (mut file, mut source) = File::from_bytes(file::write(&first, PLAIN).unwrap()).unwrap();
        let stale = source.clone();
        let before = hand.clone();
        for _ in 0..6 {
            // Nodes here and there change, each with the chunk it lies in read and no other.
            for _ in 0..3 {
                let id = Id::new(chance.up_to(source.next_id()));
                if !source.read_node(id).unwrap() {
                    continue;
                }
                let name = chance.bytes(8);
                let new = source.add(id, 0, TAG, &name).unwrap();
                source.connect(new, 0, supersource::Relation(0), id, &[]).unwrap();
                let wide = hand.0.get_mut(&id).unwrap();
                wide.children.insert(0, new);
                let links = vec![(0, id, Vec::new())];
                hand.0.insert(new, common::Node { parent: id, kind: TAG.0, payload: name, children: Vec::new(), links });
                // One that goes takes its run of ids with it, between those of chunks that are not read.
                let leaf = source.children(id).find(|&child| child != new && source.children(child).len() == 0);
                if let Some(leaf) = leaf.filter(|&leaf| source.held(leaf) == Held::Here) {
                    source.delete(leaf).unwrap();
                    hand.delete(leaf);
                }
            }
            let unread = source.unread_parts().count();
            file.save(&mut source, PLAIN).unwrap();
            assert!(source.unread_parts().count() + 12 > unread && unread > 0);
            let back = whole(&file);
            same(&back, &hand);
            // It is the file a source read whole would be saved as.
            let (again, _) = File::from_bytes(file::write(&back, PLAIN).unwrap()).unwrap();
            assert_eq!(again.state(), file.state());
            let runs = |file: &File| file.chunks().iter().map(|chunk| chunk.runs.clone()).collect::<Vec<_>>();
            assert_eq!(runs(&again), runs(&file));
            for _ in 0..40 {
                let id = Id::new(chance.up_to(source.next_id()));
                assert_eq!(source.held(id) != Held::Gone, hand.0.contains_key(&id) || source.chunk_of(id).is_some(), "{id}");
            }
        }
        // A copy made before the saves reads what was there then.
        let mut stale = stale;
        assert!(stale.read_all().is_empty());
        same(&stale, &before);
        assert!(source.read_all().is_empty());
        same(&source, &hand);
    }
}

#[test]
fn a_copy_holds_some_of_the_parts_and_gets_the_others() {
    let mut chance = Chance::new(40);
    let (first, hand) = made(5_000, &mut chance);
    let bytes = file::write(&first, How { compression: 1, ..PLAIN }).unwrap();
    let (mut theirs, mut their_source) = File::from_bytes(bytes).unwrap();

    // The index alone says which state it is and what is where.
    let bytes = theirs.copy_bytes(PLAIN, &|_| Keep::Index).unwrap();
    assert!(bytes.len() * 5 < theirs.bytes().unwrap().len());
    let (mut copy, mut source) = File::from_bytes(bytes).unwrap();
    assert_eq!((copy.state(), copy.chunks().len()), (theirs.state(), theirs.chunks().len()));
    let root = source.root();
    assert_eq!(source.read_node(root), Err(Lost::NotHeld));
    let give = |copy: &mut File, source: &mut Source, theirs: &File, some: &[Place]| {
        let blocks: Vec<Vec<u8>> = some.iter().map(|place| theirs.block(place.hash).unwrap()).collect();
        copy.add_blocks(source, &blocks, PLAIN).unwrap();
    };
    give(&mut copy, &mut source, &theirs, &[theirs.chunks()[0].place]);
    assert!(source.read_node(root).unwrap());
    assert!(copy.add_blocks(&mut source, &[b"not one of them".to_vec()], PLAIN).is_err());

    // A change is saved to the copy though most of it is elsewhere, and the one that holds the rest takes it.
    source.connect(root, 0, supersource::Relation(0), root, b"new").unwrap();
    copy.save(&mut source, PLAIN).unwrap();
    let lacks = copy.missing().len();
    assert!(lacks > theirs.chunks().len() / 2);
    theirs.take(&copy, PLAIN).unwrap();
    assert_eq!((theirs.state(), theirs.missing().len()), (copy.state(), 0));
    let mut wanted = hand.clone();
    wanted.0.get_mut(&root).unwrap().links.insert(0, (0, root, b"new".to_vec()));
    let read = whole(&theirs);
    same(&read, &wanted);
    let (_, opened) = File::from_bytes(theirs.bytes().unwrap().to_vec()).unwrap();
    assert_eq!(opened.held(root), Held::NotRead);

    // The copy gets what it lacks, some at a time.
    while !copy.missing().is_empty() {
        let some: Vec<Place> = copy.missing().into_iter().take(7).collect();
        give(&mut copy, &mut source, &theirs, &some);
    }
    assert!(source.read_all().is_empty());
    same(&source, &wanted);

    // A chunk without its large payloads says how long they are.
    let bytes = theirs.copy_bytes(PLAIN, &|_| Keep::Nodes).unwrap();
    let (_, mut light) = File::from_bytes(bytes).unwrap();
    assert!(light.read_all().is_empty());
    let large = wanted.0.iter().find(|(_, node)| node.payload.len() > 70_000).unwrap();
    assert_eq!(light.payload(*large.0).len(), large.1.payload.len() as u64);
    assert_eq!(light.payload(*large.0).to_vec(), Err(Lost::NotHeld));
    assert!(their_source.read_all().is_empty(), "a source opened before its file took another state reads what it was");
}

#[test]
fn a_file_is_compacted_where_it_is_and_saved_to_after() {
    let path = std::env::temp_dir().join(format!("supersource-compact-{}.ss", std::process::id()));
    let mut chance = Chance::new(41);
    let (mut source, mut hand) = made(2_000, &mut chance);
    let mut file = file::create(&path, &source, PLAIN).unwrap();
    edit(&mut source, &mut hand, &mut chance, 300);
    file.save(&mut source, PLAIN).unwrap();
    assert!(file.dead().unwrap() > 0);
    file.compact(How { compression: 1, ..PLAIN }).unwrap();
    assert_eq!(file.dead().unwrap(), 0);
    assert_eq!(file.save(&mut source, PLAIN).unwrap(), 0);
    let before = std::fs::metadata(&path).unwrap().len();
    let root = source.root();
    source.set_payload(root, b"after").unwrap();
    hand.0.get_mut(&root).unwrap().payload = b"after".to_vec();
    let added = file.save(&mut source, PLAIN).unwrap();
    assert!(added < before / 4, "{added} of {before}");
    same(&File::read(&path).unwrap().1, &hand);
    drop(file);
    std::fs::remove_file(path).unwrap();
}

#[test]
fn a_file_says_which_files_of_other_programs_hold_a_state_of_it() {
    let (first, _) = made(100, &mut Chance::new(42));
    let (mut file, mut source) = File::from_bytes(file::write(&first, PLAIN).unwrap()).unwrap();
    let picture = Foreign { bytes: Hash::of(b"the picture"), locator: "art/lamp.png".into(), by: "pixels 3".into() };
    file.foreign.push((file.state(), picture.clone()));
    assert!(file.save(&mut source, PLAIN).unwrap() > 0);
    assert_eq!(file.save(&mut source, PLAIN).unwrap(), 0);
    let root = source.root();
    source.read_node(root).unwrap();
    source.set_payload(root, b"painted").unwrap();
    file.save(&mut source, PLAIN).unwrap();
    file.compact(PLAIN).unwrap();
    let (back, _) = File::from_bytes(file.bytes().unwrap().to_vec()).unwrap();
    assert_eq!(back.foreign[0].1, picture);
    assert_ne!(back.foreign[0].0, back.state(), "the picture is of the state before");
}

#[test]
fn a_save_over_one_that_another_made_is_refused_and_both_at_once_lose_nothing() {
    let folder = std::env::temp_dir().join(format!("supersource-alone-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let path = folder.join("shared.ss");
    let source = common::empty(1);
    file::create(&path, &source, How::default()).unwrap();
    let (mut one, mut first) = File::read(&path).unwrap();
    let (mut two, mut second) = File::read(&path).unwrap();
    first.set_payload(first.root(), b"first").unwrap();
    second.set_payload(second.root(), b"second").unwrap();
    one.save(&mut first, How::default()).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(two.save(&mut second, How::default()), Err(file::Failed::Newer));
    assert_eq!(two.compact(How::default()), Err(file::Failed::Newer));
    assert!(std::fs::read(&path).unwrap() == bytes);
    one.compact(How::default()).unwrap();
    first.set_payload(first.root(), b"again").unwrap();
    one.save(&mut first, How::default()).unwrap();

    // Eight writers, each of which reads again and goes on until its child is in.
    let writers = |name: u8| {
        for turn in 0..6u8 {
            loop {
                let (mut file, mut source) = File::read(&path).unwrap();
                source.add_last(source.root(), common::FOLDER, &[name, turn]).unwrap();
                match file.save(&mut source, How::default()) {
                    Ok(_) => break,
                    Err(file::Failed::Newer) => {}
                    Err(why) => panic!("{why}"),
                }
            }
        }
    };
    std::thread::scope(|scope| (b'a'..=b'h').for_each(|name| drop(scope.spawn(move || writers(name)))));
    let (_, source) = File::read(&path).unwrap();
    assert_eq!(source.children(source.root()).len(), 8 * 6);
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn the_index_says_what_a_record_calls_its_node() {
    // A height and a name. Where any of them may be unset, the first byte says which are there.
    for (partial, head, name) in [(false, 0, Some("a chair")), (true, 0b10, Some("a chair")), (true, 0b01, None)] {
        let mut source = Source::new(SourceId([9; 16]));
        let at = if partial { 8 } else { 0 };
        let fields = vec![Field::new("height", Type::Number(Number::F64), at), Field::body("name", Type::Text)];
        let thing = Record { name: "Thing".into(), partial, size: at + 8, align: 8, fields, ..Record::default() };
        let shape = source.kinds.add_shape(Shape::Record(thing)).unwrap();
        let kind = source.kinds.use_kind(Identity::new(source.id, 1), "thing");
        source.kinds.describe(kind, 0, Reads::Shape(shape));
        let mut payload = vec![0u8; at as usize + 8];
        payload[0] = head;
        payload.extend_from_slice(b"a chair");
        let root = source.add_root(kind, &payload).unwrap();
        assert_eq!(source.name(root), name);
        let (file, unread) = File::from_bytes(file::write(&source, PLAIN).unwrap()).unwrap();
        assert_eq!((file.chunks()[0].tops[0].name.as_deref(), unread.name(root)), (name, name));
    }
}
