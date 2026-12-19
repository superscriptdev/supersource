//! A source as lines of text to compare. `FORMAT.md`, "What a test file reads as", says what each line holds.

use crate::kinds::About;
use crate::{Hash, Id, Source, hex};
use std::fmt::Write;

/// Every node as a line, in the order of their ids. Two programs that read one source right write the same lines, in whatever
/// file it lay.
pub fn list(source: &Source, each: &mut dyn FnMut(&str)) {
    let mut line = String::new();
    for (id, _) in source.rows_by_id() {
        let id = Id(id);
        line.clear();
        let name = |line: &mut String, about: &About| {
            write!(line, "{}/{}/{}", about.identity.library, about.identity.number, about.name).unwrap();
        };
        write!(line, "{id} in {} is ", source.parent(id)).unwrap();
        name(&mut line, source.kinds.kind(source.kind(id).unwrap()));
        let payload = source.payload(id).to_vec().unwrap_or_default();
        if payload.len() > 64 {
            write!(line, " {} bytes {}", payload.len(), Hash::of(&payload)).unwrap();
        } else {
            write!(line, " {}", hex(&payload)).unwrap();
        }
        source.children(id).for_each(|child| write!(line, " {child}").unwrap());
        for reference in source.references(id) {
            line.push_str(" [");
            name(&mut line, source.kinds.relation(reference.relation));
            write!(line, " {} {}]", reference.target, hex(reference.data)).unwrap();
        }
        each(&line);
    }
}
