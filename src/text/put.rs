//! Text as changes to a source. Each node on an outermost line, with everything under it, becomes what the text says.

use super::value::{Cursor, Given, head_size, takes_nothing};
use super::{Called, id, read, stamp};
use crate::change::{Step, among};
use crate::kinds::{Kind, Kinds, Of, Relation};
use crate::source::{Held, Lost, Refused};
use crate::{Id, Source, SourceId, own};
use std::collections::{HashMap, HashSet};
use std::fmt;

/// What a text made of a source.
#[derive(Debug, Default)]
pub struct Put {
    /// The changes, which are made.
    pub step: Step,
    /// What the text calls each new node that it gives a name, with the id it got.
    pub named: Vec<(String, Id)>,
    /// Every node the text has a line for.
    pub nodes: Vec<Id>,
}

/// Why a text was not put. The source is as it was.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrong {
    /// The number of the line, from 1 on, or 0 for the text as a whole.
    pub line: usize,
    pub why: String,
}

impl fmt::Display for Wrong {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        if self.line == 0 { f.write_str(&self.why) } else { write!(f, "line {}: {}", self.line, self.why) }
    }
}

impl std::error::Error for Wrong {}

fn wrong<T>(line: usize, why: impl Into<String>) -> Result<T, Wrong> {
    Err(Wrong { line, why: why.into() })
}

/// A node as the text has it.
struct Entry<'a> {
    line: usize,
    text: &'a str,
    rows: Vec<(usize, &'a str)>,
    references: Vec<(usize, &'a str)>,
    children: Vec<usize>,
    parent: Option<usize>,
    /// How many of its children stand before a `...`.
    rest: Option<usize>,

    kind: Kind,
    given: Option<Given>,
    /// The id the text gives, and then the one it has.
    id: Id,
    name: Option<&'a str>,
}

/// What a reference points at.
enum Target<'a> {
    /// With whether the text knows that it is gone.
    Node(Id, bool),
    Named(&'a str),
    Unbound,
}

struct Edge<'a> {
    line: usize,
    relation: Relation,
    data: Vec<u8>,
    target: Target<'a>,
}

/// Makes a source read as a text says, all of it or nothing. A kind the source has no node of is found among `more`. Text that was
/// shown in another state than the source is in is refused, unless `force` is said.
pub fn put(source: &mut Source, text: &str, more: &[&Kinds], force: bool) -> Result<Put, Wrong> {
    let ours = own::kinds();
    let more: Vec<&Kinds> = more.iter().copied().chain([&ours]).collect();
    let (mut entries, shown) = lines(source.id, text)?;
    let (mut kinds, mut edges) = (source.kinds.clone(), Vec::new());
    for entry in &mut entries {
        edges.push(words(entry, &mut kinds, &more)?);
    }
    let lost = |line: usize| move |lost: Lost| Wrong { line, why: lost.to_string() };
    for entry in &entries {
        if entry.id.is_some() && !source.read_node(entry.id).map_err(lost(entry.line))? {
            return wrong(entry.line, format!("there is no {}, and a line without an id adds a node", entry.id));
        }
        if entry.id.is_some() && entry.parent.is_none() {
            read_tree(source, entry.id).map_err(lost(entry.line))?;
        }
    }
    let mut after = source.clone();
    after.kinds = kinds;
    could_be(&after, &entries, &edges)?;
    if !force {
        for (line, id, was) in shown {
            if entries.iter().any(|entry| entry.parent.is_none() && entry.id == id) && stamp(source, id).as_deref() != Some(was) {
                return wrong(line, format!("{id} has changed since it was shown. Show it again, and make the change in that"));
            }
        }
    }
    let gone = make(&mut after, &mut entries, &edges)?;
    let nodes: Vec<Id> = entries.iter().map(|entry| entry.id).collect();
    let whole = |why: Refused| Wrong { line: 0, why: why.0 };
    let step = among(source, &after, &nodes, &gone).map_err(whole)?;
    step.apply(source).map_err(whole)?;
    let named = entries.iter().filter_map(|entry| Some((entry.name?.to_string(), entry.id))).collect();
    Ok(Put { step, named, nodes })
}

