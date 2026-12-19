//! A source, or a part of one, as text.

use super::{Names, print, quote};

use crate::source::{Held, Lost, Payload, Reference};
use crate::{Id, Kind, Source, hex, tree};

/// How much of a source is printed.
#[derive(Clone, Copy, Default, Debug)]
pub struct Show {
    /// Long bodies too, which stand as how many bytes they have otherwise, and fields that have their default.
    pub whole: bool,
    /// How many levels under the first node. A node with children that are left out has `...` in their place.
    pub depth: Option<usize>,
}

/// Prints a node and what is under it, a line at a time. A chunk that is not read yet is left out, as a level too deep is.
pub fn cat(source: &Source, top: Id, show: Show, each: &mut dyn FnMut(&str)) -> Result<(), Lost> {
    let names = Names::of(&source.kinds);
    let mut left = vec![(top, 0usize)];
    let mut line = String::new();
    while let Some((id, depth)) = left.pop() {
        let indent = "  ".repeat(depth);
        let kind = source.kind(id).ok_or_else(|| Lost::Damaged(format!("there is no {id}")))?;
        line.clear();
        line.push_str(&indent);
        names.kind(&mut line, kind, if id == top { None } else { source.kind(source.parent(id)) });
        let is_here = source.held(id) == Held::Here;
        let (payload, rows) = if is_here {
            print(&source.kinds, source.kinds.kind(kind).reads, source.payload(id), show.whole)?
        } else {
            (String::new(), Vec::new())
        };
        if !payload.is_empty() {
            line.push_str("  ");
            line.push_str(&payload);
        }
        line.push_str(&format!("   {id}"));
        each(&line);
        for row in rows {
            each(&format!("{indent}  | {row}"));
        }
        for one in source.references(id) {
            line.clear();
            line.push_str(&indent);
            line.push_str("  --");
            reference(source, &names, &mut line, kind, one)?;
            each(&line);
        }
        let is_cut = show.depth == Some(depth) && source.children(id).len() > 0;
        if is_cut || !is_here {
            each(&format!("{indent}  ..."));
        } else {
            let at = left.len();
            left.extend(source.children(id).map(|child| (child, depth + 1)));
            left[at..].reverse();
        }
    }
    Ok(())
}

/// What comes after the two dashes of a reference.
fn reference(source: &Source, names: &Names, line: &mut String, of: Kind, one: Reference) -> Result<(), Lost> {
    names.relation(line, one.relation, Some(of));
    if one.target.is_none() {
        line.push_str("--> unbound ");
        match std::str::from_utf8(one.data) {
            Ok(name) => quote(line, name),
            Err(_) => line.push_str(&format!("0x{}", hex(one.data))),
        }
        return Ok(());
    }
    let reads = source.kinds.relation(one.relation).reads;
    let (data, rows) = print(&source.kinds, reads, Payload::Small(one.data), true)?;
    let is_told = !one.data.is_empty();
    if is_told {
        line.push(' ');
        // Data goes on one line, so a list is written as its digits.
        if rows.is_empty() { line.push_str(&data) } else { line.push_str(&format!("raw 0x{}", hex(one.data))) }
    }
    line.push_str(&format!("--> {}", one.target));
    if source.held(one.target) == Held::Gone {
        line.push_str(" (gone)");
    }
    Ok(())
}

/// The line that says which state of a tree was shown. A text that has it is put back only where the tree is in that state.
pub fn stamp(source: &Source, id: Id) -> Option<String> {
    let hash = tree::hash(source, id).ok()?;
    Some(format!("// shown {id} {}", hex(&hash.0[..8])))
}
