// SPDX-License-Identifier: Apache-2.0
//! The radius law of a variable fillet of one edge, from the blend face that
//! the fillet-face record of the edge names (`alibre.md` §4.7).
//!
//! The fillet consumes the edge, so the edge is stated by the planes that
//! bounded it: the planes of the two faces beside it, cut by the planes of the
//! two faces at the ends of the blend.

use cadmpeg_core::decode::ResourceLimit;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::eval::blend_rails::{BlendRails, StraightEdge};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};

use crate::selections::{Blend, Selections};

/// The least determinant of the unit normals of three planes that meet in one
/// point.
const LEAST_DETERMINANT: f64 = 1.0e-8;

/// Whether the blend that `fillet` made on the one edge of `signatures` proves
/// that its radius is linear between the ends of the edge. `earlier` holds the
/// features before the fillet. Two lengths within `resolution` of each other
/// are equal.
pub(crate) fn is_linear(
    rails: &BlendRails<'_>,
    selections: &Selections,
    signatures: &[String],
    fillet: &FeatureId,
    earlier: &[FeatureId],
    resolution: f64,
) -> Result<bool, ResourceLimit> {
    let [signature] = signatures else {
        return Ok(false);
    };
    let Some(blend) = selections.blend(signature, fillet) else {
        return Ok(false);
    };
    let Some(edge) = consumed_edge(rails, selections, &blend, earlier) else {
        return Ok(false);
    };
    rails.prove_linear_radius(std::iter::once(blend.face), edge, resolution)
}

/// The edge that `blend` replaced. `None` where a face beside the edge is not
/// planar, or where the blend does not end at two planar faces that features of
/// `earlier` made: a later feature then cut the blend back.
fn consumed_edge(
    rails: &BlendRails<'_>,
    selections: &Selections,
    blend: &Blend<'_>,
    earlier: &[FeatureId],
) -> Option<StraightEdge> {
    let mut ends = rails.neighbors(blend.face);
    if !blend.sides.iter().all(|side| ends.remove(side)) {
        return None;
    }
    let mut ends = ends.into_iter();
    let (first, last) = (ends.next()?, ends.next()?);
    if ends.next().is_some() {
        return None;
    }
    let [one, other] = blend.sides;
    let sides = [rails.plane(one)?, rails.plane(other)?];
    let corner = |end: &FaceId| {
        let maker = selections.maker(end)?;
        if !earlier.contains(maker) {
            return None;
        }
        meeting_point([sides[0], sides[1], rails.plane(end)?])
    };
    StraightEdge::new(corner(first)?, corner(last)?)
}

/// The one point that three planes share.
fn meeting_point(planes: [&PlaneSurface; 3]) -> Option<Point3> {
    let [a, b, c] = planes.map(|plane| *plane.frame().axis().as_raw());
    let origin = Point3::new(0.0, 0.0, 0.0);
    let [at_a, at_b, at_c] = planes.map(|plane| {
        let normal = *plane.frame().axis().as_raw();
        plane.origin().get().vector_from(origin).dot(normal)
    });
    let determinant = a.dot(b.cross(c));
    if determinant.abs() < LEAST_DETERMINANT {
        return None;
    }
    let sum: Vector3 = b.cross(c).scale(at_a) + c.cross(a).scale(at_b) + a.cross(b).scale(at_c);
    let point = origin.translated(sum, determinant.recip());
    point.is_finite().then_some(point)
}
