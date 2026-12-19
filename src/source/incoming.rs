//! What points at each node. It is worked out from the source's references in one pass, and says whether the source changed since.

use super::{NO_ROW, Source};
use crate::Id;

pub struct Incoming {
    /// Where the references at each row begin, with one more at the end.
    starts: Vec<u32>,
    /// The row that holds each reference, and which of its references it is.
    from: Vec<(u32, u32)>,
    /// References whose node is not here, by the id they name.
    elsewhere: Vec<(Id, u32, u32)>,
    clock: u32,
}

impl Incoming {
    pub fn of(source: &Source) -> Incoming {
        let mut starts = vec![0u32; source.rows.len() + 1];
        let mut elsewhere = Vec::new();
        // Each target's row is looked up once and kept, since finding it is most of the work.
        let mut targets = Vec::with_capacity(source.links.len());
        for row in 0..source.rows.len() as u32 {
            if source.ids[row as usize].is_none() {
                continue;
            }
            for (place, link) in source.link_run(row).iter().enumerate() {
                match source.row(link.target) {
                    NO_ROW if link.target.is_none() => {}
                    NO_ROW => elsewhere.push((link.target, row, place as u32)),
                    target => {
                        starts[target as usize + 1] += 1;
                        targets.push((target, row, place as u32));
                    }
                }
            }
        }
        (1..starts.len()).for_each(|at| starts[at] += starts[at - 1]);
        let mut next = starts.clone();
        let mut from = vec![(0, 0); targets.len()];
        for (target, row, place) in targets {
            let at = &mut next[target as usize];
            from[*at as usize] = (row, place);
            *at += 1;
        }
        elsewhere.sort_unstable();
        Incoming { starts, from, elsewhere, clock: source.clock }
    }

    /// Whether the source is as it was when this was made.
    pub fn is_fresh(&self, source: &Source) -> bool {
        self.clock == source.clock && self.starts.len() == source.rows.len() + 1
    }

    /// The nodes that point at `id`, and which of their references does.
    pub fn at<'a>(&'a self, source: &'a Source, id: Id) -> impl Iterator<Item = (Id, usize)> + 'a {
        let row = source.row(id);
        let run = if row == NO_ROW { 0..0 } else { self.starts[row as usize] as usize..self.starts[row as usize + 1] as usize };
        let first = self.elsewhere.partition_point(|&(target, ..)| target < id);
        let gone =
            self.elsewhere[first..].iter().take_while(move |&&(target, ..)| target == id).map(|&(_, row, place)| (row, place));
        self.from[run].iter().copied().chain(gone).map(|(row, place)| (source.ids[row as usize], place as usize))
    }
}
