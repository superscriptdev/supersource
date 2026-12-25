//! Two states that came from one, as one.
//!
//! An id names the same node in all three, so each thing a node has is decided by itself: what only one side changed is taken,
//! and where both changed the same thing ours stands and a [`Decision`] says so. Nothing is lost without one.

use super::compare::{arrange, says_more, whole};
use super::payload::join;
use super::regions::{Part, Region, regions, together};
use crate::Id;
use crate::kinds::shape::Type;
use crate::kinds::units::Units;
use crate::kinds::{About, Adopted, Kind, Of, Reads, Relation, facts};
use crate::source::{Held, Incoming, Payload, Refused, Source};
use std::collections::{HashMap, HashSet};

pub struct Merged {
    pub source: Source,
    pub decisions: Vec<Decision>,
    /// The nodes of theirs that are other ones here, by the ids they have in theirs: one whose id was taken, and one that
    /// is the same as one of ours or that one of ours stands for.
    pub ids: HashMap<Id, Id>,
}

/// Something both sides changed, and what came of it. What one side alone changed is taken without one.
#[derive(Clone, Debug, PartialEq)]
pub struct Decision {
    /// The node as it is in the merged source, or in the state both came from when it is not there. None for a kind.
    pub node: Id,
    pub what: What,
    pub how: How,
    /// What happened, for a person.
    pub why: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum What {
    /// Whether the node is there.
    Existence,
    Kind,
    /// Its payload, or the field of it that is named.
    Payload(String),
    Parent,
    /// The order of its children.
    Order,
    References,
    /// What is said of a kind or a relation.
    Said(Of),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum How {
    /// Both made the same change.
    Agreed,
    /// Both changes are in it.
    Both,
    /// They are two versions of one thing, and ours stands.
    Conflict,
    /// Theirs has no place here, such as a move into a node that is gone.
    Impossible,
}

/// One of the three states, with its kinds and relations by the numbers they have in the merged source.
struct Side<'a> {
    source: &'a Source,
    names: Adopted,
    /// How the payload of each of its kinds reads.
    reads: Vec<Reads>,
}

type Link<'a> = (Relation, Id, &'a [u8]);

impl<'a> Side<'a> {
    fn new(source: &'a Source, here: &mut Source) -> Side<'a> {
        let names = here.kinds.adopt(&source.kinds);
        let reads = source.kinds.kinds().iter().map(|about| here.kinds.adopt_about(&source.kinds, about).reads).collect();
        Side { source, names, reads }
    }

    fn has(&self, id: Id) -> bool {
        self.source.held(id) == Held::Here
    }

    fn kind(&self, id: Id) -> Option<Kind> {
        self.source.kind(id).map(|kind| self.names.kinds[kind.0 as usize])
    }

    fn reads(&self, id: Id) -> Reads {
        self.source.kind(id).map_or(Reads::Unknown, |kind| self.reads[kind.0 as usize])
    }

    fn links(&self, id: Id) -> Vec<Link<'a>> {
        let links = self.source.references(id);
        links.map(|one| (self.names.relations[one.relation.0 as usize], one.target, one.data)).collect()
    }

    fn same_links(&self, other: &Side, id: Id) -> bool {
        let (one, two) = (self.source.references(id), other.source.references(id));
        one.len() == two.len()
            && one.zip(two).all(|(one, two)| {
                (one.target, one.data) == (two.target, two.data)
                    && self.names.relations[one.relation.0 as usize] == other.names.relations[two.relation.0 as usize]
            })
    }

    /// Whether something about the node itself is not as it was in `common`. Both have it.
    fn touched(&self, common: &Side, id: Id) -> bool {
        self.kind(id) != common.kind(id)
            || self.source.payload(id) != common.source.payload(id)
            || self.source.parent(id) != common.source.parent(id)
            || !self.source.children(id).eq(common.source.children(id))
            || !self.same_links(common, id)
    }

    /// Whether the node, or anything `common` has under it, is not as it was there.
    fn touched_within(&self, common: &Side, top: Id) -> bool {
        common.source.walk(top).any(|id| !self.has(id) || self.touched(common, id))
    }
}

