// SPDX-License-Identifier: Apache-2.0
//! Extent readings that the faces of the final body confirm
//! (`docs/formats/solidedge.md` §6.2 and §7.2).
//!
//! `Design.names` names the feature that made each face. A limit plane that
//! carries a face of its feature, or a hole wall that runs from the profile
//! plane to one face of another feature, confirms the reading of the extent.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::construction::{FrameValue, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::{FeatureId, SketchId};
use cadmpeg_ir::design::ops::dressup::{Draft, DraftAngle, Hole, HolePositions};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchPlane};
use cadmpeg_ir::design::refs::EntityRef;
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::geometry::analytic::PlaneSurface;
use cadmpeg_ir::geometry::{InlineSurface, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{EdgeId, FaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::Face;
use cadmpeg_ir::CadIr;

use crate::loss::SolidEdgeLossCode;

/// The distance, in millimetres, within which two positions agree.
const DISTANCE_AGREEMENT: f64 = 1.0e-4;
/// The sine of the angle within which two directions are parallel.
const PARALLEL_SINE: f64 = 1.0e-6;

/// Charges the assumption of each extent that the final body does not confirm.
pub(crate) fn charge_unproved(ir: &CadIr, losses: &mut Vec<LossNote>) {
    let mut faces = None;
    for feature in &ir.design.features {
        let id = &feature.id;
        match &feature.definition.operation {
            FeatureOperation::Extrude(extrude) => {
                let Some(Span::Between { start, end }) = &extrude.span else {
                    continue;
                };
                let limits = [start.as_ref(), end.as_ref()];
                if !limits
                    .iter()
                    .any(|limit| matches!(limit, Limit::ToPlane(_)))
                {
                    continue;
                }
                let faces = faces.get_or_insert_with(|| FeatureFaces::build(ir));
                if !limits.iter().all(|limit| {
                    matches!(limit, Limit::ToPlane(plane)
                        if plane.resolved.as_ref().is_some_and(|plane| faces.lie_on(id, plane)))
                }) {
                    losses.push(SolidEdgeLossCode::FeatureLimitPlanesAssumed.note(format!(
                        "feature {}: the start reference plane and end reference plane or \
                         topology proxy are assumed to limit the extent, because no face of the \
                         feature lies on each limit; an end face uses the proxy identifier and \
                         an end body its body identifier as a native pick",
                        id.as_str()
                    )));
                }
            }
            FeatureOperation::Hole(hole) if matches!(hole.extent, Some(Limit::Next)) => {
                let faces = faces.get_or_insert_with(|| FeatureFaces::build(ir));
                if !faces.end_at_the_next_face(id, hole) {
                    losses.push(SolidEdgeLossCode::FeatureHoleExtentAssumed.note(format!(
                        "feature {}: hole extent kind 14 is assumed to end at the next face, \
                         because the walls of the hole do not run from the profile plane to one \
                         other face",
                        id.as_str()
                    )));
                }
            }
            _ => {}
        }
    }
}

/// One circular edge of a hole wall.
struct Rim {
    /// The distance from the hole position along the drilling direction.
    depth: f64,
    /// Whether the edge bounds a face that the hole did not make.
    open: bool,
}

/// One draft set whose neutral plane, literal angle, and cached planar face
/// witnesses can confirm a drafted limit plane.
struct DraftSetWitness<'a> {
    neutral: &'a PlaneValue,
    angle_rad: f64,
    witnesses: Vec<&'a PlaneSurface>,
}

struct FeatureFaces<'a> {
    ir: &'a CadIr,
    made: BTreeMap<&'a FeatureId, Vec<&'a Face>>,
    surfaces: BTreeMap<&'a str, &'a SolvedSurfaceGeometry>,
    timeline_order: BTreeMap<&'a FeatureId, usize>,
    drafts: BTreeMap<&'a FeatureId, Vec<DraftSetWitness<'a>>>,
    face_drafts: BTreeMap<&'a FaceId, Vec<&'a FeatureId>>,
}

