//! The command line: what each verb says, and what it leaves on the disk.

mod common;

use common::{ByHand, Chance, edit, empty};
use std::path::PathBuf;
use supersource::change::{Changes, Over, between};
use supersource::file::{self, File, How};
use supersource::{Id, Source, cli};

/// A folder for one test, gone with it.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Folder {
        let path = std::env::temp_dir().join(format!("supersource-verbs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Folder(path)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }

    fn save(&self, name: &str, source: &Source) -> String {
        let path = self.path(name);
        file::create(&path, source, How::default()).unwrap();
        path
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run(words: &[&str]) -> (u8, String) {
    let words: Vec<String> = words.iter().map(|word| word.to_string()).collect();
    let (mut out, mut err) = (Vec::new(), Vec::new());
    let code = cli::run(&words, &mut out, &mut err);
    (code, String::from_utf8(out).unwrap() + &String::from_utf8(err).unwrap())
}

/// What a call says, which has to be done.
fn done(words: &[&str]) -> String {
    let (code, said) = run(words);
    assert_eq!(code, 0, "{words:?}: {said}");
    said
}

fn refused(words: &[&str], why: &str) {
    let (code, said) = run(words);
    assert!(code == 3 && said.contains(why), "{words:?} ends with {code}: {said}");
}

const DECLARED: &str = r#"library  n0
  ...
  record  {} "Book"   @book
    field  {holds u32} "pages"
      least  0x01000000
    field  {holds text, required true} "title"
  kind  {} "book"
    --holds--> @book
"#;

#[test]
fn a_source_is_made_declared_and_filled_from_the_command_line() {
    let folder = Folder::new("made");
    let path = &folder.path("books.ss");
    done(&["new", path, "--root", "library", "--text", "Ours", "--id", "00000000000000000000000000000007"]);
    refused(&["new", path], "already");
    assert!(done(&["cat", path]).contains("library  \"Ours\"   n0"));
    let text = folder.path("text.txt");
    std::fs::write(&text, DECLARED.replace("library  n0", "library  \"Ours\"   n0")).unwrap();
    let tried = done(&["put", path, &text, "--dry-run"]);
    assert!(tried.contains("nothing is written") && !done(&["cat", path]).contains("Book"));
    done(&["put", path, &text]);
    assert!(done(&["kinds", path, "--declared"]).contains("pages  u32  at 0, least 1"));

    // What it declares is there for its own text at once.
    let book = "library \"Ours\" n0\n  ...\n  book {pages 320} @emma\n    title \"Emma\"";
    assert!(done(&["put", path, "--text", book]).starts_with("@emma is n"));
    refused(&["put", path, "--text", "library n0\n  ...\n  book {pages 0}"], "below the least, 1");
    assert!(done(&["find", path, "title"]).contains("\"Emma\""));
    assert!(done(&["check", path]).contains("nodes, whole"));

    // Another takes its kinds over, and follows them when they change.
    let shelf = &folder.path("shelf.ss");
    done(&["new", shelf, "--root", "shelf"]);
    refused(&["put", shelf, "--text", "shelf n0\n  book {pages 9}"], "no kind `book`");
    done(&["put", shelf, "--text", "shelf n0\n  book {pages 9}\n    title \"Short\"", "--kinds", path]);
    let pages = done(&["find", path, "field", "pages"]);
    let pages = pages.split_whitespace().next().unwrap();
    done(&["put", path, "--text", &format!("field {{holds u16}} \"leaves\" {pages}")]);
    assert!(done(&["declare", shelf, path]).contains("say anew what `book` is"));
    assert!(done(&["cat", shelf]).contains("book  {leaves 9}"));
    assert!(done(&["declare", shelf, path]).contains("nothing changes"));
    assert!(done(&["check", shelf]).contains("missing") == false);
}

#[test]
fn a_verb_called_wrong_says_how_it_is_called() {
    for words in [
        &["what"][..],
        &["cat"],
        &["cat", "a", "--shout"],
        &["node", "a.ss", "x"],
        &["compact", "a.ss", "--level"],
        &["put", "a.ss"],
    ] {
        let (code, said) = run(words);
        assert!(code == 1 && said.contains("supersource"), "{words:?} ends with {code}: {said}");
    }
    assert!(done(&[]).contains("compact") && done(&["help", "put"]).contains("--dry-run"));
    let folder = Folder::new("wrong");
    assert_eq!(run(&["cat", &folder.path("none.ss")]).0, 2);
    let text = folder.path("text.ss");
    std::fs::write(&text, "no source at all").unwrap();
    let (code, said) = run(&["stat", &text]);
    assert!(code == 2 && said.contains("not a source"));
    let path = folder.save("small.ss", &empty(1));
    refused(&["cat", &path, "n9"], "there is no n9");
}

/// A source and two that came from it.
fn three(folder: &Folder) -> [(String, Source); 3] {
    let mut chance = Chance::new(91);
    let mut common = empty(1);
    let mut by_hand = ByHand::of(&common);
    edit(&mut common, &mut by_hand, &mut chance, 300);
    let mut later = |name: &str| {
        let mut source = common.clone();
        edit(&mut source, &mut by_hand.clone(), &mut chance, 15);
        (folder.save(name, &source), source)
    };
    let (ours, theirs) = (later("ours.ss"), later("theirs.ss"));
    [(folder.save("common.ss", &common), common), ours, theirs]
}

#[test]
fn states_are_compared_merged_and_grafted_into_new_files() {
    let folder = Folder::new("states");
    let [(common, mut first), (ours, mine), (theirs, other)] = three(&folder);
    let step = between(&mut first, &mine).unwrap();
    assert_eq!(done(&["diff", &common, &ours]).lines().count(), step.changes.len() + 1);
    let out = folder.path("merged.ss");
    let merged = supersource::change::merge(&first, &mine, &other).unwrap();
    let code = run(&["merge", &common, &ours, &theirs, &out]).0;
    assert!(code == 0 || code == 3);
    assert_eq!(File::open(&out).unwrap().0.state(), file::state(&merged.source).unwrap());
    assert!(done(&["diff", &ours, &ours]).contains("0 changes"));

    let (mut into, mut grafted) = (mine.clone(), 0);
    for id in other.walk(other.root()).skip(1).take(40) {
        let (code, said) = run(&["graft", &ours, &theirs, &out, &id.to_string()]);
        match supersource::change::graft(&mut into, &other, &[id]) {
            Ok(_) => {
                assert_eq!(code, 0, "{said}");
                assert_eq!(File::open(&out).unwrap().0.state(), file::state(&into).unwrap());
                (into, grafted) = (mine.clone(), grafted + 1);
            }
            Err(why) => assert!(code == 3 && said.contains(&why[0]), "{said}"),
        }
    }
    assert!(grafted > 3);
}

#[test]
fn reading_verbs_change_nothing_and_agree_with_the_library() {
    let folder = Folder::new("read");
    let [_, (path, source), _] = three(&folder);
    let before = std::fs::read(&path).unwrap();
    let state = file::state(&source).unwrap().to_string();
    assert_eq!(done(&["hash", &path]).trim(), state);
    let root = source.root();
    assert!(done(&["hash", &path, "n0", "--children"]).lines().count() == 1 + source.children(root).len());
    assert_eq!(done(&["list", &path]).lines().count(), source.len());
    assert!(done(&["stat", &path]).contains(&state));
    assert!(done(&["kinds", &path]).contains("z  f32  at 8"));
    for id in source.walk(root).take(30) {
        let said = done(&["node", &path, &id.to_string()]);
        let points = supersource::source::Incoming::of(&source).at(&source, id).count();
        assert!(said.contains(&format!("{id}\n")) && (points != 2 || said.contains("2 references point at")), "{said}");
    }
    done(&["refs", &path, "n0"]);
    run(&["check", &path]);
    assert!(std::fs::read(&path).unwrap() == before);

    // A folder is searched with what is under it, and what is no source is told of.
    std::fs::create_dir_all(folder.0.join("inner")).unwrap();
    std::fs::write(folder.0.join("inner").join("broken.ss"), "broken").unwrap();
    let said = done(&["find", &folder.0.to_string_lossy(), "folder"]);
    assert!(said.contains("in 3 of 3 sources") && said.contains("not read"), "{said}");
}

#[test]
fn a_file_of_changes_a_build_and_a_compact_file_are_told_of() {
    let folder = Folder::new("others");
    let mut source = empty(1);
    let root = source.root();
    let over = Over::of(&source).unwrap();
    let path = folder.path("work.ssch");
    let mut changes = Changes::create(&path, &source, over).unwrap();
    let mut after = source.clone();
    after.set_payload(root, b"another word").unwrap();
    let step = between(&mut source, &after).unwrap();
    changes.append(&step, &source).unwrap();
    let said = done(&["changes", &path]);
    assert!(said.contains("0  1 change") && said.contains("another word"), "{said}");

    let path = folder.save("edited.ss", &after);
    done(&["put", &path, "--text", "folder \"one\" n0"]);
    done(&["put", &path, "--text", "folder \"two\" n0"]);
    let state = done(&["hash", &path]);
    let built = folder.path("built.ss");
    done(&["build", &path, &built]);
    assert!(done(&["deps", &built]).contains("in the state it is pinned to, and 0 nodes of it stand here"));
    done(&["compact", &path, "--level", "9"]);
    assert_eq!(done(&["hash", &path]), state);
    assert!(done(&["stat", &path]).contains(" 0 of them left behind"));
    done(&["put", &path, "--text", "folder \"three\" n0"]);
    assert!(done(&["deps", &built]).contains("in another state than it is pinned to"));
    let _ = Id::NONE;
}