/// Merges what `theirs` changed since `common` into `ours`. Nodes they made keep their ids where ours has no use for them, and
/// otherwise get ids from the next one of both on, or from where [`Source::number_from`] says in ours.
pub fn merge(common: &Source, ours: &Source, theirs: &Source) -> Result<Merged, Refused> {
    for (source, which) in [(common, "the state both come from"), (ours, "our state"), (theirs, "their state")] {
        whole(source, which)?;
        if source.id != common.id {
            return Err(Refused(format!("{which} is of the source {}, and the one both come from of {}", source.id, common.id)));
        }
    }
    let next = ours.next_id().max(theirs.next_id());
    // Where one side changed nothing the other is the merge, and what it made is not to be taken for new.
    let theirs_is_old = same_state(theirs, common) || same_state(theirs, ours);
    if theirs_is_old || same_state(ours, common) {
        let mut source = if theirs_is_old { ours } else { theirs }.clone();
        source.number_from(next)?;
        return Ok(Merged { source, decisions: Vec::new(), ids: HashMap::new() });
    }
    if theirs.root() != ours.root() || common.root() != ours.root() {
        return Err(Refused("the two states have roots of their own, and one source has one".into()));
    }

    let mut here = ours.clone();
    here.number_from(next)?;
    let [ours, theirs, common] = [ours, theirs, common].map(|source| Side::new(source, &mut here));
    let mut merge = Merge {
        common,
        ours,
        theirs,
        here,
        decisions: Vec::new(),
        ids: HashMap::new(),
        left_out: HashSet::new(),
        kept: HashSet::new(),
        units: HashMap::new(),
    };
    merge.run()?;
    Ok(Merged { source: merge.here, decisions: merge.decisions, ids: merge.ids })
}

struct Merge<'a> {
    common: Side<'a>,
    ours: Side<'a>,
    theirs: Side<'a>,
    here: Source,
    decisions: Vec<Decision>,
    ids: HashMap<Id, Id>,
    /// Nodes of theirs that do not come here, with everything in them: they stand where something of ours does.
    left_out: HashSet<Id>,
    /// Nodes that a delete of theirs does not take.
    kept: HashSet<Id>,
    units: HashMap<Kind, Option<Units>>,
}

impl<'a> Merge<'a> {
    fn run(&mut self) -> Result<(), Refused> {
        self.descriptions()?;
        self.made_by_both();
        self.replaced();
        self.bring()?;
        let theirs = self.theirs.source;
        for id in theirs.walk(theirs.root()) {
            if !self.common.has(id) {
                continue;
            }
            if self.here.held(id) != Held::Here {
                if self.theirs.touched(&self.common, id) {
                    self.decide(id, What::Existence, How::Conflict, "we deleted it and they changed it; ours stands");
                }
                continue;
            }
            self.content(id)?;
            self.parent(id)?;
            self.references(id)?;
        }
        // Their deletes come after their moves, so a node they took out of one is out of it here.
        self.deletes()?;
        // Every child is under its parent now, so each can take its place among the others.
        theirs.walk(theirs.root()).try_for_each(|id| self.order(id))
    }

    fn decide(&mut self, node: Id, what: What, how: How, why: impl Into<String>) {
        self.decisions.push(Decision { node, what, how, why: why.into() });
    }

    /// Where a node of theirs is here, or none for one that was left out.
    fn at(&self, id: Id) -> Id {
        match self.ids.get(&id) {
            Some(&here) => here,
            None if self.left_out.contains(&id) && !self.common.has(id) => Id::NONE,
            None => id,
        }
    }

    // ---- what is said of kinds ------------------------------------------------------------------------------

    fn descriptions(&mut self) -> Result<(), Refused> {
        let theirs = self.theirs.source;
        let kinds = self.theirs.names.kinds.iter().map(|&kind| Of::Kind(kind)).zip(theirs.kinds.kinds());
        let relations = self.theirs.names.relations.iter().map(|&one| Of::Relation(one)).zip(theirs.kinds.relations());
        for (of, about) in kinds.chain(relations).collect::<Vec<_>>() {
            if !says_more(&self.here.kinds, of, &theirs.kinds, about) {
                continue;
            }
            let (common, ours) = (&self.common.source.kinds, &self.ours.source.kinds);
            let was = match of {
                Of::Kind(_) => common.find(about.identity).map(Of::Kind),
                Of::Relation(_) => common.find_relation(about.identity).map(Of::Relation),
            };
            if was.is_some_and(|was| !says_more(common, was, &theirs.kinds, about)) {
                continue;
            }
            // Ours has it, since what is said of it here would otherwise be theirs. Its numbers are those of here.
            if was.is_none_or(|was| says_more(common, was, ours, ours.about(of))) {
                let why = format!("both say something else of `{}`; ours stands", about.name);
                self.decide(Id::NONE, What::Said(of), How::Conflict, why);
                continue;
            }
            let about = self.here.kinds.adopt_about(&theirs.kinds, about);
            self.take_description(of, about)?;
        }
        Ok(())
    }

