//! How things are said on a line of the command line.

use crate::change::Change;
use crate::kinds::shape::{Field, Shape, Type};
use crate::kinds::{About, Kinds, Reads, facts};
use crate::source::{Content, Payload};
use crate::text::{Names, name, one, print, quote};
use crate::{Id, Source};

/// The most letters of a payload on a line.
const MOST: usize = 80;

pub fn shorter(text: &str, most: usize) -> String {
    if text.chars().count() <= most { text.to_string() } else { text.chars().take(most).chain(['…']).collect() }
}

pub fn kind(kinds: &Kinds, kind: crate::Kind) -> String {
    let mut line = String::new();
    Names::of(kinds).kind(&mut line, kind, None);
    line
}

fn relation(kinds: &Kinds, relation: crate::Relation) -> String {
    let mut line = String::new();
    Names::of(kinds).relation(&mut line, relation, None);
    line
}

/// A payload on one line, with as many of its rows as it has counted.
fn payload(kinds: &Kinds, reads: Reads, payload: Payload) -> String {
    let Ok((line, rows)) = print(kinds, reads, payload, false) else { return "<can't be read>".into() };
    let rows = if rows.is_empty() { String::new() } else { format!(" <{}>", super::count(rows.len(), "row")) };
    shorter(&(line + &rows), MOST)
}

/// A node on one line: what it is, what it holds and its id.
pub fn node(source: &Source, id: Id) -> String {
    let Some(of) = source.kind(id) else { return format!("{id} (gone)") };
    let said = payload(&source.kinds, source.kinds.kind(of).reads, source.payload(id));
    format!("{id}  {}{}{said}", kind(&source.kinds, of), if said.is_empty() { "" } else { "  " })
}

/// What the nodes around one are called, from the outermost in, without the source's own.
pub fn around(source: &Source, id: Id) -> String {
    let mut names: Vec<String> = Vec::new();
    let mut above = source.parent(id);
    while above.is_some() && above != source.root() {
        if let Some(name) = called(source, above).filter(|name| names.last() != Some(name)) {
            names.push(name);
        }
        above = source.parent(above);
    }
    names.reverse();
    names.join(".")
}

/// What a node is called, when it holds a line of text that begins like a name, or has a node of text in it that does.
pub fn called(source: &Source, id: Id) -> Option<String> {
    let of = |id: Id| source.name(id).filter(|text| text.starts_with(|letter: char| letter.is_alphabetic() || letter == '_'));
    of(id).filter(|text| !text.contains('\n')).map(|text| shorter(text, 60))
}

/// A change as a line, with its kinds and relations by what they are called.
pub fn change(kinds: &Kinds, change: &Change) -> String {
    let at = |place: &usize| if *place == usize::MAX { "last".to_string() } else { format!("at {place}") };
    let said = |content: &Content| match content {
        Content::Small(bytes) => std::str::from_utf8(bytes).ok().filter(|text| !text.contains('\0')).map_or_else(
            || shorter(&format!("0x{}", crate::hex(bytes)), MOST),
            |text| {
                let mut line = String::new();
                quote(&mut line, text);
                shorter(&line, MOST)
            },
        ),
        Content::Large(large) => format!("<{} bytes>", large.len()),
    };
    match change {
        Change::Add { id, parent, place, kind: of, payload: content } => {
            let content = payload(kinds, kinds.kind(*of).reads, content.payload());
            format!("add {id} in {parent} {}: {} {content}", at(place), kind(kinds, *of)).trim_end().to_string()
        }
        Change::Retype { id, kind: to } => format!("make {id} a {}", kind(kinds, *to)),
        Change::Set { id, payload } => format!("set {id} to {}", said(payload)),
        Change::Splice { id, at, count, bytes } => {
            format!("in {id} at {at}, {} for {count}", said(&Content::from(&bytes[..])))
        }
        Change::Connect { id, place, relation: by, target, data } => {
            let data = if data.is_empty() {
                String::new()
            } else {
                format!(" {}", payload(kinds, kinds.relation(*by).reads, Payload::Small(data)))
            };
            let target = if target.is_none() { "nothing yet".into() } else { target.to_string() };
            format!("point {id} at {target} {}, by {}{data}", at(place), relation(kinds, *by))
        }
        Change::Say { about, .. } => format!("say anew what `{}` is", about.name),
        other => other.to_string(),
    }
}

