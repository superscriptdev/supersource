//! The verbs that read.

use super::{Call, Done, Stop, count, no, node as named, say};
use crate::bytes::sha256::Sha256;
use crate::change::{Journal, between};
use crate::check::{What, check as look_over};
use crate::file::{self, File};
use crate::source::{Held, Incoming, Lost, Payload};
use crate::text::{Show, cat as print_tree, print, stamp};
use crate::{Id, Source, hex, list as lines, records, tree};
use std::path::{Path, PathBuf};

/// A source with all its chunks read.
pub fn whole(path: &str) -> Result<Source, Stop> {
    Ok(File::read(path)?.1)
}

fn there(source: &mut Source, id: Id) -> Result<(), Stop> {
    if source.read_node(id)? { Ok(()) } else { no(format!("there is no {id}")) }
}

pub fn cat(call: &mut Call) -> Done {
    let depth = call.value("--depth").map(str::parse).transpose().map_err(|_| Stop::Use("a depth is a number of levels".into()))?;
    let show = Show { whole: call.has("--whole"), depth };
    let (_, mut source) = File::open(call.words[0])?;
    let mut tops: Vec<Id> = call.words[1..].iter().map(|word| named(word)).collect::<Result<_, _>>()?;
    if tops.is_empty() && source.root().is_some() {
        tops.push(source.root());
    }
    for &top in &tops {
        there(&mut source, top)?;
        if top == source.root() && depth.is_none() {
            // All of it is read side by side, and one chunk after another is for a part of it.
            source.read_all().into_iter().next().map_or(Ok(()), |(_, lost)| Err(lost))?;
        }
        source.read_tree(top, depth)?;
    }
    call.say(format!("source {}", source.id));
    for &top in &tops {
        call.say("");
        print_tree(&source, top, show, &mut |line| call.say(line))?;
    }
    let stamps: Vec<String> = tops.iter().filter_map(|&top| stamp(&source, top)).collect();
    if !stamps.is_empty() {
        call.say("");
        stamps.iter().for_each(|stamp| call.say(stamp));
    }
    Ok(())
}

pub fn node(call: &mut Call) -> Done {
    let id = named(call.words[1])?;
    let mut source = whole(call.words[0])?;
    there(&mut source, id)?;
    let mut above = Vec::new();
    let mut at = source.parent(id);
    while at.is_some() {
        above.push(at);
        at = source.parent(at);
    }
    above.iter().rev().for_each(|&id| call.say(format!("in    {}", say::node(&source, id))));
    call.say("");
    print_tree(&source, id, Show { whole: false, depth: Some(0) }, &mut |line| call.say(line))?;
    let children: Vec<Id> = source.children(id).collect();
    if !children.is_empty() {
        call.say(format!("\n{} in it, {} under it", count(children.len(), "node"), source.walk(id).count() - 1));
        children.iter().take(20).for_each(|&id| call.say(format!("  {}", say::node(&source, id))));
        if children.len() > 20 {
            call.say(format!("  and {} more", children.len() - 20));
        }
    }
    pointing(call, &source, id, 20);
    Ok(())
}

pub fn refs(call: &mut Call) -> Done {
    let source = whole(call.words[0])?;
    // What points at a node that is gone is asked for too.
    pointing(call, &source, named(call.words[1])?, usize::MAX);
    Ok(())
}

fn pointing(call: &mut Call, source: &Source, id: Id, most: usize) {
    let all: Vec<(Id, usize)> = Incoming::of(source).at(source, id).collect();
    call.say(format!(
        "\n{} at {id}",
        if all.len() == 1 { "one reference points".into() } else { format!("{} references point", all.len()) }
    ));
    for &(from, place) in all.iter().take(most) {
        let by = source.references(from).nth(place).map(|one| source.kinds.relation(one.relation).name.as_str());
        let around = say::around(source, from);
        let around = if around.is_empty() { around } else { format!("  in {around}") };
        call.say(format!("  {}  by {}{around}", say::node(source, from), by.unwrap_or_default()));
    }
    if all.len() > most {
        call.say(format!("  and {} more", all.len() - most));
    }
}

