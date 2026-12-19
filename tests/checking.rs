//! What a source is told of that is not as its kinds say, the hash of a tree, and builds.

mod common;

use common::{ByHand, Chance, FOLDER, LIBRARY, PLACE, TAG, edit, empty};
use supersource::check::{What, check, wrong};
use supersource::elsewhere::{There, dependencies, stand_for};
use supersource::kinds::shape::{Case, Choice, Field, Number, Record, Says, Shape, Type};
use supersource::kinds::{Kinds, Name, Reads, facts};
use supersource::{Hash, Id, Payload, Relation, Source, SourceId, build, file, tree};

fn record(size: u64, fields: Vec<Field>) -> Record {
    Record { name: "It".into(), size, align: 1, fields, ..Record::default() }
}

/// What is said of some bytes that are to read as the last shape of a list.
fn said(shapes: &[Shape], bytes: &[u8]) -> String {
    let mut kinds = Kinds::default();
    let last = shapes.iter().map(|shape| kinds.add_shape(shape.clone()).unwrap()).last().unwrap();
    let owned = supersource::source::Content::from(bytes);
    wrong(&kinds, Reads::Shape(last), owned.payload()).unwrap().unwrap_or_default()
}

#[test]
fn bytes_that_are_not_as_their_record_says_are_told_of() {
    let number = |name: &str, number, at| Field::new(name, Type::Number(number), at);
    let limited = Field {
        says: Says { least: Some(vec![2, 0]), greatest: Some(vec![9, 0]), ..Says::default() },
        ..number("size", Number::U16, 2)
    };
    let one = [Shape::Record(record(4, vec![number("on", Number::Bool, 0), limited]))];
    assert_eq!(said(&one, &[1, 0, 5, 0]), "");
    assert_eq!(said(&one, &[1, 0, 5]), "takes 4 bytes and has 3");
    assert!(said(&one, &[2, 0, 5, 0]).contains("neither true nor false"));
    assert!(said(&one, &[1, 0, 1, 0]).contains("is 1, below the least, 2"));
    assert!(said(&one, &[1, 0, 10, 0]).contains("is 10, above the greatest, 9"));
    assert!(said(&one, &[1, 7, 5, 0]).contains("where it has no field"));

    let cases = [("none", 0, None), ("far", 3, Some(0))];
    let cases = cases.map(|(name, value, record)| Case { identity: None, name: name.into(), value, record });
    let choice = Choice { identity: None, name: "Reach".into(), tag: Number::U8, size: 8, align: 4, room: 4, cases: cases.into() };
    let far = [Shape::Record(record(2, vec![number("by", Number::U16, 0)])), Shape::Choice(choice)];
    assert_eq!(said(&far, &[3, 0, 0, 0, 9, 9, 0, 0]), "");
    assert!(said(&far, &[1, 0, 0, 0, 0, 0, 0, 0]).contains("none of the choices"));
    assert!(said(&far, &[0, 0, 0, 0, 9, 0, 0, 0]).contains("holds more than its case `none`"));
    assert!(said(&far, &[3, 0, 0, 0, 9, 9, 1, 0]).contains("holds more than its case `far`"));

    let part = Record { partial: true, ..record(3, vec![number("a", Number::U8, 1), number("b", Number::U8, 2)]) };
    let part = [Shape::Record(part)];
    assert_eq!(said(&part, &[2, 0, 8]), "");
    assert!(said(&part, &[2, 1, 8]).contains("`a`, which is unset"));
    assert!(said(&part, &[6, 0, 8]).contains("where it has no field"));
}

