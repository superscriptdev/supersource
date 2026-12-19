//! Records declared as nodes, and what stands for a node of another source.

mod common;

use common::{Chance, shapes};
use supersource::elsewhere::{self, Dependency, There};
use supersource::kinds::shape::{Number, Record, Shape};
use supersource::kinds::{Kinds, Name, Reads, facts};
use supersource::own::{self, Own};
use supersource::records::{self, Declared, Fault, declare};
use supersource::text::put;
use supersource::{Hash, Id, Source, SourceId};

/// A source whose root is a kind of its own, with Supersource's kinds in it.
fn library(id: u8) -> (Source, Own) {
    let mut source = Source::new(SourceId([id; 16]));
    let own = Own::of(&mut source.kinds);
    let root = source.kinds.use_kind(Name::new(source.id, 0), "library");
    source.add_root(root, &[]).unwrap();
    (source, own)
}

fn record(source: &mut Source, own: &Own, name: &str, partial: bool) -> Id {
    let says = [&[0u8; 10][..], &[partial as u8, 0, 0, 0, 0, 0], name.as_bytes()].concat();
    source.add_last(source.root(), own.kind(own::RECORD), &says).unwrap()
}

/// A field that lies where the rule puts it.
fn field(source: &mut Source, own: &Own, parent: Id, name: &str, holds: u8, of: Option<Id>) -> Id {
    field_of(source, own, parent, name, holds, of, 0, false)
}

#[allow(clippy::too_many_arguments)]
fn field_of(source: &mut Source, own: &Own, parent: Id, name: &str, holds: u8, of: Option<Id>, lists: u8, body: bool) -> Id {
    let numbers = [(-1i64).to_le_bytes(), 1i64.to_le_bytes(), 0i64.to_le_bytes(), (-1i64).to_le_bytes()].concat();
    let says = [&numbers[..], &[holds, lists, body as u8, 0, 0, 0, 0, 0], name.as_bytes()].concat();
    let node = source.add_last(parent, own.kind(own::FIELD), &says).unwrap();
    if let Some(of) = of {
        source.connect(node, 0, own.relation(own::HOLDS), of, &[]).unwrap();
    }
    node
}

fn kind(source: &mut Source, own: &Own, name: &str, holds: Id) -> Id {
    let node = source.add_last(source.root(), own.kind(own::KIND), &[&[0, 0, 1, 0, 1], name.as_bytes()].concat()).unwrap();
    source.connect(node, 0, own.relation(own::HOLDS), holds, &[]).unwrap();
    node
}

const F32: u8 = Number::F32 as u8;
const U8: u8 = Number::U8 as u8;

fn why(found: Result<Declared, Vec<Fault>>) -> Vec<(Id, String)> {
    found.err().unwrap().into_iter().map(|fault| (fault.node, fault.why)).collect()
}

