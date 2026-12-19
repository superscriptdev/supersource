//! What differs between two runs of things: the fewest of one that others took the place of. Bytes, items of a list, words of a
//! text, references and children are all runs.

/// A part of the first run, and the part of the second that stands in its place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub at: usize,
    pub removed: usize,
    pub from: usize,
    pub added: usize,
}

impl Region {
    pub fn end(&self) -> usize {
        self.at + self.removed
    }
}

/// How many things may differ before the search gives up and answers one region. Its time and its memory grow with the square.
const MOST: usize = 600;

/// The regions between a run of `was` things and one of `now`, in order, with something the same between every two.
pub fn regions(was: usize, now: usize, same: &dyn Fn(usize, usize) -> bool) -> Vec<Region> {
    let all = was.min(now);
    let before = (0..all).take_while(|&at| same(at, at)).count();
    let after = (0..all - before).take_while(|&at| same(was - 1 - at, now - 1 - at)).count();
    let (was, now) = (was - before - after, now - before - after);
    if was == 0 && now == 0 {
        return Vec::new();
    }
    let one = vec![Region { at: before, removed: was, from: before, added: now }];
    if was == 0 || now == 0 {
        return one;
    }
    search(was, now, &|a, b| same(before + a, before + b)).map_or(one, |mut found| {
        for region in &mut found {
            region.at += before;
            region.from += before;
        }
        found
    })
}

/// Myers' search: the farthest that `d` removals and additions reach on each diagonal, for `d` from 0 up.
fn search(was: usize, now: usize, same: &dyn Fn(usize, usize) -> bool) -> Option<Vec<Region>> {
    let (was, now) = (was as isize, now as isize);
    let mut farthest = vec![0isize; 2 * MOST + 3];
    let middle = MOST as isize + 1;
    let mut trail: Vec<Vec<isize>> = Vec::new();
    for d in 0..=MOST as isize {
        trail.push(farthest[(middle - d) as usize..=(middle + d) as usize].to_vec());
        for k in (-d..=d).step_by(2) {
            let at = |k: isize| farthest[(middle + k) as usize];
            let mut x = if k == -d || k != d && at(k - 1) < at(k + 1) { at(k + 1) } else { at(k - 1) + 1 };
            while x < was && x - k < now && same(x as usize, (x - k) as usize) {
                x += 1;
            }
            farthest[(middle + k) as usize] = x;
            if x >= was && x - k >= now {
                return Some(back(was, now, &trail));
            }
        }
    }
    None
}

/// Goes back along the way the search came, and puts steps that touch into one region.
fn back(was: isize, now: isize, trail: &[Vec<isize>]) -> Vec<Region> {
    let (mut x, mut y) = (was, now);
    let mut found: Vec<Region> = Vec::new();
    for d in (1..trail.len() as isize).rev() {
        let at = |k: isize| if k.abs() > d { -1 } else { trail[d as usize][(k + d) as usize] };
        let k = x - y;
        let down = k == -d || k != d && at(k - 1) < at(k + 1);
        let before = if down { k + 1 } else { k - 1 };
        let (from_x, from_y) = (at(before), at(before) - before);
        let (removed, added) = (!down as usize, down as usize);
        let (at, from) = (from_x as usize, from_y as usize);
        match found.last_mut() {
            Some(next) if next.at == at + removed && next.from == from + added => {
                (next.at, next.from) = (at, from);
                next.removed += removed;
                next.added += added;
            }
            _ => found.push(Region { at, removed, from, added }),
        }
        (x, y) = (from_x, from_y);
    }
    found.reverse();
    found
}

/// A run made of three: what stands in it, in order, each as a run of one of them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    /// A run of what both came from.
    Was(usize, usize),
    Ours(usize, usize),
    Theirs(usize, usize),
}

/// Puts two changes of one run together. Where both changed the same place ours stands. Answers the run, and how many regions of
/// theirs were left out. `alike` says whether a region of ours put there what one of theirs did.
pub fn together(was: usize, ours: &[Region], theirs: &[Region], alike: &dyn Fn(&Region, &Region) -> bool) -> (Vec<Part>, usize) {
    let (mut parts, mut left_out) = (Vec::new(), 0);
    let (mut ours, mut theirs) = (ours.iter().peekable(), theirs.iter().peekable());
    // How far into the run the parts reach, and where the last region of ours ended, which one of theirs may touch.
    let (mut at, mut ended) = (0, 0);
    loop {
        let (one, two) = (ours.peek().copied(), theirs.peek().copied());
        if let (Some(one), Some(two)) = (one, two)
            && one.at == two.at
            && one.removed == two.removed
            && alike(one, two)
        {
            theirs.next();
            continue;
        }
        let (region, part) = match (one, two) {
            (Some(one), two) if two.is_none_or(|two| one.end() <= two.at) => {
                ours.next();
                ended = one.end();
                (one, Part::Ours(one.from, one.from + one.added))
            }
            (one, Some(two)) if two.at >= ended && one.is_none_or(|one| two.end() <= one.at) => {
                theirs.next();
                (two, Part::Theirs(two.from, two.from + two.added))
            }
            (_, Some(_)) => {
                theirs.next();
                left_out += 1;
                continue;
            }
            _ => break,
        };
        if region.at > at {
            parts.push(Part::Was(at, region.at));
        }
        at = region.end();
        if region.added > 0 {
            parts.push(part);
        }
    }
    if was > at {
        parts.push(Part::Was(at, was));
    }
    (parts, left_out)
}