    /// Takes what they say of a kind, and puts the payloads here in its shape.
    fn take_description(&mut self, of: Of, about: About) -> Result<(), Refused> {
        if let Of::Kind(kind) = of {
            let before = self.here.kinds.kind(kind).reads;
            let moved = self.here.kinds.layout_of(before) != self.here.kinds.layout_of(about.reads);
            let mut new = Vec::new();
            for id in self.here.of_kind(kind).filter(|_| moved).collect::<Vec<_>>() {
                let bytes = bytes_of(self.here.payload(id))?;
                let Some(made) = self.here.kinds.convert(before, about.reads, &bytes) else {
                    let why = format!("{id} holds something that their shape of `{}` has no place for; ours stands", about.name);
                    self.decide(Id::NONE, What::Said(of), How::Impossible, why);
                    return Ok(());
                };
                new.push((id, bytes, made));
            }
            for (id, bytes, made) in new {
                if self.common.kind(id) == Some(kind) {
                    let was = bytes_of(self.common.source.payload(id))?;
                    if was != bytes && self.here.kinds.convert(before, about.reads, &was).as_ref() == Some(&made) {
                        let why = "we changed a field that their shape of it does not have";
                        self.decide(id, What::Payload(String::new()), How::Impossible, why);
                    }
                }
                self.here.set_payload(id, &made)?;
            }
        }
        self.here.say(of, &about.name, about.facts, about.reads);
        Ok(())
    }

    // ---- nodes that stand for each other --------------------------------------------------------------------

    /// Nodes that both have under one id and the common state lacks are one node when they say the same, as when both took
    /// in the same work.
    fn made_by_both(&mut self) {
        let theirs = self.theirs.source;
        for id in theirs.walk(theirs.root()) {
            if self.ours.has(id) && !self.common.has(id) && !self.ids.contains_key(&id) {
                self.same_trees(&[id], &[id]);
            }
        }
    }

    /// Finds the nodes both sides put something in the place of.
    ///
    /// Some kinds say that a node has one of them at most, so two that both sides made are two versions of one. The same goes
    /// for a child that is the only one of its kind under its parent in every state, as a function's body is, where both put
    /// another in its place. Ours stands and theirs is left out. Among several of a kind, as the layers of a picture are, both
    /// stay and nothing is lost.
    ///
    /// A place says something only where the parent's kind says that the order of its children does, or where the parent has
    /// one child in every state. The children of any other parent are a collection, in which two new ones are two.
    fn replaced(&mut self) {
        let (common, ours, theirs) = (self.common.source, self.ours.source, self.theirs.source);
        for parent in theirs.walk(theirs.root()) {
            if !self.common.has(parent) || !self.ours.has(parent) || common.children(parent).eq(theirs.children(parent)) {
                continue;
            }
            let was: Vec<Id> = common.children(parent).collect();
            let mine: Vec<Id> = ours.children(parent).collect();
            let yours: Vec<Id> = theirs.children(parent).collect();
            self.one_of_each(&was, &mine, &yours);

            let alone = was.len() == 1 && mine.len() == 1 && yours.len() == 1;
            let ordered = self.here.kind(parent).is_some_and(|kind| self.here.kinds.kind(kind).facts & facts::ORDERED != 0);
            if was.is_empty() || !alone && !ordered {
                continue;
            }
            let before: HashSet<Id> = was.iter().copied().collect();
            let (put_here, put) = (following(&mine, &before), following(&yours, &before));
            // Two children replaced side by side share one place, which is decided once.
            let mut decided = HashSet::new();
            // The nearest child before this one that each side still has here.
            let (mut after_here, mut after) = (Id::NONE, Id::NONE);
            for &child in &was {
                let (place_here, place) = (after_here, after);
                let here = ours.parent(child) == parent;
                if here {
                    after_here = child;
                }
                if theirs.parent(child) == parent {
                    after = child;
                    continue;
                }
                let Some(their_put) = put.get(&place) else { continue };
                // Ours and theirs of a child that is the only one of its kind, and none of one that is not.
                let kind = self.common.kind(child).unwrap();
                let our_only = if alone { Some(mine[0]) } else { only(&self.ours, &mine, kind) };
                let their_only = if alone { Some(yours[0]) } else { only(&self.theirs, &yours, kind) };
                let is_only = only(&self.common, &was, kind).is_some() && their_only.is_some_and(|one| their_put.contains(&one));
                let pair = our_only.filter(|_| is_only).zip(their_only);

                if here {
                    // Where we left the child alone, their delete takes it and theirs takes its place.
                    if let Some((_, their_only)) = pair
                        && !self.theirs.has(child)
                    {
                        self.stands_where_changed(child, their_only);
                    }
                    continue;
                }
                let Some(our_put) = put_here.get(&place_here) else { continue };
                if let Some((our_only, their_only)) = pair.filter(|(our_only, _)| our_put.contains(our_only)) {
                    self.two_of_one(our_only, their_only, &format!("both put another in the place of {child}"));
                    continue;
                }
                if !decided.insert(place) || their_put.iter().any(|&id| self.is_settled(id)) {
                    continue;
                }
                let (how, why) = if self.same_trees(our_put, their_put) {
                    (How::Agreed, "with the same")
                } else {
                    (How::Conflict, "with something different; both are here")
                };
                self.decide(our_put[0], What::Existence, how, format!("both replaced {child}, {why}"));
            }
        }
    }