/// What a kind or a relation is, over as many lines as its fields take.
pub fn about(kinds: &Kinds, about: &About, nodes: &str) -> Vec<String> {
    let mut line = String::new();
    name(&mut line, &about.name);
    let words =
        [(facts::ORDERED, "the order in it counts"), (facts::EDITOR_ONLY, "for the editor alone"), (facts::SINGLE, "one at most")];
    let says = words.iter().filter(|(fact, _)| about.facts & fact != 0).map(|(_, word)| word.to_string());
    let says: Vec<String> = [nodes.to_string()].into_iter().filter(|word| !word.is_empty()).chain(says).collect();
    line += &format!("  {}/{}  {}", about.identity.library, about.identity.number, says.join(", "));
    let mut lines = vec![line.trim_end().to_string()];
    match about.reads {
        Reads::Unknown => lines.push("    nothing says how it reads".into()),
        Reads::Layout(hash) => lines.push(format!("    the hash of how it reads, {hash}")),
        Reads::Shape(at) => shape(kinds, at, 2, &mut Vec::new(), &mut lines),
    }
    lines
}

fn shape(kinds: &Kinds, at: u32, deep: usize, above: &mut Vec<u32>, lines: &mut Vec<String>) {
    if above.contains(&at) {
        return;
    }
    above.push(at);
    let indent = "  ".repeat(deep);
    let mut inside = |holds: &Type, lines: &mut Vec<String>| {
        let mut item = holds;
        while let Type::List(inner) = item {
            item = inner;
        }
        if let Type::Shape(at) = item {
            shape(kinds, *at, deep + 1, above, lines);
        }
    };
    match &kinds.shapes()[at as usize] {
        Shape::Record(record) => {
            for field in &record.fields {
                lines.push(format!("{indent}{}", self::field(kinds, field)));
                inside(&field.holds, lines);
            }
        }
        Shape::Enum(enum_) => {
            for case in &enum_.cases {
                let mut line = format!("{indent}= ");
                name(&mut line, &case.name);
                lines.push(format!("{line}  {}", case.value));
                if let Some(at) = case.record {
                    inside(&Type::Shape(at), lines);
                }
            }
        }
    }
    above.pop();
}

fn field(kinds: &Kinds, field: &Field) -> String {
    let says = &field.says;
    let mut line = String::new();
    if !field.name.is_empty() {
        name(&mut line, &field.name);
        line.push_str("  ");
    }
    line.push_str(&holds(kinds, &field.holds));
    if field.count > 1 {
        line.push_str(&format!(" × {}", field.count));
    }
    let mut more = Vec::new();
    if !field.body && !field.is_apart() {
        more.push(format!("at {}", field.offset));
    }
    if field.is_reference() {
        let to = says.to.and_then(|to| Some(kinds.kind(kinds.find(to)?).name.clone()));
        more.extend(to.map(|to| format!("to `{to}`")));
    } else if field.is_apart() {
        more.push(if field.is_many(kinds.shapes()) { "a node for each".into() } else { "a node of its own".into() });
    }
    for (word, value) in [("default", &says.default), ("min", &says.min), ("max", &says.max)] {
        let single = if let Type::List(item) = &field.holds { item } else { &field.holds };
        if let Some(value) = value.as_ref().and_then(|value| one(kinds, single, value)) {
            more.push(format!("{word} {value}"));
        }
    }
    for (is_so, word) in
        [(says.normalised, "stands for 0 to 1"), (says.required, "has to be there"), (says.deprecated, "deprecated")]
    {
        more.extend(is_so.then(|| word.to_string()));
    }
    if !says.sides.is_empty() {
        more.push(format!("a grid by its fields {:?}", says.sides));
    }
    more.extend(says.unit.as_ref().map(|unit| format!("in {unit}")));
    more.extend(says.number.map(|number| format!("number {number} in another system")));
    line.push_str(&format!("  {}", more.join(", ")));
    let line = line.trim_end().to_string();
    says.note.as_ref().map_or(line.clone(), |note| format!("{line}  // {}", shorter(&note.replace('\n', " "), 100)))
}

fn holds(kinds: &Kinds, holds: &Type) -> String {
    match holds {
        Type::Number(number) => number.word().into(),
        Type::Raw(size) => super::count(*size as usize, "byte"),
        Type::Text => "text".into(),
        Type::Bytes => "bytes".into(),
        Type::Reference => "reference".into(),
        Type::List(item) => format!("list of {}", self::holds(kinds, item)),
        Type::Shape(at) => match &kinds.shapes()[*at as usize] {
            Shape::Record(record) if record.name.is_empty() => "record".into(),
            Shape::Record(record) => record.name.clone(),
            Shape::Enum(enum_) => format!("one of {}", enum_.name),
        },
    }
}