#[test]
fn a_body_is_read_to_its_end_also_when_it_is_large() {
    let text = [Shape::Record(record(0, vec![Field::body("words", Type::Text)]))];
    // A letter of two bytes over every edge between pieces.
    let mut long = "a".to_string() + &"é".repeat(1_500_000);
    assert_eq!(said(&text, long.as_bytes()), "");
    long.push('!');
    let mut bytes = long.into_bytes();
    let last = bytes.len() - 2;
    bytes[last] = 0xFF;
    assert!(said(&text, &bytes).contains("no UTF-8"));
    assert!(said(&text, &[b'a', 0xC3]).contains("no UTF-8"));

    let side = |name: &str, at| Field::new(name, Type::Number(Number::U32), at);
    let cells = Field {
        says: Says { sides: vec![0, 1], ..Says::default() },
        ..Field::body("cells", Type::List(Box::new(Type::Number(Number::Bool))))
    };
    let grid = [Shape::Record(record(8, vec![side("rows", 0), side("columns", 4), cells]))];
    let mut bytes = [&1500u32.to_le_bytes()[..], &2000u32.to_le_bytes()].concat();
    bytes.resize(8 + 3_000_000, 1);
    assert_eq!(said(&grid, &bytes), "");
    bytes[8 + 2_345_678] = 4;
    assert!(said(&grid, &bytes).contains("item 2345678, which is 4"));
    bytes.pop();
    assert!(said(&grid, &bytes).contains("2999999 items, and its sides say 3000000"));
    let pairs = [Shape::Record(record(0, vec![Field::body("pairs", Type::List(Box::new(Type::Number(Number::U16))))]))];
    assert!(said(&pairs, &[1, 2, 3]).contains("no whole number of items of 2"));
}

#[test]
fn each_finding_names_the_node_it_is_about() {
    let mut source = empty(1);
    let root = source.root();
    let none = source.kinds.use_kind(Name::new(LIBRARY, 77), "stranger");
    let titled = {
        let title = Field { identity: Some(Name::new(LIBRARY, 5)), ..Field::new("title", Type::Text, 0) };
        let title = Field { says: Says { required: true, ..Says::default() }, ..title };
        let shape = source.kinds.add_shape(Shape::Record(record(0, vec![title]))).unwrap();
        let kind = source.kinds.use_kind(Name::new(LIBRARY, 4), "book");
        source.kinds.describe(kind, 0, Reads::Shape(shape));
        kind
    };
    let title = source.kinds.use_kind(Name::new(LIBRARY, 5), "title");
    source.kinds.describe(title, 0, source.kinds.kind(FOLDER).reads);
    let at = |x: f32| [x, 0.0, 0.0].map(f32::to_le_bytes).concat();

    let folder = source.add_last(root, FOLDER, b"fine").unwrap();
    source.add_last(folder, PLACE, &at(1.0)).unwrap();
    assert_eq!(check(&source), []);
    let place = source.add_last(folder, PLACE, &at(2.0)[..11]).unwrap();
    let unset = source.add_last(root, PLACE, &[]).unwrap();
    let stranger = source.add_last(root, none, b"?").unwrap();
    let book = source.add_last(root, titled, &[]).unwrap();
    let gone = source.add_last(root, TAG, &[]).unwrap();
    let uses = Relation(1);
    source.connect(unset, 0, uses, gone, &[]).unwrap();
    source.connect(unset, 1, uses, Id::NONE, b"a chair").unwrap();
    source.connect(unset, 2, uses, folder, &[1]).unwrap();
    source.delete(gone).unwrap();
    let found = check(&source);
    let found: Vec<_> = found.iter().map(|one| (one.node, one.reference, one.what)).collect();
    let all = [
        (place, None, What::Twice),
        (place, None, What::Payload),
        (unset, Some(0), What::Dangling),
        (unset, Some(1), What::Unbound),
        (unset, Some(2), What::Data),
        (stranger, None, What::Unknown),
        (book, None, What::Missing),
    ];
    assert_eq!(found, all);
    source.add_last(book, title, b"Emma").unwrap();
    assert!(check(&source).iter().all(|one| one.node != book));
}

/// Adds a copy of a tree under another node, with ids of its own, and answers its root.
fn copy(source: &mut Source, id: Id, parent: Id) -> Id {
    let order: Vec<Id> = source.walk(id).collect();
    let mut new = std::collections::HashMap::new();
    for &one in &order {
        let into = new.get(&source.parent(one)).copied().unwrap_or(parent);
        let into = if one == id { parent } else { into };
        let payload = source.payload(one).own();
        let made = Id::new(source.next_id());
        source.add_content(made, into, usize::MAX, source.kind(one).unwrap(), payload.payload()).unwrap();
        new.insert(one, made);
    }
    for &one in &order {
        let references: Vec<_> = source.references(one).map(|r| (r.relation, r.target, r.data.to_vec())).collect();
        for (relation, target, data) in references {
            let target = new.get(&target).copied().unwrap_or(target);
            source.connect(new[&one], usize::MAX, relation, target, &data).unwrap();
        }
    }
    new[&id]
}

