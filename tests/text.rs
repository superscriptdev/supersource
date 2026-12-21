//! A source as text: what is printed comes back as no change, and what a text says is what the source becomes.

mod common;

use common::{BYTES, ByHand, Chance, FOLDER, LIBRARY, edit, empty, shapes};
use supersource::file::{File, How};
use supersource::kinds::shape::{Field, Number, Record, Says, Shape, Type};
use supersource::kinds::{Identity, Kinds, Reads};
use supersource::text::{Cursor, FieldRead, Show, cat, fields, print, put, read, stamp};
use supersource::{Id, Payload, Source, file, own};

fn shown(source: &Source, id: Id, show: Show) -> String {
    let mut text = String::new();
    cat(source, id, show, &mut |line| text += &format!("{line}\n")).unwrap();
    text
}

const WHOLE: Show = Show { whole: true, depth: None };

/// What a text does to a source that is thrown away after it.
fn refused(source: &Source, text: &str) -> String {
    let mut source = source.clone();
    let before = file::state(&source).unwrap();
    let why = put(&mut source, text, &[], false).expect_err(text).to_string();
    assert_eq!(file::state(&source).unwrap(), before);
    why
}

#[test]
fn every_payload_comes_back_from_its_text() {
    let mut chance = Chance::new(81);
    for turn in 0..400 {
        let kinds = shapes(&mut chance);
        for at in 0..kinds.shapes().len() as u32 {
            let reads = Reads::Shape(at);
            let size = kinds.shapes()[at as usize].size() as usize;
            for length in [size, size, size + 1 + chance.up_to(70) as usize, chance.up_to(90) as usize] {
                // Bytes by chance, small ones since those are more often a truth or a case, and zeros.
                let mut bytes = chance.bytes(length);
                match chance.up_to(3) {
                    0 => bytes.iter_mut().for_each(|byte| *byte &= 1),
                    1 => bytes.fill(0),
                    _ => {}
                }
                let (line, rows) = print(&kinds, reads, Payload::Small(&bytes), true).unwrap();
                let rows: Vec<(usize, &str)> = rows.iter().map(|row| (0, row.as_str())).collect();
                if line.is_empty() && rows.is_empty() {
                    assert_eq!((bytes.len(), size), (0, 0), "turn {turn}");
                    continue;
                }
                let mut cursor = Cursor::new(&line);
                let back =
                    read(&kinds, reads, &mut cursor, &rows).unwrap_or_else(|why| panic!("turn {turn}: {line} {rows:?}: {why:?}"));
                assert_eq!((back.bytes, back.kept, cursor.rest()), (bytes, None, ""), "turn {turn}: {line} {rows:?}");
            }
        }
    }
}

#[test]
fn text_that_comes_back_as_it_was_printed_is_no_change() {
    let mut chance = Chance::new(82);
    for _ in 0..12 {
        let mut source = empty(1);
        let mut by_hand = ByHand::of(&source);
        edit(&mut source, &mut by_hand, &mut chance, 500);
        for show in [WHOLE, Show::default(), Show { whole: false, depth: Some(2) }] {
            let mut text = format!("source {}\n\n", source.id);
            text += &shown(&source, source.root(), show);
            text += &stamp(&source, source.root()).unwrap();
            let done = put(&mut source, &text, &[], false).unwrap();
            assert_eq!(done.made.step.changes, []);
        }
    }
}