pub fn kinds(call: &mut Call) -> Done {
    let source = whole(call.words[0])?;
    if call.has("--declared") {
        let declared = declared(&source)?;
        let all = declared
            .kinds
            .kinds()
            .iter()
            .map(|about| (about, ""))
            .chain(declared.kinds.relations().iter().map(|about| (about, "a relation")));
        all.for_each(|(about, word)| say::about(&declared.kinds, about, word).iter().for_each(|line| call.say(line)));
        return Ok(());
    }
    let (kinds, relations) = source.used();
    let mut all: Vec<_> = kinds.map(|kind| (kind, source.of_kind(kind).count())).collect();
    all.sort_by_key(|&(_, many)| std::cmp::Reverse(many));
    for (kind, many) in all {
        say::about(&source.kinds, source.kinds.kind(kind), &count(many, "node")).iter().for_each(|line| call.say(line));
    }
    for relation in relations {
        say::about(&source.kinds, source.kinds.relation(relation), "a relation").iter().for_each(|line| call.say(line));
    }
    Ok(())
}

/// What a source declares, or everything that is wrong with it.
pub fn declared(source: &Source) -> Result<records::Declared, Stop> {
    records::declare(source, &[]).map_err(|faults| {
        let each: Vec<String> = faults.iter().map(|fault| format!("{}: {}", say::node(source, fault.node), fault.why)).collect();
        Stop::No(format!("what it declares can't be:\n  {}", each.join("\n  ")))
    })
}

pub fn check(call: &mut Call) -> Done {
    let (file, mut source) = File::open(call.words[0])?;
    // A copy may hold some of the chunks, and that is no damage.
    let (missing, damage): (Vec<_>, Vec<_>) = source.read_all().into_iter().partition(|(_, lost)| *lost == Lost::NotHeld);
    let mut damage: Vec<String> = damage.into_iter().map(|(chunk, lost)| format!("chunk {chunk}: {lost}")).collect();
    if file.fell_back {
        damage.push("the newest save was cut short, and this is the one before it".into());
    }
    if damage.is_empty() && missing.is_empty() && file::state(&source)? != file.state() {
        damage.push("its blocks are not cut where its nodes say".into());
    }
    damage.iter().for_each(|why| call.say(why));
    if !missing.is_empty() {
        call.say(format!(
            "{} of its {} are not in this copy, and are left out here",
            missing.len(),
            count(file.chunks().len(), "chunk")
        ));
    }
    let found = look_over(&source);
    let most = if call.has("--all") { usize::MAX } else { 10 };
    for what in What::ALL {
        let some: Vec<_> = found.iter().filter(|one| one.what == what).collect();
        if some.is_empty() {
            continue;
        }
        call.say(format!("{}  {}", what.word(), some.len()));
        for one in some.iter().take(most) {
            let place = one.reference.map_or(String::new(), |at| format!("#{at}"));
            call.say(format!("  {}{place}  {}", one.node, one.why));
        }
        if some.len() > most {
            call.say(format!("  and {} more, which `--all` shows", some.len() - most));
        }
    }
    let is_wrong = |what: What| matches!(what, What::Payload | What::Data | What::Twice | What::Lost);
    let wrong = found.iter().filter(|one| is_wrong(one.what)).count();
    let verdict = match (damage.is_empty(), wrong) {
        (true, 0) if !missing.is_empty() => "and nothing wrong in what is here".to_string(),
        (true, 0) => "whole".to_string(),
        (true, wrong) => {
            format!("whole, and {} not as {} kind says", count(wrong, "node"), if wrong == 1 { "its" } else { "their" })
        }
        (false, _) => "damaged".into(),
    };
    call.say(format!("{}, {verdict}", count(source.len(), "node")));
    if damage.is_empty() && wrong == 0 { Ok(()) } else { no("") }
}

