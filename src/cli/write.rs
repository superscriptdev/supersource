//! The verbs that write.

use super::look::{declared, whole};
use super::{Call, Done, Stop, count, no, node as named, say};
use crate::change::{self, Change, Made};
use crate::check::{What, check_some};
use crate::file::{self, Described, File, How};
use crate::kinds::{Identity, facts};
use crate::source::{Incoming, Source};
use crate::text::{Cursor, put as put_text, read};
use crate::{Id, Kinds, SourceId, own, records};
use std::collections::HashSet;
use std::path::Path;

/// How a file lies on the disk now, so a save goes on as the ones before it.
fn as_it_is(file: &File) -> How {
    let is_packed = file.chunks().iter().any(|chunk| chunk.place.stored > 0);
    How { described: file.described(), compression: if is_packed { 6 } else { 0 } }
}

fn level(call: &Call, default: u8) -> Result<u8, Stop> {
    let Some(level) = call.value("--level") else { return Ok(default) };
    level.parse().ok().filter(|level| *level <= 9).ok_or_else(|| Stop::Use("a level is a number from 0 to 9".into()))
}

/// The kinds that sources have for a text to use: what each declares, and then those its nodes have.
fn kinds_of(paths: &[String]) -> Result<Vec<Kinds>, Stop> {
    let mut all = Vec::new();
    for path in paths {
        let source = whole(path).map_err(|why| match why {
            Stop::File(why) => Stop::No(format!("{path}: {why}")),
            why => why,
        })?;
        all.extend(own_kinds(&source)?);
        all.push(source.kinds);
    }
    Ok(all)
}

/// What a source declares for itself, where it declares anything.
fn own_kinds(source: &Source) -> Result<Option<Kinds>, Stop> {
    let declares =
        [own::KIND, own::RELATION].iter().any(|&number| source.kinds.find(Identity::new(own::LIBRARY, number)).is_some());
    if declares { declared(source).map(|declared| Some(declared.kinds)) } else { Ok(None) }
}

pub fn new(call: &mut Call) -> Done {
    let path = call.words[0];
    if Path::new(path).exists() {
        return no(format!("there is a {path} already"));
    }
    let id = match call.value("--id") {
        Some(digits) => SourceId::read(digits).ok_or_else(|| Stop::Use("an id is 32 hexadecimal digits".into()))?,
        None => SourceId::made(),
    };
    let mut source = Source::new(id);
    let name = call.value("--root").unwrap_or("source");
    let found = kinds_of(&call.values("--kinds"))?.into_iter().find_map(|kinds| {
        let about = kinds.kinds().iter().find(|about| about.name == name)?.clone();
        Some(source.kinds.adopt_kind(&kinds, &about))
    });
    // A source needs no library to begin: its root is then a kind of its own, which holds text.
    let kind = match found {
        Some(kind) => kind,
        None if call.has("--kinds") => return no(format!("none of those sources has a kind `{name}`")),
        None => {
            let kind = source.kinds.use_kind(Identity::made(id, name), name);
            let text = own::kinds();
            let reads = text.kinds().iter().find(|about| about.identity.number == own::NOTE).unwrap().reads;
            let reads = source.kinds.adopt_reads(&text, reads);
            source.kinds.describe(kind, 0, reads);
            kind
        }
    };
    let payload = match call.value("--text") {
        None => Vec::new(),
        Some(text) => {
            let mut line = String::new();
            crate::text::quote(&mut line, text);
            let reads = source.kinds.kind(kind).reads;
            let given = if source.kinds.is_text(kind) {
                read(&source.kinds, reads, &mut Cursor::new(&line), &[])
            } else {
                Err((None, String::new()))
            };
            given.map_err(|_| Stop::No(format!("`{name}` holds more than text, so write it with `put`")))?.bytes
        }
    };
    let root = source.add_root(kind, &payload)?;
    file::create(path, &source, How::default())?;
    call.say(format!("source {id}"));
    call.say(say::node(&source, root));
    Ok(())
}