/// Reads every part that a node and what is under it lie in.
fn read_tree(source: &mut Source, top: Id) -> Result<(), Lost> {
    loop {
        let left: Vec<Id> = source.walk(top).filter(|&id| source.held(id) == Held::NotRead).collect();
        if left.is_empty() {
            return Ok(());
        }
        for id in left {
            source.read_node(id)?;
        }
    }
}

type Shown<'a> = (usize, Id, &'a str);

/// The text as entries, each after the one it lies in.
fn lines(source: SourceId, text: &str) -> Result<(Vec<Entry<'_>>, Vec<Shown<'_>>), Wrong> {
    let mut entries: Vec<Entry> = Vec::new();
    let mut shown = Vec::new();
    // The entries the next line may lie in, with how far in each is.
    let mut open: Vec<(usize, usize)> = Vec::new();
    for (number, line) in (1..).zip(text.lines()) {
        let text = line.trim();
        if let Some(words) = text.strip_prefix("// shown ") {
            let id = words.split_once(' ').and_then(|(word, _)| id(word));
            let Some(id) = id else { return wrong(number, "this is not how a shown node is said") };
            shown.push((number, id, text));
        }
        if text.is_empty() || text.starts_with("//") {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if line[..indent].contains('\t') {
            return wrong(number, "a line is put in with spaces");
        }
        if let Some(id) = text.strip_prefix("source ").and_then(|rest| SourceId::read(rest.split(' ').next()?))
            && entries.is_empty()
        {
            if id != source {
                return wrong(number, format!("this is the text of source {id}, and the ids in it name nothing in {source}"));
            }
            continue;
        }
        while open.last().is_some_and(|&(_, at)| at >= indent) {
            open.pop();
        }
        let parent = open.last().map(|&(entry, _)| entry);
        let row = text.strip_prefix('|').map(str::trim);
        if row.is_some() || text.starts_with("--") || text == "..." {
            let Some(parent) = parent else { return wrong(number, "this stands under no node") };
            let entry = &mut entries[parent];
            match row {
                Some(row) => entry.rows.push((number, row)),
                None if text == "..." && entry.rest.is_some() => return wrong(number, "a node has one `...`"),
                None if text == "..." => entry.rest = Some(entry.children.len()),
                None => entry.references.push((number, &text[2..])),
            }
            continue;
        }
        let at = entries.len();
        if let Some(parent) = parent {
            entries[parent].children.push(at);
        }
        open.push((at, indent));
        entries.push(Entry {
            line: number,
            text,
            rows: Vec::new(),
            references: Vec::new(),
            children: Vec::new(),
            parent,
            rest: None,
            kind: Kind(0),
            given: None,
            id: Id::NONE,
            name: None,
        });
    }
    if entries.is_empty() {
        return wrong(0, "the text has no node in it. Begin with what `cat` prints");
    }
    Ok((entries, shown))
}

/// Reads the words of an entry's lines, now that its kind says how.
fn words<'a>(entry: &mut Entry<'a>, kinds: &mut Kinds, more: &[&Kinds]) -> Result<Vec<Edge<'a>>, Wrong> {
    let at = entry.line;
    let mut line = Cursor::new(entry.text);
    let called = Called::read(&mut line).map_err(|why| Wrong { line: at, why })?;
    let Of::Kind(kind) = called.find(kinds, more, true).map_err(|why| Wrong { line: at, why })? else { unreachable!() };
    entry.kind = kind;
    let is_end = |rest: &str| rest.is_empty() || rest.starts_with('@') || id(rest).is_some();
    if !is_end(line.rest()) || !entry.rows.is_empty() {
        let given = read(kinds, kinds.kind(kind).reads, &mut line, &entry.rows);
        entry.given = Some(given.map_err(|(row, why)| Wrong { line: row.unwrap_or(at), why })?);
    }
    if !is_end(line.rest()) {
        return wrong(at, format!("the line ends with the node's id, and goes on with {}", line.here()));
    }
    match line.rest().strip_prefix('@') {
        Some("") => return wrong(at, "a name comes after the `@`"),
        Some(name) => entry.name = Some(name),
        None => entry.id = id(line.rest()).unwrap_or(Id::NONE),
    }

    let mut edges = Vec::new();
    for &(at, text) in &entry.references {
        let say = |why: String| Wrong { line: at, why };
        let mut line = Cursor::new(text);
        let called = Called::read(&mut line).map_err(say)?;
        let Of::Relation(relation) = called.find(kinds, more, false).map_err(say)? else { unreachable!() };
        let mut data = Vec::new();
        if !line.rest().starts_with("-->") {
            let given = read(kinds, kinds.relation(relation).reads, &mut line, &[]).map_err(|(_, why)| say(why))?;
            data = given.bytes;
        }
        line.expect("-->").map_err(say)?;
        let target = if line.eat("unbound") {
            data = if line.rest().is_empty() {
                Vec::new()
            } else if line.rest().starts_with("0x") {
                read(kinds, crate::kinds::Reads::Unknown, &mut line, &[]).map_err(|(_, why)| say(why))?.bytes
            } else {
                line.string().map_err(say)?.into_bytes()
            };
            Target::Unbound
        } else if let Some(name) = line.rest().strip_prefix('@') {
            line.skip(line.rest().len());
            Target::Named(name)
        } else {
            let word = line.rest().split(' ').next().unwrap_or_default();
            let Some(id) = id(word) else {
                return wrong(
                    at,
                    format!("a reference points at a node, as `n12`, at `@name` or at `unbound`, and here is {}", line.here()),
                );
            };
            line.skip(word.len());
            Target::Node(id, line.eat("(gone)"))
        };
        if !line.rest().is_empty() {
            return wrong(at, format!("the reference ends here, and goes on with {}", line.here()));
        }
        edges.push(Edge { line: at, relation, data, target });
    }
    Ok(edges)
}

