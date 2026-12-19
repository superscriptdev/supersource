//! Where a source is cut into blocks. The cut follows from the nodes alone, so two programs that save one state write the same
//! blocks (`FORMAT.md`, "Cutting a source into blocks").

use crate::source::{CHUNK, NO_ROW, Payload, Source};

/// The most a block weighs, unless one node alone weighs more.
pub const MOST: u64 = 1 << 16;
/// What a group weighs before it may end at a child whose id says so.
const LEAST: u64 = MOST / 4;

/// One block: children of one open node that follow each other, each with everything under it that is not under an open node.
pub struct Group {
    /// The row they lie under, or `NO_ROW` for the root's group.
    pub parent: u32,
    pub tops: Vec<u32>,
}

pub struct Cut {
    /// In the order of the index.
    pub groups: Vec<Group>,
    /// Whether each row's children lie in blocks of their own.
    pub open: Vec<bool>,
    /// What each row counts in its group: itself when it is open, and otherwise itself and everything under it.
    pub weight: Vec<u64>,
    /// Every row, each before its children, with each row's place there and how many are under it, itself counted.
    pub order: Vec<u32>,
    place: Vec<u32>,
    under: Vec<u32>,
}

/// Whether an id ends a group or a page before it, where one may end.
pub fn ends(id: crate::Id) -> bool {
    id.number().wrapping_mul(0x9E37_79B9_7F4A_7C15) < 1 << 61
}

/// What a node weighs without what is under it.
pub fn weight(source: &Source, row: u32) -> u64 {
    let links = source.link_run(row);
    let data: usize = links.iter().map(|link| source.data_of(link).len()).sum();
    let payload = match source.payload_at(row) {
        Payload::Small(bytes) => bytes.len() as u64,
        Payload::Large(large) => 32 * large.len().div_ceil(CHUNK as u64),
    };
    16 + 8 * links.len() as u64 + data as u64 + payload
}

pub fn cut(source: &Source) -> Cut {
    let rows = source.rows.len();
    let root = source.row(source.root);
    let order = if root == NO_ROW { Vec::new() } else { source.rows_under(root) };
    let mut cut = Cut {
        groups: Vec::new(),
        open: vec![false; rows],
        weight: vec![0; rows],
        order,
        place: vec![0; rows],
        under: vec![1; rows],
    };
    if root == NO_ROW {
        return cut;
    }
    // What each weighs with all that is under it, whether or not it is open.
    let mut whole = vec![0u64; rows];
    for at in (0..cut.order.len()).rev() {
        let row = cut.order[at];
        cut.place[row as usize] = at as u32;
        let own = if source.is_apart(row) { source.unread.tops[&row].1 } else { weight(source, row) };
        let all = whole[row as usize] + own;
        // A chunk that is not read yet and has children here is open, since the index gave it them.
        let open = source.rows[row as usize].children > 0 && all > MOST;
        whole[row as usize] = all;
        cut.open[row as usize] = open;
        cut.weight[row as usize] = if open { own } else { all };
        let parent = source.rows[row as usize].parent;
        if parent != NO_ROW {
            whole[parent as usize] += all;
            cut.under[parent as usize] += cut.under[row as usize];
        }
    }

    // The groups of each open node on the way down. What lies under a group comes before the group after it.
    cut.groups.push(Group { parent: NO_ROW, tops: vec![root] });
    let mut left: Vec<std::vec::IntoIter<Group>> = Vec::new();
    if cut.open[root as usize] {
        left.push(cut.groups_of(source, root).into_iter());
    }
    while let Some(groups) = left.last_mut() {
        let Some(group) = groups.next() else {
            left.pop();
            continue;
        };
        let open: Vec<u32> = group.tops.iter().copied().filter(|&top| cut.open[top as usize]).collect();
        cut.groups.push(group);
        for &row in open.iter().rev() {
            left.push(cut.groups_of(source, row).into_iter());
        }
    }
    cut
}

impl Cut {
    /// The rows that lie in a block with a top: itself alone when it is open, and otherwise everything under it too.
    pub fn in_block(&self, top: u32) -> &[u32] {
        let count = if self.open[top as usize] { 1 } else { self.under[top as usize] };
        &self.order[self.place[top as usize] as usize..][..count as usize]
    }

    fn groups_of(&self, source: &Source, parent: u32) -> Vec<Group> {
        let mut groups = Vec::new();
        let (mut tops, mut held) = (Vec::new(), 0);
        for &child in source.child_rows(parent) {
            let weight = self.weight[child as usize];
            if !tops.is_empty() && (held + weight > MOST || held >= LEAST && ends(source.ids[child as usize])) {
                groups.push(Group { parent, tops: std::mem::take(&mut tops) });
                held = 0;
            }
            tops.push(child);
            held += weight;
        }
        groups.push(Group { parent, tops });
        groups
    }
}