#[test]
fn a_record_lies_by_the_rule_and_its_kind_is_its_node() {
    let (mut source, own) = library(1);
    // A placed thing: a point in it, how far it is turned, and what it is called.
    let place = record(&mut source, &own, "Place", false);
    let point = record(&mut source, &own, "Point", false);
    let seen = field(&mut source, &own, place, "seen", Number::Bool as u8, None);
    let at = field(&mut source, &own, place, "at", own::SHAPE, Some(point));
    field(&mut source, &own, point, "x", F32, None);
    let y = field(&mut source, &own, point, "y", F32, None);
    source.add_last(y, own.kind(own::UNIT), b"metres").unwrap();
    source.add_last(y, own.kind(own::USUAL), &2f32.to_le_bytes()).unwrap();
    field_of(&mut source, &own, place, "name", own::TEXT, None, 0, true);
    let of_place = kind(&mut source, &own, "place", place);

    let found = declare(&source, &[]).unwrap();
    let about = found.kinds.kind(found.kinds.find(Name::new(source.id, of_place.number())).unwrap());
    assert_eq!((about.label.as_str(), about.facts), ("place", facts::ABOUT | facts::ONE));
    let Reads::Shape(shape) = about.reads else { panic!() };
    assert_eq!(shape, found.shapes[&place]);
    let Shape::Record(record) = &found.kinds.shapes()[shape as usize] else { panic!() };
    assert_eq!((record.size, record.align, record.identity), (12, 4, Some(Name::new(source.id, place.number()))));
    let lies: Vec<_> = record.fields.iter().map(|field| (field.name.as_str(), field.offset, field.body)).collect();
    assert_eq!(lies, [("seen", 0, false), ("at", 4, false), ("name", 0, true)]);
    let Shape::Record(record) = &found.kinds.shapes()[found.shapes[&point] as usize] else { panic!() };
    let says = &record.fields[1].says;
    assert_eq!((says.unit.as_deref(), says.usual.as_deref()), (Some("metres"), Some(&2f32.to_le_bytes()[..])));

    // Another name and another order of the nodes leave each field the one it is.
    let x = source.children(point).next().unwrap();
    source.splice(seen, 40, 4, b"visible").unwrap();
    source.move_to(at, place, 0).unwrap();
    let after = declare(&source, &[]).unwrap();
    let (before, now) = (Reads::Shape(found.shapes[&place]), after.shapes[&place]);
    let mut both = found.kinds.clone();
    let now = both.adopt_about(&after.kinds, after.kinds.kinds().iter().find(|one| one.reads == Reads::Shape(now)).unwrap()).reads;
    let bytes = [&[1, 0, 0, 0][..], &5f32.to_le_bytes(), &6f32.to_le_bytes(), b"door"].concat();
    let moved = [&5f32.to_le_bytes()[..], &6f32.to_le_bytes(), &[1, 0, 0, 0], b"door"].concat();
    assert_eq!(both.convert(before, now, &bytes), Some(moved));
    assert!(source.held(x) == supersource::source::Held::Here);
}

#[test]
fn one_field_of_a_record_whose_fields_may_be_unset_is_said_alone() {
    let (mut source, own) = library(1);
    let place = record(&mut source, &own, "Place", false);
    let part = record(&mut source, &own, "Change of a place", true);
    for name in ["x", "y", "turn"] {
        let of = field(&mut source, &own, place, name, F32, None);
        let usual = if name == "turn" { 9f32 } else { 0f32 };
        source.add_last(of, own.kind(own::USUAL), &usual.to_le_bytes()).unwrap();
    }
    source.connect(part, 0, own.relation(own::HOLDS), place, &[]).unwrap();
    let found = declare(&source, &[]).unwrap();
    let [place, part] = [place, part].map(|id| Reads::Shape(found.shapes[&id]));
    // Only `y` is set, so the rest is as usual where it is read as a whole record.
    let only_y = [&[0b010, 0, 0, 0, 0, 0, 0, 0][..], &5f32.to_le_bytes(), &[0; 4]].concat();
    let all = [0f32, 5.0, 9.0].map(f32::to_le_bytes).concat();
    assert_eq!(found.kinds.convert(part, place, &only_y), Some(all));
}

#[test]
fn what_can_not_be_is_said_of_the_node_that_says_it() {
    let (mut source, own) = library(1);
    let tree = record(&mut source, &own, "Tree", false);
    let height = field(&mut source, &own, tree, "height", F32, None);
    // A list of itself is nodes of their own, and one of itself in place has no end.
    let branches = field_of(&mut source, &own, tree, "branches", own::SHAPE, Some(tree), 1, false);
    assert!(declare(&source, &[]).is_ok());
    let trunk = field(&mut source, &own, tree, "trunk", own::SHAPE, Some(tree));
    assert!(declare(&source, &[]).unwrap().kinds.find(Name::new(source.id, trunk.number())).is_some());
    let round = record(&mut source, &own, "Round", false);
    field(&mut source, &own, round, "again", own::SHAPE, Some(round));
    assert_eq!(why(declare(&source, &[]))[0].0, round);
    source.delete(round).unwrap();
    source.delete(trunk).unwrap();

    source.splice(height, 32, 1, &[99]).unwrap();
    assert!(why(declare(&source, &[]))[0].1.contains("type 99"));
    source.splice(height, 32, 1, &[U8]).unwrap();
    source.add_last(height, own.kind(own::LEAST), &[1, 2, 3]).unwrap();
    assert!(why(declare(&source, &[]))[0].1.contains("height"));
    source.delete(height).unwrap();

    // Two bodies, a record that is gone and something that is no record.
    for name in ["one", "two"] {
        field_of(&mut source, &own, tree, name, own::TEXT, None, 0, true);
    }
    assert_eq!(why(declare(&source, &[]))[0].0, tree);
    source.delete(tree).unwrap();
    let other = record(&mut source, &own, "Other", false);
    let holds = field(&mut source, &own, other, "holds", own::SHAPE, Some(branches));
    assert_eq!(why(declare(&source, &[]))[0].0, holds);
    source.disconnect(holds, 0).unwrap();
    source.connect(holds, 0, own.relation(own::HOLDS), source.root(), &[]).unwrap();
    assert!(why(declare(&source, &[]))[0].1.contains("no record"));
}