#[test]
fn a_source_becomes_what_the_text_of_another_state_says() {
    let mut chance = Chance::new(83);
    for _ in 0..25 {
        let mut source = empty(1);
        let mut by_hand = ByHand::of(&source);
        edit(&mut source, &mut by_hand, &mut chance, 200);
        let (mut later, mut later_by_hand) = (source.clone(), by_hand.clone());
        edit(&mut later, &mut later_by_hand, &mut chance, 60);
        // A text has no way to bring back a node that is gone, so it goes from the later state to the earlier one's nodes.
        let mut text = String::new();
        let (from, to) = (&mut source, &later);
        for line in shown(to, to.root(), WHOLE).lines() {
            let (before, id) = line.rsplit_once("   n").unwrap_or((line, ""));
            let is_new = !line.trim_start().starts_with(['|', '-']) && from.kind(Id::new(id.parse().unwrap_or(0))).is_none();
            text += &if is_new { format!("{before}   @{id}\n") } else { named(line, from) + "\n" };
        }
        // An id that came and went in the later state is no new node's.
        from.number_from(to.next_id()).unwrap();
        let was = file::state(from).unwrap();
        let done = put(from, &text, &[], false).unwrap_or_else(|why| panic!("{why}\n{text}"));
        // The text of both is the same but for the numbers of the new nodes.
        let mut made = shown(from, from.root(), WHOLE);
        let mut want = shown(to, to.root(), WHOLE);
        for (name, id) in &done.named {
            want = replaced(&want, &format!("n{name}"), &format!("<{name}>"));
            made = replaced(&made, &id.to_string(), &format!("<{name}>"));
        }
        for (made, want) in made.lines().zip(want.lines()) {
            assert_eq!(made, want);
        }
        assert_eq!(made.len(), want.len());
        // And it is taken back by what it answers.
        done.made.back.apply(from).unwrap();
        assert_eq!(file::state(from).unwrap(), was);
    }
}

/// A line with what it points at by name where that is new.
fn named(line: &str, from: &Source) -> String {
    let Some((before, target)) = line.rsplit_once("--> n") else { return line.into() };
    let Ok(number) = target.parse() else { return line.into() };
    if line.trim_start().starts_with("--") && from.kind(Id::new(number)).is_none() {
        return format!("{before}--> @{target}");
    }
    line.into()
}

fn replaced(text: &str, id: &str, with: &str) -> String {
    let ends =
        |line: &str| if line.ends_with(&format!(" {id}")) { line[..line.len() - id.len()].to_string() + with } else { line.into() };
    text.lines().map(|line| ends(line) + "\n").collect()
}

/// A table of three columns, text with a heading and a relation that says which row.
fn table() -> Source {
    let mut source = empty(1);
    let kinds = &mut source.kinds;
    let number = |name: &str, number, at| Field::new(name, Type::Number(number), at);
    let mut x = number("x", Number::F32, 4);
    x.says = Says { default: Some(7f32.to_le_bytes().to_vec()), ..Says::default() };
    let row = Record {
        size: 12,
        align: 4,
        fields: vec![number("id", Number::U32, 0), x, number("flag", Number::Bool, 8)],
        ..Record::default()
    };
    let row = kinds.add_shape(Shape::Record(row)).unwrap();
    let fields = vec![number("columns", Number::U32, 0), Field::body("rows", Type::List(Box::new(Type::Shape(row))))];
    let table = kinds.add_shape(Shape::Record(Record { size: 4, align: 4, fields, ..Record::default() })).unwrap();
    let fields = vec![number("level", Number::U8, 0), Field::body("words", Type::Text)];
    let heading = kinds.add_shape(Shape::Record(Record { size: 1, align: 1, fields, ..Record::default() })).unwrap();
    let one =
        kinds.add_shape(Shape::Record(Record { size: 8, align: 8, fields: vec![number("", Number::I64, 0)], ..Record::default() }));
    for (number, name, shape) in [(50, "table", table), (51, "heading", heading)] {
        let kind = kinds.use_kind(Identity::new(LIBRARY, number), name);
        kinds.describe(kind, 0, Reads::Shape(shape));
    }
    let relation = kinds.use_relation(Identity::new(LIBRARY, 60), "row-of");
    kinds.describe_relation(relation, Reads::Shape(one.unwrap()));
    source
}

const TABLE: &str = r#"folder  "root"   n0
  table  {columns 3} [id, x, flag]   @rows
    | 1, 1.5, true
    | 2, -2.25, false
  heading  {level 2} "Café \"one\"\nand two"   @title
    --row-of 1--> @rows
    --about--> unbound "a chair"
  bytes  0x00ff
"#;

