// SPDX-License-Identifier: Apache-2.0
//! Curves chained at the joints where their ends meet.
//!
//! The caller names the joint of each curve end: a stored record where the
//! source has one, else a point that near ends share.

/// One curve of a chain, by its position among the curves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// The position of the curve.
    pub curve: usize,
    /// Whether the chain runs the curve from its end to its start.
    pub reversed: bool,
}

/// A connected part of a set of curves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Chain {
    /// Each joint joins two ends. The first curve of the part is the first
    /// link and runs forward.
    Closed(Vec<Link>),
    /// As [`Chain::Closed`], but two joints have one end. The chain runs from
    /// the lesser of the two to the greater.
    Open(Vec<Link>),
    /// A joint joins more than two ends. The curves are in ascending order.
    Branched(Vec<usize>),
}

/// The closed loops of a set of curves and the curves that are in none.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Loops {
    /// The loops, as [`Chain::Closed`] states them.
    pub closed: Vec<Vec<Link>>,
    /// The curves, in ascending order, that go when each curve with a free
    /// end is removed until none has one.
    pub loose: Vec<usize>,
    /// The parts of the other curves in which a joint joins more than two
    /// ends, each with its curves in ascending order.
    pub branched: Vec<Vec<usize>>,
}

/// The connected parts of the curves whose ends lie at the joints `ends`, in
/// the order of their first curves.
pub fn chains<K: Ord>(ends: &[[K; 2]]) -> Vec<Chain> {
    Joints::new(ends).chains(&vec![true; ends.len()])
}

/// The closed loops of the curves whose ends lie at the joints `ends`, in the
/// order of their first curves. A curve with a free end does not branch the
/// loop that it hangs on.
pub fn loops<K: Ord>(ends: &[[K; 2]]) -> Loops {
    let mut joints = Joints::new(ends);
    let held = joints.remove_loose();
    let mut found = Loops {
        loose: (0..ends.len()).filter(|curve| !held[*curve]).collect(),
        ..Loops::default()
    };
    for chain in joints.chains(&held) {
        match chain {
            Chain::Closed(links) => found.closed.push(links),
            Chain::Branched(curves) => found.branched.push(curves),
            Chain::Open(_) => {}
        }
    }
    found
}

/// The one open or closed path that a set of curves makes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Path {
    /// The curves in the order of the path.
    pub links: Vec<Link>,
    /// Whether the path ends where it starts.
    pub closed: bool,
}

impl Path {
    /// Whether the curves state where the path starts and which way it runs:
    /// it has free ends, and each curve runs forward.
    pub fn stated(&self) -> bool {
        !self.closed && self.links.iter().all(|link| !link.reversed)
    }
}

/// The path of all the curves whose ends lie at the joints `ends`, or `None`
/// where they part or branch.
///
/// The path runs the way in which more of its curves run forward. Where both
/// ways are equal, an open path starts at the end whose curve has the lesser
/// `key`. A closed path starts with the curve of the least `key`, which runs
/// forward where both ways are equal.
pub fn path<K: Ord, O: Ord>(ends: &[[K; 2]], key: impl Fn(usize) -> O) -> Option<Path> {
    let mut found = chains(ends);
    let (mut links, closed) = match (found.pop()?, found.is_empty()) {
        (Chain::Open(links), true) => (links, false),
        (Chain::Closed(links), true) => (begun_by_least(links, &key), true),
        _ => return None,
    };
    let backward = links.iter().filter(|link| link.reversed).count();
    let forward = links.len() - backward;
    let last_is_less = || {
        let [first, last] = [links.first(), links.last()].map(|link| link.map(|at| key(at.curve)));
        !closed && last < first
    };
    if forward < backward || (forward == backward && last_is_less()) {
        turn(&mut links);
        if closed {
            links.rotate_right(1);
        }
    }
    Some(Path { links, closed })
}

/// The same chain run the other way, from its last curve to its first.
pub fn turn(links: &mut [Link]) {
    links.reverse();
    for link in links {
        link.reversed = !link.reversed;
    }
}

