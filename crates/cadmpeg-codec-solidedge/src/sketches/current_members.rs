// SPDX-License-Identifier: Apache-2.0
//! The second member table of a profile-2d object (§5.1), which holds the
//! current member list, and the trailing third list of detached dimensions.

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;

use super::WORD;
use crate::layout::{
    profile_2d, profile_2d_current_members as current, profile_2d_trailing_relations as trailing,
};
use crate::psm::Object;

/// Distance in millimetres within which two curve ends are one point.
pub(crate) const EPS_ENDPOINT: f64 = 1e-6;
/// First-table sentinel marking a reference or mirror line paired in table 2.
pub(super) const REFERENCE_LINE_MEMBER: u32 = 0xFFFF_FFFE;
/// Trailer following the third member list: `u32` `1` and the 16-byte class
/// identifier (§5.1).
const TRAILING_LIST_MARKER: [u8; 20] = [
    0x01, 0x00, 0x00, 0x00, 0x40, 0x11, 0x7d, 0xba, 0x44, 0x76, 0x1b, 0x10, 0xac, 0x07, 0x08, 0x00,
    0x36, 0x01, 0xb1, 0x4e,
];

/// The resolved member tables of a profile-2d object (§5.1).
pub(super) struct MemberTables {
    /// Current members: table 2 when present, otherwise table 1.
    pub(super) members: Vec<u32>,
    /// First table when table 2 is present, paired by index with `members`.
    pub(super) first: Vec<u32>,
    /// Detached non-curve entries from the third counted list after table 2.
    pub(super) extra_relations: Vec<u32>,
    /// Whether the object holds a valid second member table.
    pub(super) has_second: bool,
}

/// Parse the second member table after `first_len` entries of table 1,
/// returning its entries and the object offset immediately after it.
fn second_table(list: &Object<'_>, first_len: usize) -> Option<(Vec<u32>, usize)> {
    let base = profile_2d::FIRST_MEMBER.checked_add(first_len.checked_mul(WORD)?)?;
    let bytes = list.bytes.get(base..)?;
    let class = bytes.get(current::CLASS..current::COUNT)?;
    if bytes.get(current::MARKER).copied() != Some(current::MARKER_VALUE)
        || class != current::CLASS_VALUE
    {
        return None;
    }
    let raw_count = View::u32_le_at(bytes, current::COUNT)?;
    let remaining = bytes.len().checked_sub(current::FIRST_MEMBER)?;
    let count = bounded_len(u64::from(raw_count), WORD, remaining)?;
    let mut ids = Vec::with_capacity(count);
    for index in 0..count {
        ids.push(View::u32_le_at(
            bytes,
            current::FIRST_MEMBER.checked_add(index.checked_mul(WORD)?)?,
        )?);
    }
    let end = base
        .checked_add(current::FIRST_MEMBER)?
        .checked_add(count.checked_mul(WORD)?)?;
    Some((ids, end))
}

/// Parse the counted list of detached dimension entries immediately after the
/// second member table when the §5.1 trailer matches.
fn trailing_relations(list: &Object<'_>, after_second: usize) -> Vec<u32> {
    let Some(bytes) = list.bytes.get(after_second..) else {
        return Vec::new();
    };
    let Some(raw_count) = View::u32_le_at(bytes, trailing::COUNT) else {
        return Vec::new();
    };
    let Some(remaining) = bytes.len().checked_sub(trailing::FIRST_MEMBER) else {
        return Vec::new();
    };
    let Some(count) = bounded_len(u64::from(raw_count), WORD, remaining) else {
        return Vec::new();
    };
    let Some(end) = count
        .checked_mul(WORD)
        .and_then(|span| trailing::FIRST_MEMBER.checked_add(span))
    else {
        return Vec::new();
    };
    let Some(after) = bytes.get(end..) else {
        return Vec::new();
    };
    let trailer = if after.get(..WORD) == Some(&[0, 0, 0, 0]) {
        after.get(WORD..)
    } else {
        Some(after)
    };
    if trailer.and_then(|rest| rest.get(..TRAILING_LIST_MARKER.len()))
        != Some(&TRAILING_LIST_MARKER[..])
    {
        return Vec::new();
    }
    let mut ids = Vec::with_capacity(count);
    for index in 0..count {
        if let Some(id) = View::u32_le_at(bytes, trailing::FIRST_MEMBER + index * WORD) {
            ids.push(id);
        } else {
            return Vec::new();
        }
    }
    ids
}