#[test]
fn a_text_adds_moves_restates_and_takes_away() {
    let mut source = table();
    let done = put(&mut source, TABLE, &[], false).unwrap();
    assert_eq!(done.named, [("rows".to_string(), Id::new(1)), ("title".to_string(), Id::new(2))]);
    let text = shown(&source, source.root(), Show::default());
    let want = TABLE.replace("--> @rows", "--> n1").replace("@rows", "n1").replace("@title", "n2").replace("0x00ff", "0x00ff   n3");
    assert_eq!(text, want);

    // One row changed is that row's bytes, and a column that is left out has its default.
    let rows = "table  {columns 3} [flag, id]   n1\n  | true, 1\n  | false, 2";
    put(&mut source, rows, &[], false).unwrap();
    assert!(shown(&source, Id::new(1), WHOLE).contains("| 2, 7, false"));
    let one = put(&mut source, "table  {columns 3} [id, x, flag]   n1\n  | 1, 7, true\n  | 2, 8, false", &[], false).unwrap();
    assert_eq!(one.made.step.changes.len(), 1);
    assert!(one.made.step.changes[0].to_string().starts_with("splice n1 at 16, 12 bytes"), "{}", one.made.step.changes[0]);

    // With `...` nothing is taken away, and what comes after it is last.
    put(&mut source, "folder  n0\n  folder \"first\" @a\n  ...\n  folder \"last\"\n    --uses--> @a", &[], false).unwrap();
    let children: Vec<u64> = source.children(source.root()).map(Id::number).collect();
    assert_eq!(children, [4, 1, 2, 3, 5]);
    assert_eq!(source.references(Id::new(5)).next().unwrap().target, Id::new(4));
    // A node that has no payload on its line keeps the one it has.
    assert!(source.payload(source.root()) == Payload::Small(b"root"));

    // Without it, what is left out goes, and a node that is said elsewhere has moved there first.
    put(&mut source, "folder \"root\" n0\n  folder \"last\" n5\n    table n1", &[], false).unwrap();
    assert_eq!(source.walk(source.root()).map(Id::number).collect::<Vec<_>>(), [0, 5, 1]);
    assert_eq!(source.references(Id::new(5)).len(), 0);
    assert_eq!(shown(&source, Id::new(1), WHOLE).lines().count(), 3);

    // A parent and its child change places.
    put(&mut source, "folder \"root\" n0\n  table n1\n    folder n5", &[], false).unwrap();
    assert_eq!(source.walk(source.root()).map(Id::number).collect::<Vec<_>>(), [0, 1, 5]);
}

#[test]
fn a_text_that_can_not_be_is_refused_with_its_line_and_changes_nothing() {
    let mut source = table();
    put(&mut source, TABLE, &[], false).unwrap();
    for (text, why) in [
        ("", "no node in it"),
        ("folder \"root\"", "line 1: a line that stands under no other"),
        ("folder n77", "line 1: there is no n77"),
        ("stranger n1", "line 1: there is no kind `stranger`"),
        ("folder n0\n  ...\n  ...", "line 3: a node has one"),
        ("folder n0\n  ...\n  folder \"x\" @a\n  folder \"y\" @a", "line 4: @a is the node on line 3"),
        ("folder n0\n  ...\n  bytes n3\n  bytes n3", "line 4: n3 is on line 3"),
        ("folder n0\n  ...\n  heading {level 300} \"x\"", "line 3: a u8 goes here, and here is `300"),
        ("folder n0\n  ...\n  heading {depth 3} \"x\"", "none is `depth`"),
        ("folder n0\n  ...\n  heading \"x", "ends with one"),
        ("folder n0\n  ...\n  heading \"x\" y", "goes on with `y`"),
        ("folder n0\n  ...\n  bytes <3 bytes>", "no bytes to keep"),
        ("bytes <3 bytes> n3", "no 3 bytes to keep"),
        ("heading n2\n  --about--> n99", "line 2: there is no n99"),
        ("heading n2\n  --about--> @who", "line 2: no line gives a node the name @who"),
        ("heading n2\n  --about--> who", "line 2: a reference points at a node"),
        ("heading n2\n  --row-of x--> n1", "line 2: a i64 goes here"),
        ("heading n2\n  | 1, 2", "its kind has no rows"),
        ("table {columns 3} [id, x, y] n1", "no column `y` left"),
        ("table n1\n  | 1, 2", "line 2: `,` goes before the end of the line"),
        ("table n1\n  | 1, 2, true, 4", "line 2: the row has 3 values"),
        ("folder n0\n  ...\nbytes n3", "line 3: n3 lies in n0, which line 1 says whole"),
        ("bytes n3\n  folder n0", "line 2: "),
        ("source 00000000000000000000000000000009\nbytes n3", "line 1: this is the text of source"),
        ("\tbytes n3", "put in with spaces"),
    ] {
        let said = refused(&source, text);
        assert!(said.contains(why), "{text}\nsays: {said}");
    }
}