pub fn stat(call: &mut Call) -> Done {
    let path = call.words[0];
    let (file, mut source) = File::open(path)?;
    source.read_all().into_iter().next().map_or(Ok(()), |(_, lost)| Err(lost))?;
    let (many, longest) = (file.chunks().len(), file.chunks().iter().map(|chunk| chunk.place.length).max().unwrap_or(0));
    let chunks: usize = file.chunks().iter().map(|chunk| chunk.payload_chunks.len()).sum();
    let payloads: u64 = source.ids().map(|id| source.payload(id).len()).sum();
    let mut lined = Sha256::new();
    lines::list(&source, &mut |line| {
        lined.add(line.as_bytes());
        lined.add(b"\n");
    });
    for (word, said) in [
        ("source", source.id.to_string()),
        ("state", file.state().to_string()),
        ("listing", hex(&lined.done())),
        ("nodes", format!("{}, and n{} is the next", source.len(), source.next_id())),
        ("payloads", format!("{payloads} bytes")),
        ("kinds", format!("{}, and {}", source.kinds.kinds().len(), count(source.kinds.relations().len(), "relation"))),
        ("chunks", format!("{many}, the longest {longest} bytes, and {} of large payloads", count(chunks, "chunk"))),
        ("file", format!("{} bytes, {} of them left behind by saves", std::fs::metadata(path)?.len(), file.dead()?)),
        ("memory", format!("{:.1} MB", source.memory() as f64 / 1048576.0)),
    ] {
        call.say(format!("{word:<9} {said}"));
    }
    Ok(())
}

pub fn hash(call: &mut Call) -> Done {
    if call.words.len() == 1 && !call.has("--children") {
        let (file, _) = File::open(call.words[0])?;
        call.say(file.state().to_string());
        return Ok(());
    }
    let (_, mut source) = File::open(call.words[0])?;
    let top = call.words.get(1).map_or(Ok(source.root()), |word| named(word))?;
    there(&mut source, top)?;
    source.read_tree(top, None)?;
    call.say(tree::hash(&source, top)?.to_string());
    if call.has("--children") {
        for child in source.children(top).collect::<Vec<_>>() {
            call.say(format!("{}  {}", tree::hash(&source, child)?, say::node(&source, child)));
        }
    }
    Ok(())
}

pub fn list(call: &mut Call) -> Done {
    let source = whole(call.words[0])?;
    lines::list(&source, &mut |line| call.say(line));
    Ok(())
}

pub fn diff(call: &mut Call) -> Done {
    let (mut before, after) = (whole(call.words[0])?, whole(call.words[1])?);
    let step = between(&mut before, &after)?;
    step.changes.iter().for_each(|change| call.say(say::change(&before.kinds, change)));
    call.say(count(step.changes.len(), "change"));
    Ok(())
}

pub fn journal(call: &mut Call) -> Done {
    let journal = Journal::open(call.words[0])?;
    let mut kinds = crate::Kinds::default();
    let steps = journal.steps(&mut kinds)?;
    call.say(format!("source {}", journal.over.source));
    call.say(format!("over   {}", journal.over.state));
    if let Some(from) = &journal.over.from {
        call.say(format!("from   {}, read by {}", from.locator, from.by));
    }
    for (at, step) in steps.iter().enumerate() {
        call.say(format!("\n{at}  {}", count(step.changes.len(), "change")));
        if let Some(note) = &step.note {
            let reads = kinds.kind(note.kind).reads;
            let (line, _) = print(&kinds, reads, note.payload.payload(), false)?;
            call.say(format!("   {} {line}", say::kind(&kinds, note.kind)));
        }
        step.changes.iter().for_each(|change| call.say(format!("   {}", say::change(&kinds, change))));
    }
    if journal.torn > 0 {
        call.say(format!("\n{} at the end are no whole step", count(journal.torn as usize, "byte")));
    }
    Ok(())
}