    fn is_settled(&self, theirs: Id) -> bool {
        self.ids.contains_key(&theirs) || self.left_out.contains(&theirs)
    }

    /// The children of kinds that a node has one of at most.
    fn one_of_each(&mut self, was: &[Id], mine: &[Id], yours: &[Id]) {
        for &one in yours {
            let kind = self.theirs.kind(one).unwrap();
            if was.contains(&one) || self.here.kinds.kind(kind).facts & facts::SINGLE == 0 || self.is_settled(one) {
                continue;
            }
            let Some(&here) = mine.iter().find(|&&id| self.ours.kind(id) == Some(kind)) else { continue };
            if !was.contains(&here) {
                self.two_of_one(here, one, "both gave it one, and it has one at most");
            } else if !self.theirs.has(here) {
                self.stands_where_changed(here, one);
            }
        }
    }

    /// Both made one where there is one at most.
    fn two_of_one(&mut self, ours: Id, theirs: Id, why: &str) {
        if self.is_settled(theirs) {
            return;
        }
        if self.same_trees(&[ours], &[theirs]) {
            return self.decide(ours, What::Existence, How::Agreed, format!("{why}, the same"));
        }
        self.leave_out(theirs, ours);
        self.decide(ours, What::Existence, How::Conflict, format!("{why}; ours stands"));
    }

    /// They put another in the place of a child that is the only one, and we may have changed it.
    fn stands_where_changed(&mut self, child: Id, theirs: Id) {
        if self.is_settled(theirs) || !self.ours.touched_within(&self.common, child) {
            return;
        }
        self.keep(child);
        self.leave_out(theirs, child);
        self.decide(child, What::Existence, How::Conflict, "they replaced it and we changed it; ours stands");
    }

    fn leave_out(&mut self, theirs: Id, stands: Id) {
        self.left_out.insert(theirs);
        if !self.common.has(theirs) {
            self.ids.insert(theirs, stands);
        }
    }

    /// Whether two runs read the same: the same nodes from the common state, and nodes each side made with the same kind,
    /// payload, children and references. A reference to another node both made reads the same where that node does. Each
    /// pair is one node then.
    fn same_trees(&mut self, ours: &[Id], theirs: &[Id]) -> bool {
        if ours.len() != theirs.len() {
            return false;
        }
        let mut pairs: HashMap<Id, Id> = HashMap::new();
        let mut taken: HashSet<Id> = HashSet::new();
        let mut left: Vec<(Id, Id)> = ours.iter().copied().zip(theirs.iter().copied()).collect();
        while let Some((mine, yours)) = left.pop() {
            let made = self.theirs.has(yours) && !self.common.has(yours);
            if made != (self.ours.has(mine) && !self.common.has(mine)) {
                return false;
            }
            // What both have from the common state is decided on its own.
            if !made {
                if mine != yours {
                    return false;
                }
                continue;
            }
            if let Some(&paired) = pairs.get(&yours).or_else(|| self.ids.get(&yours)) {
                if paired != mine {
                    return false;
                }
                continue;
            }
            let (one, two) = (self.ours.source, self.theirs.source);
            let (our_links, their_links) = (self.ours.links(mine), self.theirs.links(yours));
            if !taken.insert(mine)
                || self.left_out.contains(&yours)
                || self.ours.kind(mine) != self.theirs.kind(yours)
                || one.children(mine).len() != two.children(yours).len()
                || our_links.len() != their_links.len()
                || one.payload(mine) != two.payload(yours)
            {
                return false;
            }
            pairs.insert(yours, mine);
            left.push((one.parent(mine), two.parent(yours)));
            left.extend(one.children(mine).zip(two.children(yours)));
            for (one, two) in our_links.iter().zip(&their_links) {
                if (one.0, one.2, one.1.is_none()) != (two.0, two.2, two.1.is_none()) {
                    return false;
                }
                left.push((one.1, two.1));
            }
        }
        self.ids.extend(pairs);
        true
    }