impl<'a> FeatureFaces<'a> {
    fn build(ir: &'a CadIr) -> Self {
        let by_id: BTreeMap<&FaceId, &Face> = ir
            .geometry
            .faces
            .iter()
            .map(|face| (&face.id, face))
            .collect();
        let timeline_order: BTreeMap<&FeatureId, usize> = ir
            .design
            .features
            .iter()
            .enumerate()
            .map(|(index, feature)| (&feature.id, index))
            .collect();
        let mut drafts: BTreeMap<&FeatureId, Vec<DraftSetWitness<'a>>> = BTreeMap::new();
        for feature in &ir.design.features {
            if let FeatureOperation::Draft(draft) = &feature.definition.operation {
                let sets = draft_set_witnesses(draft);
                if !sets.is_empty() {
                    drafts.insert(&feature.id, sets);
                }
            }
        }
        let mut made: BTreeMap<&FeatureId, Vec<&Face>> = BTreeMap::new();
        let mut face_drafts: BTreeMap<&FaceId, Vec<&FeatureId>> = BTreeMap::new();
        for (entity, entry) in ir.design.names.entries() {
            let (EntityRef::Face(face), Some(name)) = (entity, &entry.name) else {
                continue;
            };
            let Some(&face) = by_id.get(face) else {
                continue;
            };
            let features: BTreeSet<&FeatureId> = name.features().collect();
            for feature in features {
                made.entry(feature).or_default().push(face);
                if drafts.contains_key(feature) {
                    face_drafts.entry(&face.id).or_default().push(feature);
                }
            }
        }
        let surfaces = ir
            .geometry
            .surfaces
            .iter()
            .filter_map(|surface| Some((surface.id.as_str(), surface.geometry.solved()?)))
            .collect();
        Self {
            ir,
            made,
            surfaces,
            timeline_order,
            drafts,
            face_drafts,
        }
    }

    fn of(&self, feature: &FeatureId) -> &[&'a Face] {
        self.made.get(feature).map_or(&[], Vec::as_slice)
    }

