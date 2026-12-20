//! Naming things outside a source. A **dependency** is a node that says once which other source, in which state, and where to
//! look for it. An **elsewhere** node stands for one node of that source: it says which, and its reference `of` names the
//! dependency. A reference to a node of another source is then one like any other, to the node that stands for it, and moving to
//! a newer state of the other source changes one dependency.

use crate::own::{self, Own};
use crate::source::Refused;
use crate::{Hash, Id, Source, SourceId};

/// Another source, or a file of another program when it has no source's identity.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct Dependency {
    pub source: SourceId,
    /// The state it is pinned to, or the hash of a file's bytes. All zeros when it follows whatever is there.
    pub state: Hash,
    /// Where to look for it. The identity and the state say whether what is found is it.
    pub locator: String,
}

/// A node of another source.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct There {
    pub source: SourceId,
    pub state: Hash,
    pub locator: String,
    pub node: Id,
}

impl Dependency {
    pub fn write(&self) -> Vec<u8> {
        [&self.source.0[..], &self.state.0, self.locator.as_bytes()].concat()
    }

    pub fn read(bytes: &[u8]) -> Option<Dependency> {
        let (source, rest) = bytes.split_first_chunk::<16>()?;
        let (state, locator) = rest.split_first_chunk::<32>()?;
        let locator = std::str::from_utf8(locator).ok()?.to_string();
        Some(Dependency { source: SourceId(*source), state: Hash(*state), locator })
    }

    /// Whether two are the same one. Another place to look for the same state of the same source is, and two files nobody has
    /// pinned are told apart by where they are.
    fn is(&self, other: &Dependency) -> bool {
        let nameless = self.source == SourceId::NONE && self.state == Hash::default();
        (self.source, self.state) == (other.source, other.state) && (!nameless || self.locator == other.locator)
    }
}

/// What a dependency's node says.
pub fn dependency(source: &Source, id: Id) -> Option<Dependency> {
    let bytes = (own::kind(source, id) == own::DEPENDENCY).then(|| source.payload(id).to_vec().ok())??;
    Dependency::read(&bytes)
}

/// Every dependency of a source, the lowest id first.
pub fn dependencies(source: &Source) -> Vec<(Id, Dependency)> {
    own::all(source, own::DEPENDENCY).into_iter().filter_map(|id| Some((id, dependency(source, id)?))).collect()
}

/// Which node elsewhere a node stands for, or `None` when it stands for none or doesn't say.
pub fn read(source: &Source, id: Id) -> Option<There> {
    if own::kind(source, id) != own::EXTERNAL {
        return None;
    }
    let number = u64::from_le_bytes(source.payload(id).to_vec().ok()?.try_into().ok()?);
    let Dependency { source, state, locator } = dependency(source, own::targets(source, id, own::OF).next()?)?;
    (number <= Id::MOST).then(|| There { source, state, locator, node: Id::new(number) })
}

/// Every node that stands for one elsewhere, the lowest id first.
pub fn all(source: &Source) -> Vec<(Id, There)> {
    own::all(source, own::EXTERNAL).into_iter().filter_map(|id| Some((id, read(source, id)?))).collect()
}

/// The node of a dependency, made under `parent` when the source has none like it.
pub fn depend(source: &mut Source, parent: Id, on: &Dependency) -> Result<Id, Refused> {
    if let Some((id, _)) = dependencies(source).into_iter().find(|(_, one)| one.is(on)) {
        return Ok(id);
    }
    let own = Own::of(&mut source.kinds);
    source.add_last(parent, own.kind(own::DEPENDENCY), &on.write())
}

/// The node that stands for one elsewhere, made under `parent` with its dependency when the source has none.
pub fn stand_for(source: &mut Source, parent: Id, there: &There) -> Result<Id, Refused> {
    let on = Dependency { source: there.source, state: there.state, locator: there.locator.clone() };
    let depends = depend(source, parent, &on)?;
    let is_it = |id: &Id| {
        read(source, *id).is_some_and(|one| one.node == there.node) && own::targets(source, *id, own::OF).next() == Some(depends)
    };
    if let Some(id) = source.walk(source.root()).find(is_it) {
        return Ok(id);
    }
    let own = Own::of(&mut source.kinds);
    let id = source.add_last(parent, own.kind(own::EXTERNAL), &there.node.number().to_le_bytes())?;
    source.connect(id, 0, own.relation(own::OF), depends, &[])?;
    Ok(id)
}

/// Pins a dependency to another state. Every node that stands for one there goes along.
pub fn pin(source: &mut Source, id: Id, state: Hash) -> Result<(), Refused> {
    let Some(mut on) = dependency(source, id) else {
        return Err(Refused(format!("{id} is no dependency")));
    };
    on.state = state;
    source.set_payload(id, &on.write())
}
