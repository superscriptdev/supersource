//! The files in `tests/files`, which a reader in any language can be tried on. `FORMAT.md`, "Test files", says what is beside each.
//!
//! `SUPERSOURCE_MAKE_FILES=1 cargo test --test files` writes them again, which a change of the format alone asks for.

mod common;

use common::{BYTES, Chance, FOLDER, PLACE, TAG, empty};
use std::path::PathBuf;
use supersource::change::{Journal, Over, Step, between};
use supersource::external::{There, stand_for};
use supersource::file::{self, Described, File, Foreign, How, Keep};
use supersource::kinds::Reads;
use supersource::text::{self, Show};
use supersource::{Hash, Id, Kinds, Relation, Source, SourceId, list};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests").join("files")
}

const PLAIN: How = How { described: Described::Shapes, compression: 0 };
const SMALL: How = How { described: Described::Everything, compression: 9 };

fn listed(source: &Source, state: Hash) -> String {
    let mut text = format!("state {state}\n");
    list::list(source, &mut |line| text += &format!("{line}\n"));
    text
}

/// A source with a node of each sort: text, a record, bytes, references of every sort, and an id that is gone.
fn small() -> Source {
    let mut source = empty(1);
    let root = source.root();
    let room = source.add_last(root, FOLDER, "a room, été".as_bytes()).unwrap();
    let place = [1.5f32, -2.0, 1e-7].map(f32::to_le_bytes).concat();
    let chair = source.add_last(room, PLACE, &place).unwrap();
    let gone = source.add_last(root, TAG, &[]).unwrap();
    let last = source.add_last(root, BYTES, &[0, 255, 16]).unwrap();
    source.connect(last, 0, Relation(0), chair, &[7, 0]).unwrap();
    source.connect(last, 1, Relation(1), gone, &[]).unwrap();
    source.connect(last, 2, Relation(0), Id::NONE, b"a table").unwrap();
    source.delete(gone).unwrap();
    source.add(root, 0, TAG, &[]).unwrap();
    source
}

/// Records of every sort, declared as nodes, with nodes that have them.
fn records() -> Source {
    let mut source = Source::new(SourceId(*b"records in files"));
    let root = source.kinds.use_kind(supersource::kinds::Identity::new(source.id, 0), "library");
    source.add_root(root, &[]).unwrap();
    let declared = r#"library  0x   n0
  enum  {} "Ink"   @ink
    case  {value 0} "none"
    case  {value 5} "mixed"
      field  {holds u8, count 4, normalised true} "channels"
  record  {} "Point"   @point
    field  {holds f32} "x"
      unit  "metres"
    field  {holds f32} "y"
      default  0x0000a040
      note  "Up from the floor."
  record  {} "Mark"   @mark
    field  {holds bool} "shown"
    field  {holds record} "at"
      --holds--> @point
    field  {holds record} "ink"
      --holds--> @ink
    field  {holds raw, raw 3} "code"
    field  {holds u16, count 2} "size"
    field  {holds text} "title"
    field  {holds text, lists 1} "tags"
    field  {holds text, body true} "words"
  record  {partial true} "Change of a point"   @change
    --holds--> @point
  record  {} "Grid"   @grid
    field  {holds u32} "rows"   @rows
    field  {holds u32} "columns"   @columns
    field  {holds u16, lists 1, body true} "cells"
      --side--> @rows
      --side--> @columns
  record  {} "Path"   @path
    field  {holds record, lists 1, body true} "points"
      --holds--> @point
  kind  {ordered true} "mark"
    --holds--> @mark
  kind  {single true} "moved"
    --holds--> @change
  kind  {editor_only true} "grid"
    --holds--> @grid
  kind  {} "path"
    --holds--> @path
  relation  "near"
    --holds--> @point
"#;
    text::put(&mut source, declared, &[], false).unwrap_or_else(|why| panic!("{why}"));
    let kinds = supersource::records::declare(&source, &[]).unwrap_or_else(|why| panic!("{why:?}")).kinds;
    let used = r#"library  n0
  ...
  mark  {shown true, at {x 1.25}, ink mixed {channels 0xff800040}, code 0x010203, size (3 4)} "two\nlines"   @mark
    title  "A mark"
    tags  "one"
    tags  "two"
    moved  {y 2}
  grid  {rows 2, columns 3}
    | 1 2 3
    | 4 5 65535
  path  [x, y]
    | 0, 0
    | 1, -1
    --near {x 4, y 4}--> @mark
"#;
    text::put(&mut source, used, &[&kinds], false).unwrap_or_else(|why| panic!("{why}"));
    let there = There { source: SourceId([9; 16]), state: Hash::of(b"then"), locator: "other.ss".into(), node: Id::new(12) };
    let root = source.root();
    stand_for(&mut source, root, &there).unwrap();
    source
}