pub fn deps(call: &mut Call) -> Done {
    let path = call.words[0];
    let source = whole(path)?;
    let mut given = Vec::new();
    for path in &call.words[1..] {
        given.push(File::open(path)?);
    }
    let stands = crate::external::all(&source);
    let mut missing = 0;
    let all = crate::external::dependencies(&source);
    for (id, on) in &all {
        let used: Vec<_> =
            stands.iter().filter(|(stand, _)| crate::own::targets(&source, *stand, crate::own::OF).next() == Some(*id)).collect();
        call.say(format!("{id}  {}  source {}", if on.locator.is_empty() { "nowhere said" } else { &on.locator }, on.source));
        // Where it is said to be is tried last, since the ones given are meant.
        let beside = Path::new(path).parent().unwrap_or(Path::new("")).join(&on.locator);
        let found = given.iter().find(|(_, there)| there.id == on.source);
        let opened = if found.is_none() { File::open(&beside).ok() } else { None };
        let Some((file, there)) = found.or(opened.as_ref()).filter(|(_, there)| there.id == on.source) else {
            call.say(format!("    not found, and {} of it stand here", count(used.len(), "node")));
            missing += used.len().max(1);
            continue;
        };
        let state = match on.state {
            state if state == file.state() => "in the state it is pinned to",
            state if state == crate::Hash::default() => "pinned to no state",
            _ => "in another state than it is pinned to",
        };
        let gone: Vec<_> = used.iter().filter(|(_, one)| there.held(one.node) == Held::Gone).collect();
        call.say(format!("    {state}, and {} of it stand here", count(used.len(), "node")));
        gone.iter().for_each(|(stand, one)| call.say(format!("    {stand} stands for {}, which is gone there", one.node)));
        missing += gone.len();
    }
    call.say(format!("{}, {missing} not there", count(all.len(), "other source")));
    Ok(())
}

pub fn find(call: &mut Call) -> Done {
    let at: Vec<String> = [call.words[0].to_string()].into_iter().chain(call.values("--in")).collect();
    let (kind, words) = (call.words[1].to_string(), call.words.get(2).map(|words| words.to_lowercase()));
    let mut paths = Vec::new();
    for path in &at {
        sources(Path::new(path), &mut paths)?;
    }
    let is_many = at.len() > 1 || Path::new(&at[0]).is_dir();
    let (mut found, mut held, mut unread) = (0, 0, Vec::new());
    for path in &paths {
        let shown = path.to_string_lossy().replace('\\', "/");
        let source = match whole(&path.to_string_lossy()) {
            Ok(source) => source,
            Err(Stop::File(why)) if is_many => {
                unread.push(format!("{shown}: {why}"));
                continue;
            }
            Err(why) => return Err(why),
        };
        let lines = find_in(&source, &kind, words.as_deref());
        if lines.is_empty() {
            continue;
        }
        (found, held) = (found + lines.len(), held + 1);
        if is_many {
            call.say(format!("{}{shown}", if held > 1 { "\n" } else { "" }));
        }
        lines.iter().for_each(|line| call.say(format!("{}{line}", if is_many { "  " } else { "" })));
    }
    let of = if is_many { format!(" in {held} of {}", count(paths.len() - unread.len(), "source")) } else { String::new() };
    call.say(format!("{}{}{of}", if found > 0 { "\n" } else { "" }, count(found, "node")));
    unread.iter().for_each(|why| call.say(format!("not read  {why}")));
    Ok(())
}

/// Every source among files and folders. What a build or a package manager made holds none of a person's.
fn sources(path: &Path, into: &mut Vec<PathBuf>) -> Done {
    if !path.is_dir() {
        if !path.exists() {
            return Err(Stop::File(format!("there is no {}", path.display())));
        }
        into.push(path.to_path_buf());
        return Ok(());
    }
    let mut inside: Vec<PathBuf> = std::fs::read_dir(path)?.map(|entry| Ok(entry?.path())).collect::<std::io::Result<_>>()?;
    inside.sort();
    for path in inside {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if path.is_dir() {
            if !name.starts_with('.') && !["bin", "obj", "target", "node_modules"].contains(&name.as_str()) {
                sources(&path, into)?;
            }
        } else if path.extension().is_some_and(|end| end == "ss") {
            into.push(path);
        }
    }
    Ok(())
}

