//! Parts of one state of a source put into another state of it, under the ids they have. What names a node of the part by its id,
//! also from another source, then means the same in both.

use super::compare::{between, whole};
use super::{Step, connects};
use crate::kinds::Adopted;
use crate::source::{Refused, Source};
use crate::{Id, SourceId};
use std::collections::HashSet;

/// Makes the tree under each of `roots` in `into` what it is in `from`, and answers the step, which is made. One that only `from`
/// has goes under the parent it has there, after the nearest child before it that both have, and one that `from` has no more is
/// deleted. Everything that stands against it is answered at once, and nothing is changed then.
pub fn graft(into: &mut Source, from: &Source, roots: &[Id]) -> Result<Step, Vec<String>> {
    let one = |why: Refused| vec![why.0];
    whole(into, "the state to put it into").map_err(one)?;
    whole(from, "the state it comes from").map_err(one)?;
    if into.id != from.id {
        let two = |one: SourceId, two: SourceId| format!("these are two sources, {one} and {two}, and no states of one");
        return Err(vec![two(into.id, from.id)]);
    }
    let mut after = into.clone();
    let names = after.kinds.adopt(&from.kinds);
    let under = |source: &Source| -> HashSet<Id> { roots.iter().flat_map(|&root| source.walk(root)).collect() };
    let (taken, brought) = (under(into), under(from));
    let stands = |id: Id| brought.contains(&id) || into.kind(id).is_some() && !taken.contains(&id);

    let mut wrong = Vec::new();
    for (at, &root) in roots.iter().enumerate() {
        if into.kind(root).is_none() && from.kind(root).is_none() {
            wrong.push(format!("{root} is in neither state"));
        }
        if roots[..at].contains(&root) {
            wrong.push(format!("{root} is named twice"));
        }
        let is_inside = |source: &Source, other: Id| other != root && source.walk(other).any(|id| id == root);
        if let Some(other) = roots.iter().find(|&&other| is_inside(into, other) || is_inside(from, other)) {
            wrong.push(format!("{root} lies in {other}, which brings it along"));
        }
        let parent = from.parent(root);
        if parent.is_some() && !stands(parent) {
            wrong.push(format!("{root} lies in {parent}, which is not there"));
        }
    }
    let mut ids: Vec<Id> = brought.iter().copied().collect();
    ids.sort_unstable();
    for &id in &ids {
        if into.kind(id).is_some() && !taken.contains(&id) {
            wrong.push(format!("{id} is under {} there, and elsewhere here", from.parent(id)));
        }
        let lost = |target: Id| target.is_some() && from.kind(target).is_some() && !stands(target);
        let lost = from.references(id).map(|one| one.target).filter(|&target| lost(target));
        wrong.extend(lost.map(|target| format!("{id} points at {target}, which is not there")));
    }
    if taken.iter().any(|id| !brought.contains(id)) {
        for id in into.walk(into.root()).filter(|id| !taken.contains(id)) {
            let lost = into.references(id).map(|one| one.target);
            let lost = lost.filter(|target| taken.contains(target) && !brought.contains(target));
            wrong.extend(lost.map(|target| format!("{id} points at {target}, which would go")));
        }
    }
    if !wrong.is_empty() {
        return Err(wrong);
    }
    let made = roots.iter().try_for_each(|&root| replace(&mut after, from, &names, root)).and_then(|()| {
        let step = between(into, &after)?;
        step.apply(into)?;
        Ok(step)
    });
    made.map_err(one)
}

fn replace(after: &mut Source, from: &Source, names: &Adopted, root: Id) -> Result<(), Refused> {
    let was = (after.parent(root), after.place_of(root));
    if after.kind(root).is_some() {
        after.delete(root)?;
    }
    if from.kind(root).is_none() {
        return Ok(());
    }
    let parent = from.parent(root);
    let place = match was {
        (same, Some(place)) if same == parent => place,
        _ => {
            let before: Vec<Id> = from.children(parent).take_while(|&child| child != root).collect();
            let nearest = before.into_iter().rev().find(|&child| after.parent(child) == parent);
            nearest.and_then(|child| after.place_of(child)).map_or(0, |place| place + 1)
        }
    };
    for id in from.walk(root) {
        let (parent, place) = if id == root { (parent, place) } else { (from.parent(id), usize::MAX) };
        let kind = names.kinds[from.kind(id).unwrap().0 as usize];
        after.add_content(id, parent, place, kind, from.payload(id))?;
    }
    for id in from.walk(root) {
        for mut change in connects(from, id) {
            if let super::Change::Connect { relation, .. } = &mut change {
                *relation = names.relations[relation.0 as usize];
            }
            change.apply(after)?;
        }
    }
    Ok(())
}
