//! A build: a source made from an edited one for those who read it, play it or run it, without what only its editing needs. The edited
//! one stays as it is. `FORMAT.md`, "A build", has the rules.

use crate::external::{self, Dependency};
use crate::kinds::facts;
use crate::own::{self, Own};
use crate::source::Refused;
use crate::{Hash, Id, Source, SourceId};

/// The source a build of another one is.
pub fn identity(edited: SourceId) -> SourceId {
    let hash = Hash::of(&[&b"supersource build 1"[..], &edited.0].concat());
    SourceId(hash.0[..16].try_into().unwrap())
}

/// What a program puts into a build for one of its nodes, such as one picture in place of many layers.
pub type Each<'a> = &'a mut dyn FnMut(&mut Source, Id) -> Result<(), Refused>;

/// Makes the build of a source that is in `state`, which `locator` says where to look for. Every node that is left keeps its id, and
/// each is given to `each`.
pub fn build(edited: &Source, state: Hash, locator: &str, each: Each) -> Result<Source, Refused> {
    let root = edited.root();
    if root.is_none() || edited.is_partly_read() {
        return Err(Refused("a build is made from a whole source, and this one is empty or partly read".into()));
    }
    let mut made = edited.clone();
    made.id = identity(edited.id);
    let is_editing = |id: &Id| edited.kinds.kind(edited.kind(*id).unwrap()).facts & facts::EDITOR_ONLY != 0;
    for id in edited.walk(root).filter(|id| *id != root && is_editing(id)) {
        if made.kind(id).is_some() {
            made.delete(id)?;
        }
    }
    let left: Vec<Id> = made.walk(root).collect();
    for &id in &left {
        let targets: Vec<Id> = made.references(id).map(|one| one.target).collect();
        for (at, target) in targets.into_iter().enumerate().rev() {
            if edited.kind(target).is_some() && made.kind(target).is_none() {
                made.disconnect(id, at)?;
            }
        }
    }
    for id in left {
        if made.kind(id).is_some() {
            each(&mut made, id)?;
        }
    }
    // A build of a build says what that one was, and no longer what it came from.
    let own = Own::of(&mut made.kinds);
    let from = own.relation(own::BUILT_FROM);
    let came_from = |made: &Source| made.references(root).position(|one| one.relation == from);
    while let Some(at) = came_from(&made) {
        made.disconnect(root, at)?;
    }
    let on = external::depend(&mut made, root, &Dependency { source: edited.id, state, locator: locator.into() })?;
    made.connect(root, usize::MAX, from, on, &[])?;
    made.tidy()?;
    Ok(made)
}

/// What a build was made from, or `None` for a source that is none.
pub fn made_from(source: &Source) -> Option<Dependency> {
    let from = own::targets(source, source.root(), own::BUILT_FROM).next();
    from.and_then(|id| external::dependency(source, id))
}