pub fn put(call: &mut Call) -> Done {
    let path = call.words[0];
    let text = match (call.value("--text"), call.words.get(1)) {
        (Some(text), None) => text.to_string(),
        (None, Some(&"-")) => std::io::read_to_string(std::io::stdin())?,
        (None, Some(from)) => std::fs::read_to_string(from).map_err(|why| Stop::No(format!("{from}: {why}")))?,
        _ => return Err(Stop::Use("a text comes from a file, from `-` or from `--text`".into())),
    };
    let (mut file, mut source) = File::open(path)?;
    let mut more = kinds_of(&call.values("--kinds"))?;
    if source.kinds.find(Identity::new(own::LIBRARY, own::KIND)).is_some() {
        source.read_all();
        more.splice(0..0, own_kinds(&source)?);
    }
    let more: Vec<&Kinds> = more.iter().collect();
    let done = put_text(&mut source, &text, &more, call.has("--force"))?;
    // What was wrong before is no fault of this text.
    let changed: HashSet<Id> = done.made.step.changes.iter().filter_map(touched).collect();
    let changed: Vec<Id> = done.nodes.iter().copied().filter(|id| changed.contains(id)).collect();
    let wrong: Vec<String> = check_some(&source, &changed)
        .into_iter()
        .filter(|one| matches!(one.what, What::Payload | What::Data | What::Twice | What::Target))
        .map(|one| format!("{}: {}", one.node, one.why))
        .collect();
    if !wrong.is_empty() && !call.has("--force") {
        return no(format!("{}\nNothing is written, and `--force` writes it", wrong.join("\n")));
    }
    done.named.iter().for_each(|(name, id)| call.say(format!("@{name} is {id}")));
    finish(call, &mut file, &mut source, &done.made)
}

/// The node whose payload, kind or references a change is about.
fn touched(change: &Change) -> Option<Id> {
    match change {
        Change::Add { id, .. } | Change::Retype { id, .. } | Change::Set { id, .. } => Some(*id),
        Change::Splice { id, .. } | Change::Arrange { id, .. } | Change::Connect { id, .. } => Some(*id),
        _ => None,
    }
}

/// Says what was changed, and saves it unless it is only tried.
fn finish(call: &mut Call, file: &mut File, source: &mut Source, made: &Made) -> Done {
    let changes = &made.step.changes;
    changes.iter().take(40).for_each(|change| call.say(say::change(&source.kinds, change)));
    if changes.len() > 40 {
        call.say(format!("and {} more", changes.len() - 40));
    }
    if changes.is_empty() {
        call.say("nothing changes");
        return Ok(());
    }
    if changes.iter().any(|change| matches!(change, Change::Delete { .. })) {
        source.read_all();
        let gone = made.back.changes.iter().filter_map(|change| if let Change::Add { id, .. } = change { Some(*id) } else { None });
        let incoming = Incoming::of(source);
        let left = gone.map(|id| incoming.at(source, id).count()).sum::<usize>();
        if left > 0 {
            let what = if left == 1 { "one reference points".into() } else { format!("{left} references point") };
            call.say(format!("{what} at what is gone now"));
        }
    }
    if call.has("--dry-run") {
        call.say(format!("{} to make, and nothing is written", count(changes.len(), "change")));
        return Ok(());
    }
    let added = file.save(source, as_it_is(file))?;
    call.say(format!("{} made, {added} bytes added", count(changes.len(), "change")));
    Ok(())
}

