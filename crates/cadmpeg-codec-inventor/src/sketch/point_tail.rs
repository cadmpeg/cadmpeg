// SPDX-License-Identifier: Apache-2.0
//! State-dependent point association tails.

use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

use super::{PmDcSketchEntityKind, PmDcSketchEntityPayload, PointTail};
use crate::loss::InventorLossCode;
use crate::pmdc::{reference_list, Cursor, PmDcContentHeader, PmDcReference};

/// The segment major version whose point tails store the paired association
/// form and the link-reference list.
const LINKED_POINT_TAIL_FIRST_MAJOR: u8 = 24;

#[derive(Deserialize)]
pub(super) struct SketchEntityWire {
    save_version_major: u8,
    header: PmDcContentHeader,
    entity_flags: u32,
    sketch: PmDcReference,
    kind: PmDcSketchEntityKind,
}

impl TryFrom<SketchEntityWire> for PmDcSketchEntityPayload {
    type Error = &'static str;

    fn try_from(wire: SketchEntityWire) -> Result<Self, Self::Error> {
        let entity = Self {
            save_version_major: wire.save_version_major,
            header: wire.header,
            entity_flags: wire.entity_flags,
            sketch: wire.sketch,
            kind: wire.kind,
        };
        if !entity.tail_matches_version() {
            return Err("point tail form does not match save_version_major");
        }
        Ok(entity)
    }
}

impl PmDcSketchEntityPayload {
    pub(crate) fn tail_matches_version(&self) -> bool {
        let PmDcSketchEntityKind::Point { tail, .. } = &self.kind else {
            return true;
        };
        match tail {
            PointTail::Absent => true,
            PointTail::Paired(_) => self.save_version_major >= LINKED_POINT_TAIL_FIRST_MAJOR,
            PointTail::Present { state, links, .. } => {
                links.is_some() == (self.save_version_major >= LINKED_POINT_TAIL_FIRST_MAJOR)
                    && (*state != 2 || self.save_version_major < LINKED_POINT_TAIL_FIRST_MAJOR)
            }
        }
    }
}

pub(crate) fn paired_association_loss(count: usize) -> Option<cadmpeg_ir::report::loss::LossNote> {
    (count != 0).then(|| {
        InventorLossCode::SketchPairedAssociationUnprojected.note(format!(
            "{count} Inventor sketch-point paired association(s) remain native; the operands are not two projected lines, or one projected line and one projected circle, that both carry the stored point."
        ))
    })
}

/// Kernel linear tolerance, in internal centimetres.
const PAIRED_ON_CURVE_CM: f64 = 1.0e-6;

/// A curve a state-2 point can be coincident with.
enum PairedCurve {
    Line,
    Circle,
}

/// Whether `point` lies on both operands within the kernel linear tolerance
/// and the pair is two lines, or one line and one circle. Two circles stay
/// unmatched.
pub(super) fn on_line_or_circle_pair(
    point: [FiniteReal; 2],
    operands: [&PmDcSketchEntityKind; 2],
    at: impl Fn(PmDcReference) -> Option<[FiniteReal; 2]>,
) -> bool {
    let point = [point[0].get(), point[1].get()];
    matches!(
        (
            paired_curve(operands[0], point, &at),
            paired_curve(operands[1], point, &at),
        ),
        (
            Some(PairedCurve::Line | PairedCurve::Circle),
            Some(PairedCurve::Line)
        ) | (Some(PairedCurve::Line), Some(PairedCurve::Circle))
    )
}

fn paired_curve(
    kind: &PmDcSketchEntityKind,
    point: [f64; 2],
    at: &impl Fn(PmDcReference) -> Option<[FiniteReal; 2]>,
) -> Option<PairedCurve> {
    match kind {
        PmDcSketchEntityKind::Line { points, .. } => {
            on_segment(points, point, at).then_some(PairedCurve::Line)
        }
        PmDcSketchEntityKind::Circle {
            points,
            center,
            radius,
            state,
            ..
        } => on_circle(points, *center, radius.get(), *state, point, at)
            .then_some(PairedCurve::Circle),
        _ => None,
    }
}

fn on_segment(
    points: &crate::pmdc::PmDcReferenceList,
    point: [f64; 2],
    at: &impl Fn(PmDcReference) -> Option<[FiniteReal; 2]>,
) -> bool {
    let [start, end, ..] = points.references() else {
        return false;
    };
    let (Some(start), Some(end)) = (at(*start), at(*end)) else {
        return false;
    };
    segment_gap(
        point,
        [start[0].get(), start[1].get()],
        [end[0].get(), end[1].get()],
    ) <= PAIRED_ON_CURVE_CM
}