/// Read the active member list of `list`, preferring table 2 when valid and
/// falling back to `first` otherwise.
pub(super) fn read_tables(list: &Object<'_>, first: Vec<u32>) -> MemberTables {
    if let Some((second, after_second)) = second_table(list, first.len()) {
        let extra_relations = trailing_relations(list, after_second);
        MemberTables {
            members: second,
            first,
            extra_relations,
            has_second: true,
        }
    } else {
        MemberTables {
            members: first,
            first: Vec::new(),
            extra_relations: Vec::new(),
            has_second: false,
        }
    }
}

/// The stored start and end of a curve that has them. `Ok(None)` is a curve
/// with no end, and an error a curve whose ends are not known.
pub(crate) fn curve_ends(curve: &PlanarCurve) -> Result<Option<[(f64, f64); 2]>, ()> {
    match curve {
        PlanarCurve::Point(_)
        | PlanarCurve::Circle { .. }
        | PlanarCurve::Ellipse { range: None, .. } => Ok(None),
        PlanarCurve::Line { start, end } => {
            let (a, b) = (start.get(), end.get());
            Ok(Some([(a.u, a.v), (b.u, b.v)]))
        }
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            let (c, r) = (center.get(), radius.get());
            let at = |angle: f64| (c.u + r * angle.cos(), c.v + r * angle.sin());
            Ok(Some([at(start.get()), at(end.get())]))
        }
        PlanarCurve::Ellipse {
            center,
            major,
            radii: [first, second],
            range: Some(range),
        } => {
            let (c, [x, y]) = (center.get(), major.get());
            Ok(Some(range.map(|angle| {
                let along = first.get() * angle.get().cos();
                let across = second.get() * angle.get().sin();
                (c.u + along * x - across * y, c.v + along * y + across * x)
            })))
        }
        PlanarCurve::Nurbs(spline) => {
            // The reader takes the order from the first knot, so the start is
            // clamped. The end pole is the curve end only for a clamped end.
            let knots = spline.knots();
            let poles = spline.pole_rows().raw_points();
            let (Some(first), Some(last)) = (poles.first(), poles.last()) else {
                return Err(());
            };
            if knots.get(poles.len()) != knots.last() {
                return Err(());
            }
            Ok(Some([(first.u, first.v), (last.u, last.v)]))
        }
        _ => Err(()),
    }
}

/// Whether the line `curve` runs between two ends of `curves` that meet no
/// other end. A line of `curves` between the same ends encloses no region with
/// it.
pub(super) fn joins_free_ends(curves: &[(u32, PlanarCurve)], curve: &PlanarCurve) -> bool {
    let near = |a: (f64, f64), b: (f64, f64)| (a.0 - b.0).hypot(a.1 - b.1) <= EPS_ENDPOINT;
    let Ok(Some([start, end])) = curve_ends(curve) else {
        return false;
    };
    let mut others = Vec::new();
    for (_, other) in curves {
        let Ok(ends) = curve_ends(other) else {
            return false;
        };
        if let (PlanarCurve::Line { .. }, Some([a, b])) = (other, ends) {
            if (near(start, a) && near(end, b)) || (near(start, b) && near(end, a)) {
                return false;
            }
        }
        others.extend(ends.into_iter().flatten());
    }
    let free = |point| others.iter().filter(|other| near(point, **other)).count() == 1;
    !near(start, end) && free(start) && free(end)
}