#[test]
fn a_record_of_another_source_is_held_by_what_stands_for_it() {
    let (mut shared, own) = library(1);
    let colour = record(&mut shared, &own, "Colour", false);
    for name in ["red", "green", "blue"] {
        field(&mut shared, &own, colour, name, U8, None);
    }
    let state = supersource::file::state(&shared).unwrap();
    let (mut source, own) = library(2);
    let root = source.root();
    let there = There { source: shared.id, state, locator: "shared.ss".into(), node: colour };
    let stand = elsewhere::stand_for(&mut source, root, &there).unwrap();
    assert_eq!(elsewhere::stand_for(&mut source, root, &there).unwrap(), stand);
    assert_eq!(elsewhere::all(&source), [(stand, there.clone())]);
    let lamp = record(&mut source, &own, "Lamp", false);
    field(&mut source, &own, lamp, "power", Number::U16 as u8, None);
    let of = field(&mut source, &own, lamp, "colour", own::SHAPE, Some(stand));

    assert_eq!(why(declare(&source, &[]))[0].0, of);
    let library = declare(&shared, &[]).unwrap();
    let found = declare(&source, &[&library]).unwrap();
    let Shape::Record(record) = &found.kinds.shapes()[found.shapes[&lamp] as usize] else { panic!() };
    assert_eq!((record.size, record.fields[1].offset), (6, 2));

    // A newer state of the other source is one change, in the dependency.
    let (dependency, on) = elsewhere::dependencies(&source).remove(0);
    assert_eq!(on, Dependency { source: shared.id, state, locator: "shared.ss".into() });
    elsewhere::pin(&mut source, dependency, Hash::of(b"newer")).unwrap();
    assert_eq!(elsewhere::read(&source, stand).unwrap().state, Hash::of(b"newer"));
    assert!(elsewhere::pin(&mut source, stand, state).is_err());
}

#[test]
fn shapes_come_back_from_the_nodes_that_declare_them() {
    let mut chance = Chance::new(51);
    for turn in 0..300 {
        let kinds = shapes(&mut chance);
        let (mut source, _) = library(3);
        let root = source.root();
        let nodes = records::write(&mut source, root, &kinds).unwrap();
        let found = declare(&source, &[]).unwrap_or_else(|faults| panic!("turn {turn}: {faults:?}"));
        for (at, &node) in nodes.iter().enumerate().filter(|(_, node)| node.is_some()) {
            let back = &found.kinds.shapes()[found.shapes[&node] as usize];
            let layout = |kinds: &Kinds, at: u32| kinds.layout_of(Reads::Shape(at));
            assert_eq!(layout(&found.kinds, found.shapes[&node]), layout(&kinds, at as u32), "turn {turn}, shape {at}: {back:?}");
            if let (Shape::Record(back), Shape::Record(was)) = (back, &kinds.shapes()[at]) {
                let says = |record: &Record| record.fields.iter().map(|field| field.says.clone()).collect::<Vec<_>>();
                assert_eq!((says(back), back.together, back.align), (says(was), was.together, was.align));
            }
        }
        assert_eq!(found.kinds.kinds()[0].label, "side");
        assert_eq!(found.kinds.relations()[0].label, "to");
    }
}