    fn surface(&self, face: &Face) -> Option<&'a SolvedSurfaceGeometry> {
        self.surfaces.get(face.surface.as_str()).copied()
    }

    /// Whether a planar face of `feature` lies on `plane`, or was tilted off
    /// `plane` by a later draft feature whose cached pick witness lies on
    /// `plane` and whose resulting face passes through the hinge line at the
    /// draft angle.
    fn lie_on(&self, feature: &FeatureId, plane: &PlaneValue) -> bool {
        let feature_index = self.timeline_order.get(feature).copied();
        self.of(feature).iter().any(|face| {
            let Some(SolvedSurfaceGeometry::Plane(surface)) = self.surface(face) else {
                return false;
            };
            if surface_lies_on_plane(surface, plane) {
                return true;
            }
            let Some(feature_index) = feature_index else {
                return false;
            };
            let Some(draft_ids) = self.face_drafts.get(&face.id) else {
                return false;
            };
            draft_ids.iter().any(|draft_id| {
                self.timeline_order
                    .get(draft_id)
                    .is_some_and(|&draft_index| draft_index > feature_index)
                    && self.drafts.get(draft_id).is_some_and(|sets| {
                        sets.iter().any(|set| {
                            set.witnesses.iter().any(|witness| {
                                surface_lies_on_plane(witness, plane)
                                    && tilted_about_hinge(
                                        surface,
                                        witness,
                                        set.neutral,
                                        set.angle_rad,
                                    )
                            })
                        })
                    })
            })
        })
    }

    /// Whether at each position the walls of `hole` start on the profile plane
    /// and end at the first face that the hole did not make.
    fn end_at_the_next_face(&self, feature: &FeatureId, hole: &Hole) -> bool {
        let Some(direction) = hole
            .direction
            .as_ref()
            .and_then(|direction| direction.resolved)
        else {
            return false;
        };
        let direction = Vector3::from(direction);
        self.positions(hole).is_some_and(|positions| {
            let edge_faces = self.edge_faces();
            let circles = self.circle_edges();
            positions.iter().all(|&position| {
                self.rims(feature, position, direction, &edge_faces, &circles)
                    .is_some_and(|rims| runs_to_the_next_face(&rims))
            })
        })
    }

    /// The model points of the hole positions: each picked sketch point, and
    /// each point of a picked sketch. `None` where a pick states no such point.
    fn positions(&self, hole: &Hole) -> Option<Vec<Point3>> {
        let HolePositions::Points { points, .. } = &hole.positions else {
            return None;
        };
        let Picks::Named(picks) = &points.picks else {
            return None;
        };
        let entities = &self.ir.design.sketch_entities;
        let mut positions = Vec::new();
        for pick in picks.as_slice() {
            let before = positions.len();
            for entity in entities.iter().filter(|entity| match &pick.target {
                PickTarget::SketchEntity(id) => entity.id == *id,
                PickTarget::Sketch(sketch) => entity.sketch == *sketch,
                _ => false,
            }) {
                if let Some(PlanarCurve::Point(point)) = entity.definition.solved_curve() {
                    positions.push(self.sketch_frame(&entity.sketch)?.model_point(point.get()));
                }
            }
            if positions.len() == before {
                return None;
            }
        }
        (!positions.is_empty()).then_some(positions)
    }

    fn sketch_frame(&self, id: &SketchId) -> Option<&'a FrameValue> {
        let sketches = &self.ir.design.sketches;
        match &sketches.iter().find(|sketch| sketch.id == *id)?.plane {
            SketchPlane::Placed(plane) => plane.resolved.as_ref(),
            SketchPlane::Block => None,
        }
    }

    fn edge_faces(&self) -> BTreeMap<&'a EdgeId, BTreeSet<&'a FaceId>> {
        let geometry = &self.ir.geometry;
        let loop_faces: BTreeMap<_, _> = geometry
            .loops
            .iter()
            .map(|boundary| (&boundary.id, &boundary.face))
            .collect();
        let mut faces: BTreeMap<_, BTreeSet<_>> = BTreeMap::new();
        for coedge in &geometry.coedges {
            if let Some(&face) = loop_faces.get(&coedge.owner_loop) {
                faces.entry(&coedge.edge).or_default().insert(face);
            }
        }
        faces
    }

    /// The center of each edge on a circle.
    fn circle_edges(&self) -> BTreeMap<&'a EdgeId, Point3> {
        let geometry = &self.ir.geometry;
        let circles: BTreeMap<_, _> = geometry
            .curves
            .iter()
            .filter_map(|curve| match curve.geometry.solved()? {
                SolvedCurveGeometry::Circle(circle) => Some((&curve.id, circle.center().get())),
                _ => None,
            })
            .collect();
        geometry
            .edges
            .iter()
            .filter_map(|edge| Some((&edge.id, *circles.get(edge.carrier.curve()?)?)))
            .collect()
    }

    /// The circular edges of the walls of `feature` about the axis through
    /// `position`. `None` when a wall has an edge that is not a circle about
    /// the axis.
    fn rims(
        &self,
        feature: &FeatureId,
        position: Point3,
        direction: Vector3,
        edge_faces: &BTreeMap<&'a EdgeId, BTreeSet<&'a FaceId>>,
        circles: &BTreeMap<&'a EdgeId, Point3>,
    ) -> Option<Vec<Rim>> {
        let made = self.of(feature);
        let own: BTreeSet<&FaceId> = made.iter().map(|face| &face.id).collect();
        let walls: BTreeSet<&FaceId> = made
            .iter()
            .filter(|face| {
                let (origin, axis) = match self.surface(face) {
                    Some(SolvedSurfaceGeometry::Cylinder(wall)) => (wall.origin(), wall.frame()),
                    Some(SolvedSurfaceGeometry::Cone(wall)) => (wall.origin(), wall.frame()),
                    _ => return false,
                };
                parallel(*axis.axis().as_raw(), direction)
                    && off_axis(origin.get(), position, direction) <= DISTANCE_AGREEMENT
            })
            .map(|face| &face.id)
            .collect();
        let mut rims = Vec::new();
        for (edge, faces) in edge_faces {
            if faces.is_disjoint(&walls) {
                continue;
            }
            // A seam lies inside one wall.
            if faces.len() == 1 && !circles.contains_key(edge) {
                continue;
            }
            let center = *circles.get(edge)?;
            if off_axis(center, position, direction) > DISTANCE_AGREEMENT {
                return None;
            }
            rims.push(Rim {
                depth: center.vector_from(position).dot(direction),
                open: !faces.is_subset(&own),
            });
        }
        Some(rims)
    }
}