    // ---- what they made -------------------------------------------------------------------------------------

    /// Makes every node they made: each with its kind and payload last under its parent, then each with its references, when
    /// every node has its id. `order` puts them in their places.
    fn bring(&mut self) -> Result<(), Refused> {
        let theirs = self.theirs.source;
        let named = Incoming::of(self.ours.source);
        let mut made = Vec::new();
        for id in theirs.walk(theirs.root()) {
            if self.common.has(id) || self.is_settled(id) {
                continue;
            }
            let parent = theirs.parent(id);
            if self.left_out.contains(&parent) {
                self.left_out.insert(id);
                continue;
            }
            // An id that a reference of ours names is of a node that is gone, and can't become another one's.
            let mut new = id;
            if self.here.held(id) != Held::Gone || named.at(self.ours.source, id).next().is_some() {
                new = Id::new(self.here.next_id());
                self.ids.insert(id, new);
            }
            let mut under = self.at(parent);
            if self.here.held(under) != Held::Here {
                under = self.here.root();
                let why = "they made it inside something that is not here; it is at the root";
                self.decide(new, What::Parent, How::Impossible, why);
            }
            let kind = self.theirs.kind(id).unwrap();
            let (from, to) = (self.theirs.reads(id), self.here.kinds.kind(kind).reads);
            if self.here.kinds.layout_of(from) == self.here.kinds.layout_of(to) {
                self.here.add_content(new, under, usize::MAX, kind, theirs.payload(id))?;
            } else {
                let bytes = bytes_of(theirs.payload(id))?;
                let converted = self.here.kinds.convert(from, to, &bytes);
                if converted.is_none() {
                    let why = "they made it with a payload that the shape of its kind here has no place for";
                    self.decide(new, What::Payload(String::new()), How::Impossible, why);
                }
                self.here.add_as(new, under, usize::MAX, kind, &converted.unwrap_or(bytes))?;
            }
            made.push((id, new));
        }
        for (id, new) in made {
            for (relation, target, data) in self.theirs.links(id) {
                self.here.connect(new, usize::MAX, relation, self.at(target), data)?;
            }
        }
        Ok(())
    }

    // ---- what both have -------------------------------------------------------------------------------------