/// More than one block of nodes takes, with a folder whose children lie in blocks of their own.
fn many() -> Source {
    let mut chance = Chance::new(2027);
    let mut source = empty(3);
    let words = ["chair", "table", "lamp", "window", "door", "room", "garden", "stairs"];
    let mut folders = vec![source.root()];
    for turn in 0..2400 {
        // Half of them lie in one folder, and the rest wherever there is one.
        let parent = if turn % 2 == 0 { folders[folders.len().min(2) - 1] } else { chance.one(&folders) };
        let said: Vec<&str> = (0..4 + chance.up_to(16)).map(|_| chance.one(&words)).collect();
        let id = source.add_last(parent, FOLDER, said.join(" ").as_bytes()).unwrap();
        if turn % 9 == 0 {
            folders.push(id);
        }
        if turn % 5 == 0 {
            source.connect(id, 0, Relation(1), chance.one(&folders), &[]).unwrap();
        }
        if turn % 50 == 49 && turn % 9 != 0 {
            source.delete(id).unwrap();
        }
    }
    source
}

/// A payload over two chunks, in two nodes, and one that is as long as a payload in a block may be.
fn large() -> Source {
    let mut source = empty(4);
    let root = source.root();
    let long: Vec<u8> = (0..1_500_000u32).map(|at| (at / 1000) as u8).collect();
    source.add_last(root, BYTES, &long).unwrap();
    source.add_last(root, BYTES, &long).unwrap();
    source.add_last(root, BYTES, &long[..65536]).unwrap();
    source.add_last(root, BYTES, &long[..65537]).unwrap();
    source
}

/// A file that was saved twice after it was written, with a file of another program that has the state before the last.
fn saved() -> (Vec<u8>, Source) {
    let (mut file, mut source) = File::from_bytes(file::write(&small(), PLAIN).unwrap()).unwrap();
    source.read_all();
    source.set_payload(Id::new(1), b"a hall").unwrap();
    file.save(&mut source, PLAIN).unwrap();
    let picture = Foreign { bytes: Hash::of(b"the picture's bytes"), locator: "hall.png".into(), by: "a painter 2.1".into() };
    file.foreign.push((file.state(), picture));
    source.delete(Id::new(2)).unwrap();
    file.save(&mut source, PLAIN).unwrap();
    (file.bytes().unwrap().to_vec(), source)
}

fn whole(bytes: &[u8]) -> Source {
    let (_, mut source) = File::from_bytes(bytes.to_vec()).unwrap();
    assert!(source.read_all().is_empty());
    source
}