/// Whether `rims` open on the profile plane and at one greater depth, with
/// every other rim inside the hole and between the two.
fn runs_to_the_next_face(rims: &[Rim]) -> bool {
    let end = rims.iter().map(|rim| rim.depth).fold(0.0, f64::max);
    let at = |rim: &Rim, depth: f64| (rim.depth - depth).abs() <= DISTANCE_AGREEMENT;
    end > DISTANCE_AGREEMENT
        && rims.iter().any(|rim| at(rim, 0.0))
        && rims.iter().all(|rim| {
            if at(rim, 0.0) || at(rim, end) {
                rim.open
            } else {
                !rim.open && rim.depth > 0.0
            }
        })
}

fn draft_set_witnesses(draft: &Draft) -> Vec<DraftSetWitness<'_>> {
    let Some(neutral) = draft.neutral.as_ref().and_then(|n| n.resolved.as_ref()) else {
        return Vec::new();
    };
    draft
        .sets
        .iter()
        .filter_map(|set| {
            let Some(DraftAngle::One(Dimension::Literal(angle))) = &set.angle else {
                return None;
            };
            let angle_rad = angle.get();
            if !angle_rad.is_finite() || angle_rad.sin().abs() <= PARALLEL_SINE {
                return None;
            }
            let Picks::Named(picks) = &set.faces.as_ref()?.picks else {
                return None;
            };
            let witnesses: Vec<&PlaneSurface> = picks
                .as_slice()
                .iter()
                .filter_map(|pick| match pick.witness.as_ref()?.surface.as_ref()? {
                    InlineSurface::Plane(plane) => Some(plane),
                    _ => None,
                })
                .collect();
            (!witnesses.is_empty()).then_some(DraftSetWitness {
                neutral,
                angle_rad,
                witnesses,
            })
        })
        .collect()
}

fn surface_lies_on_plane(surface: &PlaneSurface, plane: &PlaneValue) -> bool {
    let (_, height) = surface.project(plane.origin.get());
    height.abs() <= DISTANCE_AGREEMENT
        && parallel(*surface.frame().axis().as_raw(), plane.normal.into())
}

/// Whether `result` passes through the hinge line `witness ∩ neutral` and is
/// tilted from `witness` by `angle_rad`.
fn tilted_about_hinge(
    result: &PlaneSurface,
    witness: &PlaneSurface,
    neutral: &PlaneValue,
    angle_rad: f64,
) -> bool {
    let w_n = *witness.frame().axis().as_raw();
    let n_n = Vector3::from(neutral.normal);
    let hinge = w_n.cross(n_n);
    let hinge_len = hinge.norm();
    if hinge_len <= PARALLEL_SINE {
        return false;
    }
    let hinge_unit = hinge.scale(1.0 / hinge_len);
    let cos_wn = w_n.dot(n_n);
    let denom = 1.0 - cos_wn * cos_wn;
    if denom <= PARALLEL_SINE * PARALLEL_SINE {
        return false;
    }
    let origin = Point3::new(0.0, 0.0, 0.0);
    let d1 = w_n.dot(witness.origin().get().vector_from(origin));
    let d2 = n_n.dot(neutral.origin.get().vector_from(origin));
    let a = (d1 - cos_wn * d2) / denom;
    let b = (d2 - cos_wn * d1) / denom;
    let hinge_pt = w_n.scale(a) + n_n.scale(b);
    let hinge_point = Point3::new(hinge_pt.x, hinge_pt.y, hinge_pt.z);
    let r_n = *result.frame().axis().as_raw();
    let (_, dist) = result.project(hinge_point);
    dist.abs() <= DISTANCE_AGREEMENT
        && r_n.dot(hinge_unit).abs() <= PARALLEL_SINE
        && (r_n.dot(w_n).abs() - angle_rad.cos().abs()).abs() <= PARALLEL_SINE
}

fn parallel(a: Vector3, b: Vector3) -> bool {
    a.cross(b).norm() <= PARALLEL_SINE
}

/// The distance of `point` from the line through `position` along the unit
/// vector `direction`.
fn off_axis(point: Point3, position: Point3, direction: Vector3) -> f64 {
    point.vector_from(position).cross(direction).norm()
}

#[cfg(test)]
mod tests;