    /// The node's kind and its payload. The two go together, since the kind says how the payload reads.
    fn content(&mut self, id: Id) -> Result<(), Refused> {
        let (common, theirs) = (self.common.source, self.theirs.source);
        let (was, mine, yours) = (self.common.kind(id).unwrap(), self.here.kind(id).unwrap(), self.theirs.kind(id).unwrap());
        let same_payload = common.payload(id) == theirs.payload(id);
        if was == yours && same_payload && self.common.reads(id) == self.theirs.reads(id) {
            return Ok(());
        }
        let mut kind = if yours == was { mine } else { yours };
        if yours != was && mine != was && yours != mine {
            kind = mine;
            self.decide(id, What::Kind, How::Conflict, "both made it another kind; ours stands");
        }
        let whole = || What::Payload(String::new());
        let kinds = &self.here.kinds;
        let to = kinds.kind(kind).reads;
        let reads = [self.common.reads(id), kinds.kind(mine).reads, self.theirs.reads(id)];

        if reads.iter().all(|&one| kinds.layout_of(one) == kinds.layout_of(to)) {
            if same_payload {
            } else if self.here.payload(id) == common.payload(id) {
                self.here.set_content(id, theirs.payload(id))?;
            } else if self.here.payload(id) == theirs.payload(id) {
                self.decide(id, whole(), How::Agreed, "both made the same change");
            } else {
                let [was, ours, theirs] = [common.payload(id), self.here.payload(id), theirs.payload(id)].map(bytes_of);
                self.payloads(id, kind, &was?, &ours?, &theirs?)?;
            }
            return if kind == mine { Ok(()) } else { self.here.retype(id, kind) };
        }

        // The sides say different things of how the payload reads, so each is put in the shape it has here.
        let [old, ours, new] = [common.payload(id), self.here.payload(id), theirs.payload(id)].map(bytes_of);
        let (old, ours, new) = (old?, ours?, new?);
        let [old_here, ours_here, new_here] =
            [(reads[0], &old), (reads[1], &ours), (reads[2], &new)].map(|(from, bytes)| kinds.convert(from, to, bytes));
        // A change of ours that the shape does not show is one it has no place for.
        let is_shown = ours == old || ours_here != old_here;
        let ours_here = ours_here.filter(|_| is_shown);
        match (old_here, ours_here, new_here) {
            (_, _, None) if new == old && yours == was => {}
            (_, _, None) => {
                let why = "their payload has no place in the shape it has here; ours stands";
                self.decide(id, whole(), How::Impossible, why);
            }
            // We did not change it, so there is nothing of ours to keep.
            (_, None, Some(new_here)) if ours == old => {
                self.here.retype(id, kind)?;
                self.here.set_payload(id, &new_here)?;
            }
            (_, None, _) => {
                let why = "they made it another kind, which has no place for what we changed in it; ours stands";
                self.decide(id, What::Kind, How::Conflict, why);
            }
            (None, Some(ours_here), Some(new_here)) => {
                if ours_here != new_here {
                    self.decide(id, whole(), How::Conflict, "both made its payload another; ours stands");
                }
                self.here.retype(id, kind)?;
                self.here.set_payload(id, &ours_here)?;
            }
            (Some(old_here), Some(ours_here), Some(new_here)) => {
                if new != old && new_here == old_here {
                    let why = "they changed a field that the shape of it here does not have";
                    self.decide(id, whole(), How::Impossible, why);
                }
                self.here.retype(id, kind)?;
                self.payloads(id, kind, &old_here, &ours_here, &new_here)?;
            }
        }
        Ok(())
    }

    /// Joins three payloads in one shape.
    fn payloads(&mut self, id: Id, kind: Kind, was: &[u8], ours: &[u8], theirs: &[u8]) -> Result<(), Refused> {
        let reads = self.here.kinds.kind(kind).reads;
        let units = self.units.entry(kind).or_insert_with(|| Units::of(&self.here.kinds, reads));
        let joined = join(units.as_ref(), was, ours, theirs);
        self.here.set_payload(id, &joined.bytes)?;
        if joined.both {
            self.decide(id, What::Payload(String::new()), How::Both, "both changed it, in different places");
        }
        for path in joined.apart {
            let field = self.here.kinds.name_of(reads, &path);
            let named = if field.is_empty() { "the payload".to_string() } else { format!("`{field}`") };
            self.decide(id, What::Payload(field), How::Conflict, format!("both changed {named}; ours stands"));
        }
        Ok(())
    }

    fn parent(&mut self, id: Id) -> Result<(), Refused> {
        let (was, mine) = (self.common.source.parent(id), self.here.parent(id));
        let want = self.at(self.theirs.source.parent(id));
        if want == was {
            return Ok(());
        }
        let (how, why) = if mine == want {
            (How::Agreed, "both moved it to the same place")
        } else if mine != was {
            (How::Conflict, "both moved it, to different places; ours stands")
        } else if self.left_out.contains(&id) || self.left_out.contains(&self.theirs.source.parent(id)) {
            (How::Conflict, "they moved it to a place we put something else in; ours stands")
        } else if self.here.held(want) != Held::Here {
            (How::Impossible, "they moved it under a node that is not here; ours stands")
        } else if self.here.move_to(id, want, usize::MAX).is_err() {
            (How::Impossible, "their move would put a node inside itself; ours stands")
        } else {
            return Ok(());
        };
        self.decide(id, What::Parent, how, why);
        Ok(())
    }

