//! Taking what one source knows of its kinds into another, so their nodes can stand side by side.

use super::shape::{Shape, Type, reached};
use super::{About, Kind, Kinds, Reads, Relation};
use std::collections::{HashMap, HashSet};

/// Where each kind and relation of one source is in another.
#[derive(Clone, Debug, Default)]
pub struct Adopted {
    pub kinds: Vec<Kind>,
    pub relations: Vec<Relation>,
}

impl Kinds {
    /// Learns every kind and relation of another source. One that is here already keeps what is said of it here.
    pub fn adopt(&mut self, from: &Kinds) -> Adopted {
        let kinds = from.kinds().iter().map(|about| self.adopt_kind(from, about)).collect();
        let relations = from.relations().iter().map(|about| self.adopt_relation(from, about)).collect();
        Adopted { kinds, relations }
    }

    pub fn adopt_kind(&mut self, from: &Kinds, about: &About) -> Kind {
        if let Some(kind) = self.find(about.identity) {
            return kind;
        }
        let reads = self.adopt_reads(from, about.reads);
        let kind = self.use_kind(about.identity, &about.name);
        self.describe(kind, about.facts, reads);
        kind
    }

    pub fn adopt_relation(&mut self, from: &Kinds, about: &About) -> Relation {
        if let Some(relation) = self.find_relation(about.identity) {
            return relation;
        }
        let reads = self.adopt_reads(from, about.reads);
        let relation = self.use_relation(about.identity, &about.name);
        self.describe_relation(relation, reads);
        relation
    }

    /// What another source says of one, with its shape in this list.
    pub fn adopt_about(&mut self, from: &Kinds, about: &About) -> About {
        About { reads: self.adopt_reads(from, about.reads), ..about.clone() }
    }

    pub(crate) fn adopt_reads(&mut self, from: &Kinds, reads: Reads) -> Reads {
        let Reads::Shape(top) = reads else { return reads };
        // Each shape it reaches is the same as one here, or is added after them all. One that names itself through a list names
        // the place it gets.
        let mut place: HashMap<u32, u32> = HashMap::new();
        let mut new = Vec::new();
        for at in reached(&from.shapes, top) {
            let same = (0..self.shapes.len() as u32).find(|&here| {
                self.layouts[here as usize] == from.layouts[at as usize]
                    && same_shape(&self.shapes, here, &from.shapes, at, &mut HashSet::new())
            });
            place.insert(at, same.unwrap_or((self.shapes.len() + new.len()) as u32));
            if same.is_none() {
                new.push(at);
            }
        }
        for at in new {
            let mut shape = from.shapes[at as usize].clone();
            shape.each_shape(&mut |at| *at = place[at]);
            self.layouts.push(super::shape::layout(&shape, &self.layouts));
            self.shapes.push(shape);
        }
        Reads::Shape(place[&top])
    }

    /// Whether two sources say the same of a kind or of a relation, what it is called included.
    pub fn same(&self, one: &About, other: &Kinds, two: &About) -> bool {
        one.identity == two.identity
            && one.name == two.name
            && one.facts == two.facts
            && match (one.reads, two.reads) {
                (Reads::Shape(one), Reads::Shape(two)) => same_shape(&self.shapes, one, &other.shapes, two, &mut HashSet::new()),
                (one, two) => one == two,
            }
    }
}

/// Whether two shapes say the same, and those they name. A pair met again on the way down is taken to be the same, since it is
/// being looked at already.
fn same_shape(here: &[Shape], one: u32, there: &[Shape], two: u32, met: &mut HashSet<(u32, u32)>) -> bool {
    if !met.insert((one, two)) {
        return true;
    }
    let mut same = |one: u32, two: u32| same_shape(here, one, there, two, met);
    match (&here[one as usize], &there[two as usize]) {
        (Shape::Record(one), Shape::Record(two)) => {
            let alike = (&one.identity, &one.name, one.atomic, one.partial, one.size, one.align)
                == (&two.identity, &two.name, two.atomic, two.partial, two.size, two.align);
            alike
                && one.fields.len() == two.fields.len()
                && one.fields.iter().zip(&two.fields).all(|(one, two)| {
                    let alike = (&one.identity, &one.name, one.offset, one.count, one.body, one.apart, &one.says)
                        == (&two.identity, &two.name, two.offset, two.count, two.body, two.apart, &two.says);
                    alike && same_type(&one.holds, &two.holds, &mut same)
                })
        }
        (Shape::Enum(one), Shape::Enum(two)) => {
            let alike = (&one.identity, &one.name, one.tag, one.size, one.align, one.room)
                == (&two.identity, &two.name, two.tag, two.size, two.align, two.room);
            alike
                && one.cases.len() == two.cases.len()
                && one.cases.iter().zip(&two.cases).all(|(one, two)| {
                    let alike = (&one.identity, &one.name, one.value) == (&two.identity, &two.name, two.value);
                    alike
                        && match (one.record, two.record) {
                            (Some(one), Some(two)) => same(one, two),
                            (None, None) => true,
                            _ => false,
                        }
                })
        }
        _ => false,
    }
}

fn same_type(one: &Type, two: &Type, same: &mut impl FnMut(u32, u32) -> bool) -> bool {
    match (one, two) {
        (Type::Shape(one), Type::Shape(two)) => same(*one, *two),
        (Type::List(one), Type::List(two)) => same_type(one, two, same),
        (one, two) => one == two,
    }
}

#[cfg(test)]
mod tests {
    use crate::SourceId;
    use crate::kinds::shape::{Field, Number, Record, Shape, Type};
    use crate::kinds::{Identity, Kinds, Reads};

    /// A tree whose nodes hold a point and a list of trees, with `before` shapes ahead of it.
    fn made(before: usize) -> Kinds {
        let mut kinds = Kinds::default();
        let number = |at| Field::new("v", Type::Number(Number::I32), at);
        for size in 0..before as u64 {
            kinds
                .add_shape(Shape::Record(Record { size: size + 4, align: 4, fields: vec![number(0)], ..Record::default() }))
                .unwrap();
        }
        let point = Record { name: "Point".into(), size: 8, align: 4, fields: vec![number(0), number(4)], ..Record::default() };
        let point = kinds.add_shape(Shape::Record(point)).unwrap();
        let branches = Field::new("branches", Type::List(Box::new(Type::Shape(point + 1))), 0);
        let fields = vec![Field::new("at", Type::Shape(point), 0), branches];
        let tree = kinds.add_shape(Shape::Record(Record { name: "Tree".into(), size: 8, align: 4, fields, ..Record::default() }));
        let kind = kinds.use_kind(Identity::new(SourceId([1; 16]), 7), "tree");
        kinds.describe(kind, 8, Reads::Shape(tree.unwrap()));
        kinds
    }

    #[test]
    fn a_shape_that_is_here_is_not_taken_twice_also_when_it_names_itself() {
        let (mut here, there) = (made(3), made(0));
        let before = here.shapes().len();
        let reads = here.adopt_reads(&there, there.kinds()[0].reads);
        assert_eq!((reads, here.shapes().len()), (here.kinds()[0].reads, before));
        assert!(here.same(&here.kinds()[0], &there, &there.kinds()[0]));

        let mut empty = Kinds::default();
        empty.adopt(&here);
        assert_eq!(empty.shapes().len(), 2);
        assert!(empty.same(&empty.kinds()[0], &there, &there.kinds()[0]));
        assert_eq!(empty.layout(&empty.kinds()[0]), there.layout(&there.kinds()[0]));
    }
}