/// A closed chain begun by the curve with the least `key`, which runs forward.
pub fn begun_by_least<K: Ord>(mut links: Vec<Link>, key: impl Fn(usize) -> K) -> Vec<Link> {
    let least = (0..links.len()).min_by_key(|at| key(links[*at].curve));
    links.rotate_left(least.unwrap_or(0));
    if links.first().is_some_and(|link| link.reversed) {
        turn(&mut links);
        links.rotate_right(1);
    }
    links
}

/// Whether a closed chain can bound an area: two lines between the same two
/// joints, or a line back to its start, bound none.
pub fn bounds_area(links: &[Link], is_line: impl Fn(usize) -> bool) -> bool {
    links.len() > 2 || links.iter().any(|link| !is_line(link.curve))
}

/// The joints of a set of curves, numbered in ascending order.
struct Joints {
    /// The joints of the start and the end of each curve.
    of: Vec<[usize; 2]>,
    /// The curve of each end at each joint.
    at: Vec<Vec<usize>>,
}

impl Joints {
    fn new<K: Ord>(ends: &[[K; 2]]) -> Self {
        let mut keys = ends.iter().flatten().collect::<Vec<_>>();
        keys.sort_unstable();
        keys.dedup();
        let mut at = vec![Vec::new(); keys.len()];
        let of = ends
            .iter()
            .enumerate()
            .map(|(curve, ends)| {
                ends.each_ref().map(|end| {
                    let joint = keys.partition_point(|key| *key < end);
                    at[joint].push(curve);
                    joint
                })
            })
            .collect();
        Self { of, at }
    }

    /// Removes each curve with a free end until none has one, and tells which
    /// curves are left.
    fn remove_loose(&mut self) -> Vec<bool> {
        let mut held = vec![true; self.of.len()];
        let mut count = self.at.iter().map(Vec::len).collect::<Vec<_>>();
        let mut open = (0..self.at.len()).collect::<Vec<_>>();
        while let Some(joint) = open.pop() {
            if count[joint] != 1 {
                continue;
            }
            for curve in &self.at[joint] {
                if std::mem::replace(&mut held[*curve], false) {
                    for end in self.of[*curve] {
                        count[end] -= 1;
                        open.push(end);
                    }
                }
            }
        }
        for curves in &mut self.at {
            curves.retain(|curve| held[*curve]);
        }
        held
    }

    /// The connected parts of the curves that `held` marks.
    fn chains(&self, held: &[bool]) -> Vec<Chain> {
        let mut left = held.to_vec();
        let mut reached = vec![false; self.at.len()];
        let mut found = Vec::new();
        for first in 0..left.len() {
            if !std::mem::replace(&mut left[first], false) {
                continue;
            }
            let mut part = vec![first];
            let mut joints = Vec::new();
            let mut next = 0;
            while let Some(&curve) = part.get(next) {
                next += 1;
                for joint in self.of[curve] {
                    if !std::mem::replace(&mut reached[joint], true) {
                        joints.push(joint);
                        part.extend(
                            self.at[joint]
                                .iter()
                                .filter(|other| std::mem::replace(&mut left[**other], false)),
                        );
                    }
                }
            }
            let free = joints.iter().copied().filter(|at| self.at[*at].len() == 1);
            found.push(if joints.iter().any(|at| self.at[*at].len() > 2) {
                part.sort_unstable();
                Chain::Branched(part)
            } else if let Some(start) = free.min() {
                Chain::Open(self.walk(self.at[start][0], start, part.len()))
            } else {
                Chain::Closed(self.walk(first, self.of[first][0], part.len()))
            });
        }
        found
    }

    /// The `count` links from `curve` on, which is entered at `joint`, where
    /// no joint joins more than two ends.
    fn walk(&self, mut curve: usize, mut joint: usize, count: usize) -> Vec<Link> {
        let mut links = Vec::with_capacity(count);
        while links.len() < count {
            let reversed = self.of[curve][0] != joint;
            links.push(Link { curve, reversed });
            joint = self.of[curve][usize::from(!reversed)];
            let other = self.at[joint].iter().find(|other| **other != curve);
            curve = other.copied().unwrap_or(curve);
        }
        links
    }
}

#[cfg(test)]
mod tests;