pub fn migrate(call: &mut Call) -> Done {
    let (mut file, mut source) = File::open(call.words[0])?;
    source.read_all().into_iter().next().map_or(Ok(()), |(_, lost)| Err(lost))?;
    let mut all: Vec<records::Declared> = Vec::new();
    if call.words.len() == 1 {
        all.push(declared(&source)?);
    }
    for path in &call.words[1..] {
        all.push(declared(&whole(path)?)?);
    }
    let mut made = Made::default();
    for declared in &all {
        let more = records::migrate(&mut source, declared).map_err(|faults| {
            let each: Vec<String> = faults.iter().map(|fault| format!("{}: {}", fault.node, fault.why)).collect();
            Stop::No(format!("{}\nNothing is written", each.join("\n")))
        })?;
        made.step.changes.extend(more.step.changes);
        made.back.changes.splice(0..0, more.back.changes);
    }
    finish(call, &mut file, &mut source, &made)
}

pub fn merge(call: &mut Call) -> Done {
    let [common, ours, theirs] = [0, 1, 2].map(|at| whole(call.words[at]));
    let (common, ours, theirs) = (common?, ours?, theirs?);
    let merged = change::merge(&common, &ours, &theirs)?;
    let how = as_it_is(&File::open(call.words[1])?.0);
    for one in &merged.decisions {
        let node = if one.node.is_some() { format!("{}  ", one.node) } else { String::new() };
        call.say(format!("{:<10} {node}{}", format!("{:?}", one.how).to_lowercase(), one.why));
    }
    let mut ids: Vec<(&Id, &Id)> = merged.ids.iter().collect();
    ids.sort();
    ids.iter().for_each(|(theirs, here)| call.say(format!("renamed    their {theirs} is {here} here")));
    file::create(call.words[3], &merged.source, how)?;
    let against = merged.decisions.iter().filter(|one| matches!(one.how, change::How::Conflict | change::How::Impossible)).count();
    call.say(format!("{}, {against} to look at", count(merged.source.len(), "node")));
    if against == 0 { Ok(()) } else { no("") }
}

pub fn graft(call: &mut Call) -> Done {
    let (mut into, from) = (whole(call.words[0])?, whole(call.words[1])?);
    let how = as_it_is(&File::open(call.words[0])?.0);
    let roots: Vec<Id> = call.words[3..].iter().map(|word| named(word)).collect::<Result<_, _>>()?;
    let made = change::graft(&mut into, &from, &roots).map_err(|why| {
        let shown = why.iter().take(20).map(String::as_str).collect::<Vec<_>>().join("\n");
        let more = if why.len() > 20 { format!("\nand {} more", why.len() - 20) } else { String::new() };
        Stop::No(format!("{shown}{more}\nNothing is written"))
    })?;
    file::create(call.words[2], &into, how)?;
    call.say(count(made.step.changes.len(), "change"));
    Ok(())
}

pub fn build(call: &mut Call) -> Done {
    let (path, out) = (call.words[0], call.words[1]);
    let (file, mut source) = File::open(path)?;
    source.read_all().into_iter().next().map_or(Ok(()), |(_, lost)| Err(lost))?;
    let locator = Path::new(path).file_name().unwrap_or_default().to_string_lossy().into_owned();
    let made = crate::build::build(&source, file.state(), &locator, &mut |_, _| Ok(()))?;
    let how = How { described: Described::Sealed, compression: level(call, 6)? };
    file::create(out, &made, how)?;
    let editing = source.kinds.kinds().iter().filter(|about| about.facts & facts::EDITOR_ONLY != 0).count();
    call.say(format!("{} of {}, without those of {}", count(made.len(), "node"), source.len(), count(editing, "kind")));
    call.say(format!("{} bytes of {}", std::fs::metadata(out)?.len(), std::fs::metadata(path)?.len()));
    Ok(())
}

pub fn compact(call: &mut Call) -> Done {
    let path = call.words[0];
    let (mut file, _) = File::open(path)?;
    let how = as_it_is(&file);
    let before = std::fs::metadata(path)?.len();
    file.compact(How { compression: level(call, how.compression)?, ..how })?;
    call.say(format!("{} bytes of {before}", std::fs::metadata(path)?.len()));
    Ok(())
}
