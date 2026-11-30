// SPDX-License-Identifier: Apache-2.0
//! Row 5 of the rule: the loops of the region that a sketch's curves bound,
//! in the order the profile records store them (f3d.md §3.1, "Side-face
//! walk", "Walk of a loop of lines" and "Profile with circular holes").

use cadmpeg_ir::design::options::ProfileRef;
use cadmpeg_ir::design::regions::{Arrangement, FaceUse};

use super::super::sketch::{CurveGeometry, Entity, PlannedSketch};

/// One entry of the profile loop: a curve of the planned sketch, and whether
/// the ring runs it from its end point to its start point.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::writer::generate::design) struct LoopEntry {
    pub(in crate::writer::generate::design) curve: usize,
    pub(in crate::writer::generate::design) reversed: bool,
}

impl LoopEntry {
    /// The entry's traversal flag: `1` when the ring runs the curve from
    /// its end point (f3d.md §3.1, "Side-face walk"). The loop entry and
    /// the sketch links of its side face's start-cap edges store it.
    pub(in crate::writer::generate::design) fn traversal_flag(self) -> u32 {
        u32::from(self.reversed)
    }
}

/// One loop of the profile region: its entries in run order, and whether it
/// is the region's exterior loop (f3d.md §3.1, "Profile with circular
/// holes").
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::writer::generate::design) struct ProfileLoop {
    pub(in crate::writer::generate::design) exterior: bool,
    pub(in crate::writer::generate::design) entries: Vec<LoopEntry>,
}

/// The region that a profile takes of its sketch.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::writer::generate::design) struct ProfileRegion {
    /// Its loops in stored order.
    pub(in crate::writer::generate::design) loops: Vec<ProfileLoop>,
    /// Whether a written curve of the sketch that bounds nothing runs inside
    /// it (f3d-open-items.md DR-654).
    pub(in crate::writer::generate::design) open_curve: bool,
}

const NOT_CLOSED: &str = "its profile is not closed";
const SEVERAL_REGIONS: &str = "its profile has several regions";
const DIVIDED: &str = "other curves of its sketch divide its profile";
const LOOPS_MEET: &str = "loops of its profile meet";
const DRAWN_TWICE: &str = "its sketch draws a curve of its profile twice";
const PIECE: &str = "its profile holds a piece of a sketch curve";
const CURVE_NOT_WRITTEN: &str = "a curve of its profile is not written";
const ARC_ENDS_MEET: &str = "an arc of its profile has coincident ends";

/// The entries of the counterclockwise exterior loop or the clockwise hole
/// loop, from the curve of the lowest side token of the loop's range ("Walk
/// of a loop of lines"). `C` is the loop curve of the largest record index,
/// the curve written last; a loop that holds an arc takes the same rule,
/// which f3d-open-items.md DR-883 leaves open.
fn walk(mut entries: Vec<LoopEntry>, hole: bool) -> Vec<LoopEntry> {
    let count = entries.len();
    let Some((position, last)) = entries
        .iter()
        .enumerate()
        .max_by_key(|(_, entry)| entry.curve)
        .map(|(position, entry)| (position, *entry))
    else {
        return entries;
    };
    let first = match (hole, last.reversed) {
        (false, false) | (true, true) => position,
        (false, true) => (position + 1) % count,
        (true, false) => (position + count - 1) % count,
    };
    entries.rotate_left(first);
    entries
}

/// The loop of a ring of a face of the sketch: each use is a whole curve
/// that the sketch item writes.
fn ring(
    sketch: &PlannedSketch<'_>,
    uses: &[FaceUse],
    hole: bool,
) -> Result<ProfileLoop, &'static str> {
    let entries = uses
        .iter()
        .map(|usage| {
            if usage.doubled {
                return Err(DRAWN_TWICE);
            }
            if usage.fragment.is_some() {
                return Err(PIECE);
            }
            match sketch.entities.get(&usage.entity) {
                Some(Entity::Curve(curve)) => Ok(LoopEntry {
                    curve: *curve,
                    reversed: usage.reversed,
                }),
                Some(Entity::Point(_) | Entity::Origin) | None => Err(CURVE_NOT_WRITTEN),
            }
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let [entry] = entries.as_slice() {
        if matches!(
            sketch.curves[entry.curve].geometry,
            CurveGeometry::Arc { .. }
        ) {
            return Err(ARC_ENDS_MEET);
        }
    }
    Ok(ProfileLoop {
        exterior: !hole,
        entries: walk(entries, hole),
    })
}

/// The one region that the profile `selection` takes of
/// `sketch`, whose curves are arranged in `arrangement`. The region is one
/// face of the arrangement, its boundary whole curves, and no two of its
/// loops meet. The exterior loop comes first, counterclockwise from the
/// curve of side token `3`; one circle is one entry. Each hole runs
/// clockwise from the curve of its lowest token, a hole circle against its
/// direction, and the holes follow in the order of the first curve of each.
/// No loop lists a curve that bounds nothing.
pub(in crate::writer::generate::design) fn profile(
    sketch: &PlannedSketch<'_>,
    arrangement: &Arrangement,
    selection: &ProfileRef,
) -> Result<ProfileRegion, &'static str> {
    let faces = arrangement.faces()?.faces();
    let regions = arrangement.taken(selection)?;
    let region = match regions.as_slice() {
        [] => return Err(NOT_CLOSED),
        [region] => region,
        _ => return Err(SEVERAL_REGIONS),
    };
    let mut taken = region.iter().filter_map(|face| faces.get(*face));
    let (Some(face), None) = (taken.next(), taken.next()) else {
        return Err(DIVIDED);
    };
    if face.pinched {
        return Err(LOOPS_MEET);
    }
    let exterior = ring(sketch, &face.outer, false)?;
    let mut holes = face
        .holes
        .iter()
        .map(|hole| ring(sketch, hole, true))
        .collect::<Result<Vec<_>, _>>()?;
    holes.sort_by_key(|hole| hole.entries.iter().map(|entry| entry.curve).min());
    Ok(ProfileRegion {
        loops: std::iter::once(exterior).chain(holes).collect(),
        open_curve: face
            .open
            .iter()
            .any(|curve| matches!(sketch.entities.get(curve), Some(Entity::Curve(_)))),
    })
}