    fn references(&mut self, id: Id) -> Result<(), Refused> {
        if self.theirs.same_links(&self.common, id) {
            return Ok(());
        }
        let was = self.common.links(id);
        let ours = self.ours.links(id);
        let theirs: Vec<Link> = self.theirs.links(id).into_iter().map(|(a, target, b)| (a, self.at(target), b)).collect();
        if ours == theirs {
            self.decide(id, What::References, How::Agreed, "both made the same change to its references");
            return Ok(());
        }
        let our_regions = regions(was.len(), ours.len(), &|a, b| was[a] == ours[b]);
        let their_regions = regions(was.len(), theirs.len(), &|a, b| was[a] == theirs[b]);
        let alike = |one: &Region, two: &Region| ours[one.from..][..one.added] == theirs[two.from..][..two.added];
        let (parts, left_out) = together(was.len(), &our_regions, &their_regions, &alike);
        let mut new: Vec<Link> = Vec::with_capacity(ours.len() + theirs.len());
        for part in parts {
            match part {
                Part::Was(from, to) => new.extend(&was[from..to]),
                Part::Ours(from, to) => new.extend(&ours[from..to]),
                // One that both added is there once, wherever each of them put it.
                Part::Theirs(from, to) => {
                    new.extend(theirs[from..to].iter().filter(|link| was.contains(link) || !ours.contains(link)));
                }
            }
        }
        // A field that is one reference has one target, so where both gave it one ours stands.
        let single = self.single_references(self.here.kind(id).unwrap());
        let mut clash = None;
        for (relation, name) in single {
            let all: Vec<Link> = new.iter().copied().filter(|link| link.0 == relation).collect();
            let mine = ours.iter().find(|link| link.0 == relation);
            if let (2.., Some(&mine)) = (all.len(), mine) {
                let at = new.iter().position(|link| link.0 == relation).unwrap();
                new.retain(|link| link.0 != relation);
                new.insert(at.min(new.len()), mine);
                clash = Some(format!("both pointed `{name}` somewhere else; ours stands"));
            }
        }
        for place in (0..ours.len()).rev() {
            self.here.disconnect(id, place)?;
        }
        for &(relation, target, data) in &new {
            self.here.connect(id, usize::MAX, relation, target, data)?;
        }
        if let Some(why) = clash {
            self.decide(id, What::References, How::Conflict, why);
        } else if left_out > 0 {
            self.decide(id, What::References, How::Conflict, "both changed the same references; ours stand");
        } else if ours != was {
            self.decide(id, What::References, How::Both, "both changed its references");
        }
        Ok(())
    }

    /// The relations of a kind that are a field of one reference, and what each is called.
    fn single_references(&self, kind: Kind) -> Vec<(Relation, String)> {
        let kinds = &self.here.kinds;
        let fields = kinds.reference_fields(kinds.kind(kind).reads).into_iter().filter(|field| field.holds == Type::Reference);
        fields.filter_map(|field| Some((kinds.find_relation(field.identity?)?, field.name.clone()))).collect()
    }

    fn deletes(&mut self) -> Result<(), Refused> {
        let common = self.common.source;
        for id in common.walk(common.root()) {
            if self.theirs.has(id) || self.here.held(id) != Held::Here || self.kept.contains(&id) {
                continue;
            }
            // A delete takes everything in the node, so one that would take a change of ours anywhere in it, or a node they
            // kept, does not stand, and keeps the node whole.
            let why = if self.ours.touched(&self.common, id) {
                "they deleted it and we changed it; ours stands"
            } else if self.ours.touched_within(&self.common, id) {
                "they deleted it and we changed something inside it; ours stands"
            } else if self.here.walk(id).any(|inside| self.theirs.has(inside) || !self.common.has(inside)) {
                "they deleted it and what they moved out of it is still inside it; ours stands"
            } else {
                self.here.delete(id)?;
                continue;
            };
            self.keep(id);
            self.decide(id, What::Existence, How::Conflict, why);
        }
        Ok(())
    }

    /// Keeps a node with everything the common state has under it.
    fn keep(&mut self, id: Id) {
        self.kept.extend(self.common.source.walk(id));
    }

    // ---- order ----------------------------------------------------------------------------------------------