#[test]
fn a_text_that_was_shown_in_another_state_is_refused() {
    let mut source = table();
    put(&mut source, TABLE, &[], false).unwrap();
    let text = format!("{}{}", shown(&source, Id::new(2), WHOLE), stamp(&source, Id::new(2)).unwrap());
    let text = text.replace("level 2", "level 3");
    source.set_payload(Id::new(3), b"elsewhere").unwrap();
    put(&mut source.clone(), &text, &[], false).unwrap();
    source.splice(Id::new(2), 1, 3, b"Tea").unwrap();
    assert!(refused(&source, &text).contains("n2 has changed since it was shown"));
    put(&mut source, &text, &[], true).unwrap();
    assert!(shown(&source, Id::new(2), WHOLE).contains("{level 3} \"Café"));
}

#[test]
fn a_long_body_stays_when_the_text_says_how_long_it_is() {
    let mut chance = Chance::new(84);
    let mut source = empty(1);
    let fields = vec![
        Field::new("wide", Type::Number(Number::U32), 0),
        Field::body("cells", Type::List(Box::new(Type::Number(Number::U8)))),
    ];
    let shape = source.kinds.add_shape(Shape::Record(Record { size: 4, align: 4, fields, ..Record::default() })).unwrap();
    let picture = source.kinds.use_kind(Identity::new(LIBRARY, 50), "picture");
    source.kinds.describe(picture, 0, Reads::Shape(shape));
    for length in [100, 3_000_000] {
        let cells = chance.bytes(length);
        let id = source.add_last(source.root(), picture, &[&9u32.to_le_bytes()[..], &cells].concat()).unwrap();
        let text = shown(&source, id, Show::default());
        assert_eq!(text, format!("picture  {{wide 9}} <{length} bytes>   {id}\n"));
        put(&mut source, &text.replace("wide 9", "wide 8"), &[], false).unwrap();
        assert_eq!(source.payload(id).to_vec().unwrap(), [&8u32.to_le_bytes()[..], &cells].concat());
        // All of it comes back too.
        let text = shown(&source, id, WHOLE);
        assert_eq!(put(&mut source, &text, &[], false).unwrap().made.step.changes, []);
    }
    let id = source.add_last(source.root(), BYTES, &chance.bytes(65)).unwrap();
    assert_eq!(shown(&source, id, Show::default()), format!("bytes  <65 bytes>   {id}\n"));
}

#[test]
fn kinds_come_from_another_source_and_two_of_one_name_are_told_apart() {
    let mut source = empty(1);
    let root = source.root();
    let other = table().kinds;
    let text = "folder n0\n  ...\n  heading {level 1} \"Plan\"\n  record {} \"Place\" @place\n  field {holds f32} \"x\"\n    --holds--> @place";
    assert!(refused(&source, text).contains("no kind `heading`"));
    put(&mut source, text, &[&other], false).unwrap();
    let kinds: Vec<&str> = source.children(root).map(|id| source.kinds.kind(source.kind(id).unwrap()).name.as_str()).collect();
    assert_eq!(kinds, ["heading", "record", "field"]);
    assert_eq!(own::kind(&source, Id::new(2)), own::RECORD);

    // Another library has a kind called `folder` too.
    let more = source.kinds.use_kind(Identity::new(own::LIBRARY, 900), "folder");
    source.kinds.describe(more, 0, source.kinds.kind(FOLDER).reads);
    source.add_last(root, more, b"the other").unwrap();
    let text = shown(&source, root, WHOLE);
    assert!(text.contains(&format!("{}/900/folder  \"the other\"", own::LIBRARY)));
    assert_eq!(put(&mut source, &text, &[], false).unwrap().made.step.changes, []);
    assert!(refused(&source, "folder n0").contains("2 kinds are called `folder`"));
}