/// Refuses what can't be before anything is made.
fn could_be(source: &Source, entries: &[Entry], edges: &[Vec<Edge>]) -> Result<(), Wrong> {
    for edge in edges.iter().flatten() {
        if let Target::Node(id, false) = edge.target
            && source.held(id) == Held::Gone
        {
            return wrong(edge.line, format!("there is no {id}. `{id} (gone)` points at a node that is gone"));
        }
    }
    let mut seen: HashMap<Id, usize> = HashMap::new();
    let mut names: HashMap<&str, usize> = HashMap::new();
    for entry in entries {
        if let Some(name) = entry.name
            && let Some(before) = names.insert(name, entry.line)
        {
            return wrong(entry.line, format!("@{name} is the node on line {before} already"));
        }
        if entry.id.is_none() {
            if entry.parent.is_none() {
                return wrong(
                    entry.line,
                    "a line that stands under no other says with its id which node it is. A new one goes under that",
                );
            }
            if entry.rest.is_some() {
                return wrong(entry.line, "a new node has nothing that `...` could stand for");
            }
            if entry.given.as_ref().is_some_and(|given| given.kept.is_some()) {
                return wrong(entry.line, "a new node has no bytes to keep, so they have to be written out");
            }
        } else if let Some(before) = seen.insert(entry.id, entry.line) {
            return wrong(entry.line, format!("{} is on line {before} already, and a node is in one place", entry.id));
        }
    }
    let tops: HashMap<Id, usize> =
        entries.iter().filter(|entry| entry.parent.is_none()).map(|entry| (entry.id, entry.line)).collect();
    for (&id, &line) in &tops {
        let mut above = source.parent(id);
        while above.is_some() {
            if let Some(other) = tops.get(&above) {
                return wrong(line, format!("{id} lies in {above}, which line {other} says whole. Say it there"));
            }
            above = source.parent(above);
        }
    }
    Ok(())
}