    /// Puts the children of a node of theirs in their order here.
    ///
    /// A child that came across, made by them or moved there, follows the sibling it follows in theirs, or the nearest one
    /// before it that is here, and goes first where none is. Where we added children at the same place, ours come first. Their
    /// reorder of the children all three states have here is taken where we did not reorder them, and each child we added
    /// stays after the one it followed.
    fn order(&mut self, parent: Id) -> Result<(), Refused> {
        let here = self.at(parent);
        let (common, theirs) = (self.common.source, self.theirs.source);
        if self.here.held(here) != Held::Here || common.children(parent).eq(theirs.children(parent)) {
            return Ok(());
        }
        let was: Vec<Id> = common.children(parent).collect();
        // A node they made is new here, and ours does not have it.
        let mine: Vec<Id> = self.ours.source.children(here).collect();
        let have: Vec<Id> = self.here.children(here).collect();
        let [before, held, present] = [&was, &mine, &have].map(|run| run.iter().copied().collect::<HashSet<Id>>());
        let wanted: Vec<Id> = theirs.children(parent).map(|id| self.at(id)).filter(|id| present.contains(id)).collect();
        let want: HashSet<Id> = wanted.iter().copied().collect();

        // The children all three states have here, in the order of each.
        let stays = |id: &&Id| before.contains(id) && held.contains(id) && want.contains(id);
        let [was_order, our_order, their_order] =
            [&was, &mine, &wanted].map(|run| run.iter().filter(stays).copied().collect::<Vec<Id>>());
        let mut reorder = false;
        if was_order != their_order {
            if was_order == our_order {
                reorder = true;
            } else if our_order == their_order {
                self.decide(here, What::Order, How::Agreed, "both put its children in the same order");
            } else {
                self.decide(here, What::Order, How::Conflict, "both put its children in another order; ours stands");
            }
        }

        // What is here without what came across, in our order or in theirs.
        let mut run: Vec<Id> = have.iter().copied().filter(|id| held.contains(id) || !want.contains(id)).collect();
        if reorder {
            let moving = their_order.iter().copied().collect();
            let mut after = following(&run, &moving);
            run = after.remove(&Id::NONE).unwrap_or_default();
            for id in their_order {
                run.push(id);
                run.extend(after.remove(&id).unwrap_or_default());
            }
        }

        // What came across, by the child it follows.
        let anchors: HashSet<Id> = run.iter().copied().filter(|id| want.contains(id)).collect();
        let mut arrived = following(&wanted, &anchors);
        let mut all = Vec::with_capacity(have.len());
        let mut waiting = arrived.remove(&Id::NONE).unwrap_or_default();
        for id in run {
            // One that only we have here stays right after the child before it.
            if anchors.contains(&id) || before.contains(&id) {
                all.append(&mut waiting);
                waiting = arrived.remove(&id).unwrap_or_default();
            }
            all.push(id);
        }
        all.append(&mut waiting);
        arrange(&mut self.here, here, &all, &mut |source, id, place| source.move_to(id, here, place))
    }
}

fn bytes_of(payload: Payload) -> Result<Vec<u8>, Refused> {
    payload.to_vec().map_err(|lost| Refused(lost.to_string()))
}

/// The child of one kind in a run, and none where the run has no such child or several.
fn only(side: &Side, run: &[Id], kind: Kind) -> Option<Id> {
    let mut of_kind = run.iter().copied().filter(|&id| side.kind(id) == Some(kind));
    let first = of_kind.next();
    first.filter(|_| of_kind.next().is_none())
}

/// The children in a run that are not in `before`, in order, by the one from `before` that they follow, or by none at the start.
fn following(run: &[Id], before: &HashSet<Id>) -> HashMap<Id, Vec<Id>> {
    let mut found: HashMap<Id, Vec<Id>> = HashMap::new();
    let mut after = Id::NONE;
    for &id in run {
        if before.contains(&id) {
            after = id;
        } else {
            found.entry(after).or_default().push(id);
        }
    }
    found
}

/// Whether two sources have the same nodes, and say the same of their kinds and relations.
fn same_state(one: &Source, two: &Source) -> bool {
    let kinds: Vec<Option<Kind>> = one.kinds.kinds().iter().map(|about| two.kinds.find(about.identity)).collect();
    let relations: Vec<_> = one.kinds.relations().iter().map(|about| two.kinds.find_relation(about.identity)).collect();
    if (one.len(), one.root()) != (two.len(), two.root()) {
        return false;
    }
    let (mut used_kinds, mut used_relations) = one.used();
    let said = used_kinds.all(|kind| {
        let there = kinds[kind.0 as usize];
        there.is_some_and(|there| one.kinds.same(one.kinds.kind(kind), &two.kinds, two.kinds.kind(there)))
    }) && used_relations.all(|relation| {
        let there = relations[relation.0 as usize];
        there.is_some_and(|there| one.kinds.same(one.kinds.relation(relation), &two.kinds, two.kinds.relation(there)))
    });
    said && one.walk(one.root()).all(|id| {
        two.held(id) == Held::Here
            && kinds[one.kind(id).unwrap().0 as usize] == two.kind(id)
            && one.parent(id) == two.parent(id)
            && one.payload(id) == two.payload(id)
            && one.children(id).eq(two.children(id))
            && one.references(id).len() == two.references(id).len()
            && one.references(id).zip(two.references(id)).all(|(one, two)| {
                (one.target, one.data) == (two.target, two.data) && relations[one.relation.0 as usize] == Some(two.relation)
            })
    })
}