/// Which of some numbers to leave where they are so the fewest others move: the places of a longest run that rises.
pub fn rising(numbers: &[usize]) -> Vec<usize> {
    // The place whose number ends the best run of each length, and the place before each in its run.
    let mut ends: Vec<usize> = Vec::new();
    let mut before = vec![usize::MAX; numbers.len()];
    for (at, &number) in numbers.iter().enumerate() {
        let length = ends.partition_point(|&end| numbers[end] < number);
        before[at] = if length > 0 { ends[length - 1] } else { usize::MAX };
        if length == ends.len() {
            ends.push(at);
        } else {
            ends[length] = at;
        }
    }
    let mut run = Vec::with_capacity(ends.len());
    let mut at = ends.last().copied().unwrap_or(usize::MAX);
    while at != usize::MAX {
        run.push(at);
        at = before[at];
    }
    run.reverse();
    run
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::chance::Chance;

    fn of(was: &[u8], now: &[u8]) -> Vec<Region> {
        regions(was.len(), now.len(), &|a, b| was[a] == now[b])
    }

    fn put(was: &[u8], now: &[u8], regions: &[Region]) -> Vec<u8> {
        let (mut made, mut at) = (Vec::new(), 0);
        for region in regions {
            made.extend_from_slice(&was[at..region.at]);
            made.extend_from_slice(&now[region.from..region.from + region.added]);
            at = region.end();
        }
        made.extend_from_slice(&was[at..]);
        made
    }

    #[test]
    fn regions_make_the_second_run_of_the_first() {
        let mut chance = Chance::new(4);
        for turn in 0..3_000 {
            let letters = 2 + turn % 5;
            let mut run = |longest| -> Vec<u8> {
                let length = chance.up_to(longest);
                (0..length).map(|_| chance.up_to(letters) as u8).collect()
            };
            let (was, now) = (run(40), run(40));
            let found = of(&was, &now);
            assert_eq!(put(&was, &now, &found), now);
            for two in found.windows(2) {
                assert!(two[0].end() < two[1].at && two[0].from + two[0].added < two[1].from);
            }
        }
        // As few as there can be, against a table of every pair.
        let (was, now) = (b"the quick brown fox", b"a quick brown ox");
        let steps: usize = of(was, now).iter().map(|region| region.removed + region.added).sum();
        assert_eq!(steps, 5);
        // Two runs with nothing in common are one region, found without looking at every pair.
        let (was, now) = (vec![1; 100_000], vec![2; 90_000]);
        assert_eq!(of(&was, &now), [Region { at: 0, removed: 100_000, from: 0, added: 90_000 }]);
    }

    fn both(was: &[u8], ours: &[u8], theirs: &[u8]) -> (String, usize) {
        let (one, two) = (of(was, ours), of(was, theirs));
        let alike = |one: &Region, two: &Region| ours[one.from..][..one.added] == theirs[two.from..][..two.added];
        let (parts, left_out) = together(was.len(), &one, &two, &alike);
        let mut made = Vec::new();
        for part in parts {
            made.extend_from_slice(match part {
                Part::Was(from, to) => &was[from..to],
                Part::Ours(from, to) => &ours[from..to],
                Part::Theirs(from, to) => &theirs[from..to],
            });
        }
        (String::from_utf8(made).unwrap(), left_out)
    }

    #[test]
    fn two_changes_go_together_and_ours_stands_where_they_meet() {
        assert_eq!(both(b"abcdef", b"aXcdef", b"abcdYf"), ("aXcdYf".into(), 0));
        assert_eq!(both(b"abcdef", b"Xabcdef", b"abcdef!"), ("Xabcdef!".into(), 0));
        assert_eq!(both(b"abc", b"abcX", b"abcY"), ("abcXY".into(), 0));
        assert_eq!(both(b"abc", b"abcX", b"abcX"), ("abcX".into(), 0));
        assert_eq!(both(b"abcdef", b"abXYef", b"abcZef"), ("abXYef".into(), 1));
        assert_eq!(both(b"abcdef", b"af", b"abcZdef"), ("af".into(), 1));
        assert_eq!(both(b"abcdef", b"abcZdef", b"af"), ("abcZdef".into(), 1));
        assert_eq!(both(b"abcdef", b"", b"abcdef"), ("".into(), 0));
    }

    #[test]
    fn the_fewest_move() {
        assert_eq!(rising(&[0, 1, 2, 3]), [0, 1, 2, 3]);
        assert_eq!(rising(&[3, 0, 1, 2]), [1, 2, 3]);
        assert_eq!(rising(&[5, 1, 4, 2, 3]), [1, 3, 4]);
        assert!(rising(&[]).is_empty());
    }
}