#[test]
fn declarations_by_chance_are_read_or_refused() {
    let mut chance = Chance::new(52);
    for _ in 0..300 {
        let (mut source, _) = library(4);
        let root = source.root();
        records::write(&mut source, root, &shapes(&mut chance)).unwrap();
        for _ in 0..1 + chance.up_to(4) {
            let id = Id::new(1 + chance.up_to(source.next_id() - 1));
            let length = source.payload(id).len();
            match chance.up_to(4) {
                0 if source.kind(id).is_some() => source.delete(id).unwrap(),
                1 if length > 0 => {
                    let byte = chance.next() as u8;
                    source.splice(id, chance.up_to(length.min(40)), 1, &[byte]).unwrap();
                }
                2 if source.references(id).len() > 0 => {
                    let relation = source.references(id).next().unwrap().relation;
                    source.disconnect(id, 0).unwrap();
                    source.connect(id, 0, relation, Id::new(chance.up_to(source.next_id())), &[]).unwrap();
                }
                3 if length > 0 => source.splice(id, length - 1, 1, &[]).unwrap(),
                _ => {}
            }
        }
        if let Err(faults) = declare(&source, &[]) {
            assert!(!faults.is_empty());
        }
    }
}

const BOOKS: &str = r#"library  n0
  ...
  choice  {} "Binding"   @binding
    case  {value 0} "paper"
    case  {value 1} "cloth"
      field  {offset -1, count 1, elsewhere -1, holds u16} "threads"
  record  {} "Chapter"   @chapter
    field  {offset -1, count 1, elsewhere -1, holds text, body true} "words"
    field  {offset -1, count 1, elsewhere -1, holds record, lists 1} "inside"   @inside
      --holds--> @chapter
  record  {} "Book"   @book
    field  {offset -1, count 1, elsewhere -1, holds u32} "pages"   @pages
    field  {offset -1, count 1, elsewhere -1, holds record} "binding"
      --holds--> @binding
    field  {offset -1, count 1, elsewhere -1, holds text, required true} "title"   @title
    field  {offset -1, count 1, elsewhere -1, holds text, lists 1} "authors"
    field  {offset -1, count 1, elsewhere -1, holds record, lists 1} "chapters"
      --holds--> @chapter
    field  {offset -1, count 1, elsewhere -1, holds record} "foreword"
      --holds--> @chapter
    field  {offset -1, count 1, elsewhere -1, holds f32, apart true} "weight"
  kind  {} "book"   @kind
    --holds--> @book
  record  {} "Person"   @person
    field  {offset -1, count 1, elsewhere -1, holds text} "title"
  kind  {} "person"
    --holds--> @person
"#;

#[test]
fn a_record_with_texts_and_lists_is_a_node_with_a_node_for_each() {
    let (mut source, _) = library(1);
    put(&mut source, BOOKS, &[], false).unwrap_or_else(|why| panic!("{why}"));
    let found = declare(&source, &[]).unwrap_or_else(|why| panic!("{why:?}")).kinds;
    let mut shelf = Source::new(SourceId([2; 16]));
    shelf.number_from(1000).unwrap();
    let root = shelf.kinds.use_kind(Name::new(shelf.id, 0), "shelf");
    shelf.add_root(root, &[]).unwrap();
    let text = r#"shelf  0x   n1000
  book  {pages 320, binding cloth {threads 4}}
    title  "Emma"
    authors  "Jane Austen"
    authors  "Somebody else"
    chapters  "It began."
      inside  "A part of it."
        inside  "And one of that."
    chapters  "It ended."
    foreword  "Read this first."
    weight  0.5
  person  raw 0x
    title  "Reader"
"#;
    let text = text.replace("  person  raw 0x\n", "  person\n");
    put(&mut shelf, &text, &[&found], false).unwrap_or_else(|why| panic!("{why}"));
    // Two records have a field called `title`, and the one it stands in says which.
    let mut shown = String::new();
    supersource::text::cat(&shelf, shelf.root(), Default::default(), &mut |line| {
        let line = line.rsplit_once("   n").map_or(line, |(line, _)| line);
        shown += &format!("{line}\n");
    })
    .unwrap();
    assert_eq!(shown.replace("shelf  0x", "shelf  0x   n1000"), text);
    assert!(supersource::check::check(&shelf).iter().all(|one| one.node == shelf.root()));

    // A book without its title is told of, and one with two.
    let book = shelf.children(shelf.root()).next().unwrap();
    let title = shelf.children(book).next().unwrap();
    let kind = shelf.kind(title).unwrap();
    shelf.add_last(book, kind, b"Another").unwrap();
    shelf.move_to(title, shelf.root(), 0).unwrap();
    shelf.delete(shelf.children(book).last().unwrap()).unwrap();
    let said: Vec<String> = supersource::check::check(&shelf).into_iter().map(|one| one.why).collect();
    assert!(said.contains(&"`book` has no `title`".to_string()), "{said:?}");
}