fn find_in(source: &Source, kind: &str, words: Option<&str>) -> Vec<String> {
    let mut lines = Vec::new();
    for id in source.walk(source.root()) {
        let of = source.kind(id).unwrap();
        let name = &source.kinds.kind(of).name;
        if kind != "any" && name != kind {
            continue;
        }
        let shown = match text_of(source, id) {
            Some(text) => match matching(&text, words) {
                Some(line) => format!("\"{line}\""),
                None => continue,
            },
            None => {
                let Ok((line, rows)) = print(&source.kinds, source.kinds.kind(of).reads, source.payload(id), words.is_some())
                else {
                    continue;
                };
                let all = [line.as_str()].into_iter().chain(rows.iter().map(String::as_str));
                let mut with = all.filter(|line| words.is_none_or(|words| line.to_lowercase().contains(words)));
                match with.next() {
                    Some(line) => say::shorter(line, 200),
                    None => continue,
                }
            }
        };
        let around = say::around(source, id);
        let toward = source
            .references(id)
            .find(|one| one.target.is_some())
            .and_then(|one| Some(format!("  {} {}", source.kinds.relation(one.relation).name, say::called(source, one.target)?)));
        let name = if kind == "any" { format!("{name:<14} ") } else { String::new() };
        let around = if around.is_empty() { around } else { format!("  in {around}") };
        lines.push(format!("{:<9} {name}{shown}{around}{}", id.to_string(), toward.unwrap_or_default()).trim_end().to_string());
    }
    lines
}

/// The text of a node that holds nothing but text.
fn text_of(source: &Source, id: Id) -> Option<String> {
    match source.payload(id) {
        Payload::Small(_) => source.name(id).map(str::to_string),
        Payload::Large(large) if source.kinds.is_text(source.kind(id)?) => String::from_utf8(large.read(0, large.len()).ok()?).ok(),
        Payload::Large(_) => None,
    }
}

/// The lines of a text that some words are in, or its first line when none are asked for. Words are found whatever their case, and over
/// the end of a line too.
fn matching(text: &str, words: Option<&str>) -> Option<String> {
    let Some(words) = words.filter(|words| !words.is_empty()) else {
        let first = text.lines().next().unwrap_or_default();
        return Some(say::shorter(first, 200) + if text.lines().count() > 1 { " …" } else { "" });
    };
    // Each letter in the case of the words, beside where it stands, since a letter may be longer in the other case.
    let mut low = String::with_capacity(text.len());
    let mut places = Vec::with_capacity(text.len());
    for (at, letter) in text.char_indices() {
        let letter = if matches!(letter, '\n' | '\r') { ' ' } else { letter };
        for one in letter.to_lowercase() {
            low.push(one);
            places.resize(low.len(), at);
        }
    }
    let (mut shown, mut end) = (Vec::new(), 0);
    for (place, _) in low.match_indices(words) {
        let (from, to) = (places[place], places[place + words.len() - 1]);
        if from < end && end > 0 {
            continue;
        }
        let start = text[..from].rfind('\n').map_or(0, |at| at + 1);
        end = text[to..].find('\n').map_or(text.len(), |at| to + at);
        // A line of hundreds of letters is shown around the words.
        let before: String = text[start..from].chars().rev().take(100).collect::<Vec<_>>().into_iter().rev().collect();
        let after = say::shorter(&text[from..end], 100 + words.chars().count());
        let is_cut = before.len() < from - start;
        shown.push(format!("{}{}{after}", if is_cut { "…" } else { "" }, before.trim_start()).trim_end().to_string());
        if shown.len() == 5 {
            break;
        }
    }
    (!shown.is_empty()).then(|| shown.join(" … "))
}