/// Every file with what stands beside it.
fn make() -> Vec<(&'static str, Vec<u8>, String)> {
    let mut all = Vec::new();
    let mut add = |name, bytes: Vec<u8>, source: &Source| {
        all.push((name, bytes, listed(source, file::state(source).unwrap())));
    };
    let nothing = Source::new(SourceId([2; 16]));
    add("nothing.ss", file::write(&nothing, PLAIN).unwrap(), &nothing);
    add("small.ss", file::write(&small(), PLAIN).unwrap(), &small());
    let sealed = How { described: Described::Sealed, compression: 6 };
    add("sealed.ss", file::write(&small(), sealed).unwrap(), &small());
    add("records.ss", file::write(&records(), SMALL).unwrap(), &records());
    add("many.ss", file::write(&many(), SMALL).unwrap(), &many());
    add("large.ss", file::write(&large(), SMALL).unwrap(), &large());
    let (bytes, source) = saved();
    add("saved.ss", bytes.clone(), &source);

    // The newest head is damaged, so the state is the one before it.
    let mut torn = bytes.clone();
    let last = torn.len() - 1;
    torn[last] ^= 1;
    add("torn.ss", torn.clone(), &whole(&torn));

    // A copy that has the whole index and one chunk in two.
    let (file, source) = File::from_bytes(file::write(&many(), SMALL).unwrap()).unwrap();
    let first: Vec<Id> = file.chunks().iter().map(|chunk| chunk.tops[0].id).collect();
    let keep = |chunk: &file::Chunk| {
        let at = first.iter().position(|&id| id == chunk.tops[0].id).unwrap();
        if at.is_multiple_of(2) { Keep::Whole } else { Keep::Index }
    };
    let some = file.copy_bytes(SMALL, &keep).unwrap();
    let mut partly = source;
    for chunk in (0..file.chunks().len()).step_by(2) {
        partly.read_chunk(chunk).unwrap();
    }
    all.push(("some.ss", some, listed_here(&partly, file.state())));

    // One block of nodes is damaged, and the index says what was in it.
    let mut chunk = file::write(&many(), SMALL).unwrap();
    let (file, _) = File::from_bytes(chunk.clone()).unwrap();
    chunk[file.chunks()[3].place.offset as usize + 20] ^= 1;
    let mut without = File::from_bytes(chunk.clone()).unwrap().1;
    assert_eq!(without.read_all().len(), 1);
    all.push(("chunk.ss", chunk, listed_here(&without, file.state())));

    let refused = |bytes| (bytes, "refused\n".to_string());
    let plain = file::write(&small(), PLAIN).unwrap();
    let (mut later, mut none, mut damaged) = (plain.clone(), plain.clone(), plain.clone());
    later[8] = 2;
    none[0] = b'S';
    let end = damaged.len() - 1;
    damaged[end] ^= 1;
    for (name, (bytes, text)) in [
        ("version-2.ss", refused(later)),
        ("other-magic.ss", refused(none)),
        ("damaged.ss", refused(damaged)),
        ("cut.ss", refused(plain[..plain.len() - 40].to_vec())),
    ] {
        all.push((name, bytes, text));
    }
    all
}

/// The lines of the nodes a partly read source has.
fn listed_here(source: &Source, state: Hash) -> String {
    let all = listed(source, state);
    let is_here = |line: &str| {
        let id = line.split(' ').next().and_then(text::id);
        id.is_none_or(|id| source.held(id) == supersource::source::Held::Here)
    };
    all.lines().filter(|line| is_here(line)).map(|line| format!("{line}\n")).collect()
}

/// What a file reads as, in the words of the text beside it.
fn reads_as(bytes: &[u8]) -> String {
    let Ok((file, mut source)) = File::from_bytes(bytes.to_vec()) else { return "refused\n".into() };
    let lost = source.read_all();
    if lost.is_empty() {
        assert_eq!(file::state(&source).unwrap(), file.state());
        return listed(&source, file.state());
    }
    listed_here(&source, file.state())
}