#[test]
fn a_source_follows_its_declarations_when_they_change() {
    let (mut source, _) = library(1);
    put(&mut source, BOOKS, &[], false).unwrap();
    let before = declare(&source, &[]).unwrap();
    let mut shelf = Source::new(SourceId([2; 16]));
    let root = shelf.kinds.use_kind(Name::new(shelf.id, 0), "shelf");
    shelf.add_root(root, &[]).unwrap();
    let text = "shelf n0\n  book {pages 320, binding cloth {threads 4}}\n    title \"Emma\"\n  book {pages 70000}";
    put(&mut shelf, text, &[&before.kinds], false).unwrap();

    // The pages are told by another name and come after a price with a usual value, and the cases change their numbers.
    let named = |name: &str| {
        let is_it = |id: &Id| {
            supersource::text::print(&source.kinds, source.kinds.kind(source.kind(*id).unwrap()).reads, source.payload(*id), true)
                .unwrap()
                .0
                .ends_with(&format!("\"{name}\""))
        };
        source.walk(source.root()).find(is_it).unwrap()
    };
    let (pages, paper, cloth, book) = (named("pages"), named("paper"), named("cloth"), named("Book"));
    let change = format!(
        "record {{}} \"Book\" {book}\n  field {{offset -1, count 1, elsewhere -1, holds f64}} \"price\"\n    usual 0x0000000000000840\n  ...\n  field {{offset -1, count 1, elsewhere -1, holds u64}} \"sheets\" {pages}\ncase {{value 7}} \"paper\" {paper}\ncase {{value 9}} \"cloth\" {cloth}\n  ...\n"
    );
    put(&mut source, &change, &[], false).unwrap_or_else(|why| panic!("{why}\n{change}"));
    let now = declare(&source, &[]).unwrap_or_else(|why| panic!("{why:?}"));
    let was = supersource::file::state(&shelf).unwrap();
    let done = records::take_up(&mut shelf, &now).unwrap();
    let books: Vec<Id> = shelf.children(shelf.root()).collect();
    let say = |id: Id| {
        supersource::text::print(&shelf.kinds, shelf.kinds.kind(shelf.kind(id).unwrap()).reads, shelf.payload(id), true).unwrap().0
    };
    assert_eq!(say(books[0]), "{price 3, binding cloth {threads 4}, sheets 320}");
    assert_eq!(say(books[1]), "{price 3, binding paper, sheets 70000}");
    assert!(records::take_up(&mut shelf, &now).unwrap().step.is_empty());
    // It is a step like any other, so it is taken back.
    let mut again = shelf.clone();
    done.back.apply(&mut again).unwrap();
    assert_eq!(supersource::file::state(&again).unwrap(), was);

    // 70,000 sheets have no place in 16 bits, so nothing is changed and the book is named.
    put(&mut source, &format!("field {{offset -1, count 1, elsewhere -1, holds u16}} \"sheets\" {pages}"), &[], false).unwrap();
    let small = declare(&source, &[]).unwrap();
    let state = supersource::file::state(&shelf).unwrap();
    let faults = records::take_up(&mut shelf, &small).unwrap_err();
    assert_eq!(faults.iter().map(|fault| fault.node).collect::<Vec<_>>(), [books[1]]);
    assert_eq!(supersource::file::state(&shelf).unwrap(), state);
}