#[test]
fn a_tree_has_one_hash_wherever_it_lies_and_another_once_it_changes() {
    let mut chance = Chance::new(71);
    let mut source = empty(1);
    let mut by_hand = ByHand::of(&source);
    edit(&mut source, &mut by_hand, &mut chance, 400);
    let root = source.root();
    let large = source.add_last(root, common::BYTES, &chance.bytes(3_000_000)).unwrap();
    let tops: Vec<Id> = source.children(root).collect();
    for &top in &tops {
        let was = tree::hash(&source, top).unwrap();
        let other = copy(&mut source, top, root);
        assert_eq!(tree::hash(&source, other).unwrap(), was);
        source.move_to(other, root, 0).unwrap();
        assert_eq!(tree::hash(&source, other).unwrap(), was);
        // One more child at the end of any node in it is another tree.
        let inside: Vec<Id> = source.walk(other).collect();
        let more = source.add_last(chance.one(&inside), FOLDER, b"").unwrap();
        assert_ne!(tree::hash(&source, other).unwrap(), was);
        source.delete(more).unwrap();
        assert_eq!(tree::hash(&source, other).unwrap(), was);
    }
    let was = tree::hash(&source, large).unwrap();
    source.splice(large, 2_500_000, 1, &[source.payload(large).to_vec().unwrap()[2_500_000] ^ 1]).unwrap();
    assert_ne!(tree::hash(&source, large).unwrap(), was);
    source.delete(large).unwrap();
    assert!(tree::hash(&source, large).is_err());
    assert_eq!(
        tree::hash(&empty(1), empty(1).root()).unwrap().to_string(),
        "8618f146754933f4e28d80cc841c0741def71d54fc401e6e0b23a1d62aea3877"
    );
}

#[test]
fn a_build_leaves_out_what_only_editing_needs() {
    let mut source = empty(1);
    let root = source.root();
    let draft = source.kinds.use_kind(Name::new(LIBRARY, 9), "draft");
    source.kinds.describe(draft, facts::EDITING, source.kinds.kind(FOLDER).reads);
    let kept = source.add_last(root, FOLDER, b"kept").unwrap();
    let layers = source.add_last(kept, draft, b"layers").unwrap();
    let inside = source.add_last(layers, FOLDER, b"inside").unwrap();
    let last = source.add_last(root, FOLDER, b"last").unwrap();
    let gone = source.add_last(root, FOLDER, b"gone").unwrap();
    for target in [kept, inside, gone, layers] {
        source.connect(last, usize::MAX, Relation(0), target, &[]).unwrap();
    }
    source.delete(gone).unwrap();
    let there = There { source: SourceId([8; 16]), state: Hash::of(b"then"), locator: "other.ss".into(), node: Id::new(4) };
    let stand = stand_for(&mut source, root, &there).unwrap();

    let state = file::state(&source).unwrap();
    let mut met = Vec::new();
    let made = build::build(&source, state, "edited.ss", &mut |made, id| {
        met.push(id);
        if id == kept { made.set_payload(id, b"flat") } else { Ok(()) }
    });
    let made = made.unwrap();
    assert!(met.contains(&stand) && !met.contains(&inside));
    assert_eq!([layers, inside].map(|id| made.kind(id)), [None, None]);
    assert!(made.payload(kept) == Payload::Small(b"flat") && source.payload(kept) == Payload::Small(b"kept"));
    assert_eq!(made.references(last).map(|one| one.target).collect::<Vec<_>>(), [kept, gone]);
    let from = build::made_from(&made).unwrap();
    assert_eq!((from.source, from.state, from.locator.as_str()), (source.id, state, "edited.ss"));
    assert_eq!(dependencies(&made).len(), 2);
    assert!(build::made_from(&source).is_none() && made.id == build::identity(source.id) && made.id != source.id);

    // One state makes one build, and a build of a build says what that one was.
    let nothing = &mut |_: &mut Source, _: Id| Ok(());
    let again = build::build(&source, state, "edited.ss", nothing).unwrap();
    let twice = build::build(&source, state, "edited.ss", nothing).unwrap();
    assert_eq!(file::state(&again).unwrap(), file::state(&twice).unwrap());
    let of_it = build::build(&again, file::state(&again).unwrap(), "", nothing).unwrap();
    assert_eq!(build::made_from(&of_it).unwrap().source, again.id);
    assert!(build::build(&Source::new(SourceId([1; 16])), state, "", nothing).is_err());
}