/// Makes the source what the entries say, and answers the nodes it deleted.
fn make(after: &mut Source, entries: &mut [Entry], edges: &[Vec<Edge>]) -> Result<Vec<Id>, Wrong> {
    for at in 0..entries.len() {
        let parent = entries[at].parent.map(|parent| entries[parent].id);
        let entry = &mut entries[at];
        place(after, entry, parent).map_err(|why| Wrong { line: entry.line, why })?;
    }
    let mut gone = Vec::new();
    for entry in entries.iter() {
        let said: Vec<Id> = entry.children.iter().map(|&child| entries[child].id).collect();
        let is_said: HashSet<Id> = said.iter().copied().collect();
        let left: Vec<Id> = after.children(entry.id).filter(|child| !is_said.contains(child)).collect();
        let Some(first) = entry.rest else {
            for id in left {
                after.delete(id).map_err(|why| Wrong { line: entry.line, why: why.0 })?;
                gone.push(id);
            }
            after.order_children(entry.id, &said);
            continue;
        };
        let order: Vec<Id> = said[..first].iter().chain(&left).chain(&said[first..]).copied().collect();
        after.order_children(entry.id, &order);
    }
    let names: HashMap<&str, Id> = entries.iter().filter_map(|entry| Some((entry.name?, entry.id))).collect();
    for (entry, edges) in entries.iter().zip(edges) {
        connect(after, entry, edges, &names)?;
    }
    Ok(gone)
}

fn place(after: &mut Source, entry: &mut Entry, parent: Option<Id>) -> Result<(), String> {
    let said = |why: Refused| why.0;
    let given = entry.given.take();
    if entry.id.is_none() {
        let bytes = given.map_or(Vec::new(), |given| given.bytes);
        entry.id = after.add_last(parent.unwrap(), entry.kind, &bytes).map_err(said)?;
        return Ok(());
    }
    let (id, was) = (entry.id, after.kind(entry.id).unwrap());
    if let Some(parent) = parent.filter(|&parent| parent != after.parent(id)) {
        after.move_to(id, parent, usize::MAX).map_err(said)?;
    }
    let is_empty = takes_nothing(&after.kinds, after.kinds.kind(entry.kind).reads);
    let given = given.or(is_empty.then(|| Given { bytes: Vec::new(), kept: None }));
    let Some(given) = given else {
        if was != entry.kind {
            // A payload that is left out is the one it has, put into the shape of the new kind.
            let (from, to) = (after.kinds.kind(was).reads, after.kinds.kind(entry.kind).reads);
            let bytes = after.payload(id).to_vec().map_err(|lost| lost.to_string())?;
            let bytes = if bytes.is_empty() { Some(bytes) } else { after.kinds.convert(from, to, &bytes) };
            let bytes = bytes.ok_or("what it holds has no place in its new kind, so the line has to say it")?;
            after.retype(id, entry.kind).map_err(said)?;
            after.set_payload(id, &bytes).map_err(said)?;
        }
        return Ok(());
    };
    if let Some(length) = given.kept {
        let head = head_size(&after.kinds, after.kinds.kind(entry.kind).reads);
        if was != entry.kind || after.payload(id).len() != head + length {
            return Err(format!("{id} has no {length} bytes to keep. Show it again"));
        }
        return after.splice(id, 0, given.bytes.len() as u64, &given.bytes).map_err(said);
    }
    if was != entry.kind {
        after.retype(id, entry.kind).map_err(said)?;
    }
    after.set_payload(id, &given.bytes).map_err(said)
}

fn connect(after: &mut Source, entry: &Entry, edges: &[Edge], names: &HashMap<&str, Id>) -> Result<(), Wrong> {
    let id = entry.id;
    let mut want: Vec<(Relation, Id, &[u8])> = Vec::new();
    for edge in edges {
        let target = match edge.target {
            Target::Unbound => Id::NONE,
            Target::Node(id, _) => id,
            Target::Named(name) => match names.get(name) {
                Some(&id) => id,
                None => return wrong(edge.line, format!("no line gives a node the name @{name}")),
            },
        };
        want.push((edge.relation, target, &edge.data));
    }
    let have: Vec<(Relation, Id, Vec<u8>)> =
        after.references(id).map(|one| (one.relation, one.target, one.data.to_vec())).collect();
    let is_there = |one: &(Relation, Id, &[u8])| have.iter().any(|has| (has.0, has.1, &has.2[..]) == *one);
    let line = |why: Refused| Wrong { line: entry.line, why: why.0 };
    if entry.rest.is_some() {
        want.retain(|one| !is_there(one));
    } else {
        for _ in &have {
            after.disconnect(id, 0).map_err(line)?;
        }
    }
    want.into_iter().try_for_each(|(relation, target, data)| after.connect(id, usize::MAX, relation, target, data)).map_err(line)
}