fn on_circle(
    points: &crate::pmdc::PmDcReferenceList,
    center: PmDcReference,
    radius: f64,
    state: u8,
    point: [f64; 2],
    at: &impl Fn(PmDcReference) -> Option<[FiniteReal; 2]>,
) -> bool {
    let Some(center) = at(center) else {
        return false;
    };
    let center = [center[0].get(), center[1].get()];
    let radial = (point[0] - center[0]).hypot(point[1] - center[1]) - radius;
    if radial.abs() > PAIRED_ON_CURVE_CM {
        return false;
    }
    if state == super::CIRCLE_STATE_FULL {
        return true;
    }
    if state != super::CIRCLE_STATE_ARC {
        return false;
    }
    let [start, end, ..] = points.references() else {
        return false;
    };
    let (Some(start), Some(end)) = (at(*start), at(*end)) else {
        return false;
    };
    let angle = |end: [FiniteReal; 2]| (end[1].get() - center[1]).atan2(end[0].get() - center[0]);
    let start_angle = angle(start);
    let sweep = (angle(end) - start_angle).rem_euclid(std::f64::consts::TAU);
    if sweep == 0.0 {
        return false;
    }
    let along = ((point[1] - center[1]).atan2(point[0] - center[0]) - start_angle)
        .rem_euclid(std::f64::consts::TAU);
    if along <= sweep {
        return true;
    }
    // Outside the sweep the distance to the arc is the distance to the
    // nearer endpoint of the mathematical arc.
    let on_end = |theta: f64| {
        let x = center[0] + radius * theta.cos();
        let y = center[1] + radius * theta.sin();
        (point[0] - x).hypot(point[1] - y) <= PAIRED_ON_CURVE_CM
    };
    on_end(start_angle) || on_end(start_angle + sweep)
}

fn segment_gap(point: [f64; 2], start: [f64; 2], end: [f64; 2]) -> f64 {
    let vx = end[0] - start[0];
    let vy = end[1] - start[1];
    let den = vx * vx + vy * vy;
    let (x, y) = if den > 0.0 {
        let t = (((point[0] - start[0]) * vx) + ((point[1] - start[1]) * vy)) / den;
        let t = t.clamp(0.0, 1.0);
        (start[0] + t * vx, start[1] + t * vy)
    } else {
        (start[0], start[1])
    };
    (point[0] - x).hypot(point[1] - y)
}

/// The two scalars and two entity operands of a state-2 point tail, with the
/// metadata words of both pair lists.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PointPairedAssociation {
    scalar_metadata: [u32; 2],
    scalars: [FiniteReal; 2],
    operand_metadata: [u32; 2],
    operands: [PmDcReference; 2],
}

impl PointPairedAssociation {
    /// The two entity operands, in record order.
    pub(crate) fn operands(&self) -> &[PmDcReference; 2] {
        &self.operands
    }
}

fn pair_list_header(cursor: &mut Cursor<'_>) -> Result<[u32; 2], CodecError> {
    let marker = [
        cursor.u16("point pair marker")?,
        cursor.u16("point pair marker")?,
    ];
    let count = cursor.u32("point pair count")?;
    if marker != [2, 0x3000] || count != 2 {
        return Err(CodecError::malformed(
            "Inventor point paired association requires a type-2 pair list",
        ));
    }
    Ok([
        cursor.u32("point pair metadata")?,
        cursor.u32("point pair metadata")?,
    ])
}

pub(super) fn parse_tail(cursor: &mut Cursor<'_>, version: u8) -> Result<PointTail, CodecError> {
    if cursor.remaining() == 0 {
        return Ok(PointTail::Absent);
    }
    let state = cursor.u32("point tail state")?;
    if state == 2 && version >= LINKED_POINT_TAIL_FIRST_MAJOR {
        let scalar_metadata = pair_list_header(cursor)?;
        let scalars = [
            cursor.f64("point association scalar")?,
            cursor.f64("point association scalar")?,
        ];
        let operand_metadata = pair_list_header(cursor)?;
        let mut operand = || {
            let marker = [
                cursor.u16("point operand list marker")?,
                cursor.u16("point operand list marker")?,
            ];
            let count = cursor.u32("point operand list count")?;
            if marker != [2, 0x3000] || count != 0 {
                return Err(CodecError::malformed(
                    "Inventor point paired association requires empty operand auxiliary lists",
                ));
            }
            cursor.reference("point association operand entity")
        };
        let operands = [operand()?, operand()?];
        return Ok(PointTail::Paired(PointPairedAssociation {
            scalar_metadata,
            scalars,
            operand_metadata,
            operands,
        }));
    }
    let associations = reference_list(cursor, 2, "point association list")?;
    let links = if version >= LINKED_POINT_TAIL_FIRST_MAJOR {
        Some(reference_list(cursor, 2, "point link list")?)
    } else {
        None
    };
    Ok(PointTail::Present {
        state,
        associations,
        links,
    })
}

#[cfg(test)]
mod tests;