#[test]
fn every_test_file_reads_as_the_text_beside_it() {
    let folder = folder();
    if std::env::var_os("SUPERSOURCE_MAKE_FILES").is_some() {
        std::fs::create_dir_all(&folder).unwrap();
        for (name, bytes, text) in make() {
            std::fs::write(folder.join(name), bytes).unwrap();
            std::fs::write(folder.join(name).with_extension("txt"), text).unwrap();
        }
        let (bytes, text) = changes();
        std::fs::write(folder.join("work.ssj"), bytes).unwrap();
        std::fs::write(folder.join("work.txt"), text).unwrap();
    }
    let mut met = 0;
    for entry in std::fs::read_dir(&folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|end| end != "ss") {
            continue;
        }
        let want = std::fs::read_to_string(path.with_extension("txt")).unwrap();
        let found = reads_as(&std::fs::read(&path).unwrap());
        for (at, (found, want)) in found.lines().zip(want.lines()).enumerate() {
            assert_eq!(found, want, "{}, line {}", path.display(), at + 1);
        }
        assert_eq!(found.lines().count(), want.lines().count(), "{}", path.display());
        met += 1;
    }
    assert_eq!(met, 14);
    // What is made now reads as those do, also where a block is compressed in other bytes.
    for (name, bytes, text) in make() {
        assert!(reads_as(&bytes) == text, "{name}");
    }
}

/// Three steps on `small.ss`, and what each makes of it.
fn changes() -> (Vec<u8>, String) {
    let path = std::env::temp_dir().join(format!("supersource-work-{}.ssj", std::process::id()));
    let mut source = small();
    let mut file = Journal::create(&path, &source, Over::of(&source).unwrap()).unwrap();
    let mut text = format!("state {}\n", file::state(&source).unwrap());
    let mut step = |source: &mut Source, edit: &dyn Fn(&mut Source)| {
        let mut after = source.clone();
        edit(&mut after);
        let step: Step = between(source, &after).unwrap();
        file.append(&step, source).unwrap();
        step.apply(source).unwrap();
        text += &format!("state {}\n", file::state(source).unwrap());
    };
    step(&mut source, &|source| source.set_payload(Id::new(1), "a room, une salle".as_bytes()).unwrap());
    step(&mut source, &|source| {
        let new = source.add_last(Id::new(1), FOLDER, b"new").unwrap();
        source.connect(new, 0, Relation(1), Id::new(2), &[]).unwrap();
        source.move_to(Id::new(4), new, 0).unwrap();
        source.delete(Id::new(5)).unwrap();
    });
    step(&mut source, &|source| {
        let reads = source.kinds.kind(TAG).reads;
        source.kinds.describe(TAG, 0, reads);
        source.kinds.rename(TAG, "name");
        let root = source.root();
        source.add_last(root, TAG, &[]).unwrap();
        source.retype(Id::new(2), BYTES).unwrap();
    });
    drop(file);
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    (bytes, text)
}

#[test]
fn the_file_of_changes_makes_each_state_it_says() {
    let folder = folder();
    let want = std::fs::read_to_string(folder.join("work.txt")).unwrap();
    let mut source = whole(&std::fs::read(folder.join("small.ss")).unwrap());
    let mut states = vec![file::state(&source).unwrap()];
    let file = Journal::open(folder.join("work.ssj")).unwrap();
    for step in file.steps(&mut source.kinds).unwrap() {
        step.apply(&mut source).unwrap();
        states.push(file::state(&source).unwrap());
    }
    let found: String = states.iter().map(|state| format!("state {state}\n")).collect();
    assert_eq!(found, want.replace("\r\n", "\n"));
}

#[test]
fn the_records_in_a_file_say_what_they_hold() {
    let source = records();
    let mut shown = String::new();
    text::cat(&source, source.root(), Show::default(), &mut |line| shown += &format!("{line}\n")).unwrap();
    assert!(
        shown.contains("{shown true, at {x 1.25}, ink mixed {channels 0xff800040}, code 0x010203, size (3 4)} \"two\\nlines\""),
        "{shown}"
    );
    assert!(shown.contains("| 4 5 65535") && shown.contains("moved  {y 2}") && shown.contains("--near {x 4, y 4}-->"));
    assert!(supersource::check::check(&source).iter().all(|one| one.node == source.root()));
    let read: &Kinds = &whole(&file::write(&source, SMALL).unwrap()).kinds;
    let mark = |kinds: &Kinds| kinds.kinds().iter().find(|about| about.name == "mark").map(|about| kinds.layout(about)).unwrap();
    assert_eq!(mark(read), mark(&source.kinds));
    assert_ne!(mark(read), read.layout_of(Reads::Unknown));
}