#[test]
fn a_text_reads_the_parts_it_is_about_and_leaves_the_rest() {
    let mut chance = Chance::new(85);
    let (source, _) = common::made(60_000, &mut chance);
    let bytes = file::write(&source, How::default()).unwrap();
    let (mut file, mut partly) = File::from_bytes(bytes).unwrap();
    let chunks = partly.unread_parts().count();
    let of_text = source.walk(source.root()).filter(|&id| source.kind(id) == Some(FOLDER) && source.children(id).len() == 0);
    let id = of_text.last().unwrap();
    put(&mut partly, &format!("folder \"one word\" {id}"), &[], false).unwrap();
    let left = partly.unread_parts().count();
    assert!(chunks > 5 && left + 1 >= chunks && left > 0, "{left} of {chunks}");
    file.save(&mut partly, How::default()).unwrap();
    assert!(partly.is_partly_read());
    let mut want = source.clone();
    want.set_payload(id, b"one word").unwrap();
    assert_eq!(file.state(), file::state(&want).unwrap());
}

#[test]
fn a_text_by_chance_is_put_or_refused() {
    let mut chance = Chance::new(86);
    let mut source = table();
    put(&mut source, TABLE, &[], false).unwrap();
    let text: Vec<char> = shown(&source, source.root(), WHOLE).chars().collect();
    let letters: Vec<char> = "{}[]\"|,.-> @n019exr<\\é\n ".chars().collect();
    for _ in 0..6000 {
        let mut other = text.clone();
        for _ in 0..1 + chance.up_to(3) {
            let at = chance.up_to(other.len() as u64) as usize;
            match chance.up_to(3) {
                0 => drop(other.remove(at)),
                1 => other.insert(at, chance.one(&letters)),
                _ => other[at] = chance.one(&letters),
            }
        }
        let other: String = other.into_iter().collect();
        let mut into = source.clone();
        if put(&mut into, &other, &[], false).is_err() {
            assert_eq!(file::state(&into).unwrap(), file::state(&source).unwrap());
        }
    }
    let _: Kinds = source.kinds;
}

#[test]
fn a_payload_reads_field_by_field_as_it_prints_with_where_each_lies() {
    let mut source = empty(1);
    let all = vec![
        Field::new("wide", Type::Number(Number::U32), 0),
        Field::new("tall", Type::Number(Number::U16), 4),
        Field::body("cells", Type::List(Box::new(Type::Number(Number::U8)))),
    ];
    let shape = source.kinds.add_shape(Shape::Record(Record { size: 8, align: 4, fields: all, ..Record::default() })).unwrap();
    let picture = source.kinds.use_kind(Identity::new(LIBRARY, 51), "picture");
    source.kinds.describe(picture, 0, Reads::Shape(shape));
    let bytes = [&9u32.to_le_bytes()[..], &3u16.to_le_bytes()[..], &[0, 0], &[7u8; 27][..]].concat();
    let id = source.add_last(source.root(), picture, &bytes).unwrap();
    let read = fields(&source.kinds, Reads::Shape(shape), source.payload(id)).unwrap().unwrap();
    let row = |name: &str, holds: &str, value: &str, at: u64, size: u64| FieldRead {
        name: name.into(),
        holds: holds.into(),
        value: value.into(),
        at,
        size,
    };
    assert_eq!(read, [row("wide", "u32", "9", 0, 4), row("tall", "u16", "3", 4, 2), row("cells", "list of u8", "<27 items>", 8, 27)]);
    // A payload that doesn't fit its record reads by none, as it prints in hex.
    assert_eq!(fields(&source.kinds, Reads::Shape(shape), Payload::Small(&[1, 2])).unwrap(), None);
    assert_eq!(fields(&source.kinds, Reads::Unknown, Payload::Small(&[1, 2])).unwrap(), None);
}

#[test]
fn every_field_lies_inside_its_payload_and_says_what_print_says() {
    let mut chance = Chance::new(85);
    for turn in 0..200 {
        let kinds = shapes(&mut chance);
        for at in 0..kinds.shapes().len() as u32 {
            let reads = Reads::Shape(at);
            let size = kinds.shapes()[at as usize].size() as usize;
            let bytes = chance.bytes(size);
            let Some(read) = fields(&kinds, reads, Payload::Small(&bytes)).unwrap() else { continue };
            let (line, _) = print(&kinds, reads, Payload::Small(&bytes), true).unwrap();
            for one in read {
                assert!(one.at + one.size <= bytes.len() as u64, "turn {turn}: {one:?}");
                assert!(one.size == 0 || line.contains(&one.value), "turn {turn}: {line} lacks {one:?}");
            }
        }
    }
}
