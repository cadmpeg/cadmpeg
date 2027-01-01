// SPDX-License-Identifier: Apache-2.0
//! Read the regions that an Extrude selects among the in-plane curves of a
//! spatial Sketch.
//!
//! One curve or point off the Sketch plane makes the Sketch spatial. The other
//! curves still divide the plane, and the stored rings name pieces of them as
//! they do on a planar Sketch. Projected curves can lie in another plane along
//! the Sketch plane, and the named curves tell which. The readings of a planar
//! Sketch take the regions, and the curves around the regions state the profile,
//! each with the piece that bounds them.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::borrow::Cow;
use std::collections::hash_map::Entry;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::TAU;

use super::{
    bind_one_extrude_profile_selection_indexed, sole_named_curve_indexed, spatial_curve_group,
    EntitySelectionPathResolution, ExtrudeBindInputs, ExtrudeProfileResolution,
    SketchCurveSelectionResolution,
};
use crate::design::extrusions::Extrusion;
use crate::design::face_resolve::placement_vector;
use crate::design::profiles::{PlanarProfileRef, ProfileRef, SketchProfileRegion};
use crate::design::sketch_curves::{CurveName, SketchCurveIndex};
use crate::design::sketch_project::{close_profiles, planar_curve};
use crate::design::sketches::{
    Sketch, SketchEntity, SketchFrame, SpatialSketchEntity, SpatialSketchGeometry,
};
use crate::loss::F3dLossCode;
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::feature::scope_layout::sole;
use cadmpeg_f3d_native::records::feature::swept_selection::DesignSpatialProfilePiece;
use cadmpeg_f3d_native::records::sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::sketch_profile::DesignSketchProfileOperand;
use cadmpeg_ir::design::ids::{SketchEntityId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::regions::chains::loops;
use cadmpeg_ir::design::regions::{Arrangement, EPS_CUT_MM};
use cadmpeg_ir::design::selection::{
    Anchor, BoundaryUse, OrderedSelection, PickTarget, Picked, SketchRegion,
};
use cadmpeg_ir::math::point_grid::PointGrid;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal};

/// Angle in radians below a whole turn at which a point lies at the start of an
/// arc.
const EPS_ARC_START: f64 = 1.0e-9;
/// Cut tolerances within which the ends of two pieces are one joint.
const CUTS_PER_JOINT: f64 = 4.0;

/// The curves of a spatial Sketch in one plane along the Sketch plane, as the
/// planar Sketch that they would be alone.
struct InPlaneSketch<'a> {
    sketch: Sketch,
    entities: Vec<SketchEntity>,
    curves: HashMap<SketchEntityId, (&'a SketchCurveIdentity, SpatialSketchEntityId)>,
}

/// One boundary curve of the selected regions. `ends` is `None` where the curve
/// closes on itself.
struct Bound {
    entity: SketchEntityId,
    whole: bool,
    ends: Option<[Point2; 2]>,
}

/// The stored rings of an Extrude over a spatial Sketch.
struct Pick<'a> {
    stream: &'a str,
    sketch: SpatialSketchId,
    placement: &'a DesignSketchPlacement,
    /// The record index of the Sketch.
    owner: u32,
    /// The primary and the secondary identity of each ring entry. A secondary
    /// identity of zero is none.
    names: Vec<(u64, u64)>,
    /// Whether curve selections of a profile group store the rings.
    is_group: bool,
}

impl<'a> Pick<'a> {
    fn of(
        extrusion: &Extrusion<'a>,
        resolution: &SketchCurveSelectionResolution<'a>,
    ) -> Option<Self> {
        let scope = extrusion.scope;
        match &extrusion.profile {
            ProfileRef::SpatialSketchSelection { sketch, .. } => {
                let stream = native_stream(&scope.id)?;
                Self::of_operand(stream, scope.extrude_profile()?, sketch, resolution)
            }
            ProfileRef::Planar(PlanarProfileRef::Native(native)) => {
                let groups = resolution.groups.of_scope(scope).iter().copied();
                let group = sole(groups.filter(|group| group.id == *native))?;
                Self::of_group(native_stream(&group.id)?, group, resolution)
            }
            _ => None,
        }
    }

    /// `None` for a selection of a text and for an operand without rings.
    fn of_operand(
        stream: &'a str,
        operand: &DesignSketchProfileOperand,
        sketch: &SpatialSketchId,
        resolution: &SketchCurveSelectionResolution<'a>,
    ) -> Option<Self> {
        if operand.text_record_index.is_some() {
            return None;
        }
        let placement = DesignSketchPlacement::sole_of_sketch(
            resolution.paths.placements,
            stream,
            &operand.entity_id,
        )
        .filter(|placement| crate::record_ids::neutral_spatial_sketch_id(placement) == *sketch)?;
        let selection = operand.planar_region_selection()?;
        let parts = selection.atomic_regions.iter();
        let names = selection
            .regions
            .iter()
            .chain(parts.flat_map(|region| &region.loops))
            .flat_map(|ring| &ring.members)
            .map(|member| {
                let secondary = member.curve_secondary_id.map_or(0, std::num::NonZero::get);
                (
                    u64::from(member.curve_primary_id.get()),
                    u64::from(secondary),
                )
            })
            .collect();
        Some(Self {
            stream,
            sketch: sketch.clone(),
            placement,
            owner: u32::try_from(operand.entity_id.suffix()).ok()?,
            names,
            is_group: false,
        })
    }

    fn of_group(
        stream: &'a str,
        group: &DesignConstructionOperandGroup,
        resolution: &SketchCurveSelectionResolution<'a>,
    ) -> Option<Self> {
        let held = spatial_curve_group(group, resolution)?;
        let regions = held.selections.iter().flat_map(|held| held.regions());
        let names = regions
            .flatten()
            .flat_map(|ring| &ring.entries)
            .map(|entry| (entry.primary_id, entry.secondary_id))
            .collect();
        Some(Self {
            stream,
            sketch: held.sketch.id.clone(),
            placement: held.placement,
            owner: held.owner,
            names,
            is_group: true,
        })
    }

    /// The height along the normal of the Sketch plane at which the first curve
    /// that the rings name lies. `None` where it lies in the Sketch plane.
    /// [`InPlaneSketch::holds_every_curve`] refuses a curve at another height.
    fn height(&self, index: &SketchCurveIndex<'_>, tolerance: f64) -> Option<f64> {
        let mut curves = index.owner_curves(self.stream, self.owner).iter().copied();
        let curve = curves.find(|curve| {
            self.names
                .iter()
                .any(|(id, _)| *id == curve.primary_id.get())
        })?;
        let height = anchor(curve.geometry.as_ref()?)?.z;
        (height.abs() > tolerance).then_some(height)
    }
}

/// States the profile of each Extrude that is still a native pick within a
/// spatial Sketch, where every curve of the stored rings that the Sketch holds
/// lies in one plane along it and the readings of a planar Sketch take their
/// regions.
pub(super) fn bind(
    extrusions: &mut [Extrusion<'_>],
    inputs: &ExtrudeBindInputs<'_>,
    index: &SketchCurveIndex<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let tolerance = inputs.resolution.linear_tolerance;
    let mut held = HashMap::<(SpatialSketchId, u64), Option<InPlaneSketch<'_>>>::new();
    for extrusion in extrusions {
        let Some(pick) = Pick::of(extrusion, inputs.curve_resolution) else {
            continue;
        };
        let height = pick.height(index, tolerance).unwrap_or(0.0);
        let read = match held.entry((pick.sketch.clone(), height.to_bits())) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                entry.insert(InPlaneSketch::read(&pick, height, inputs, index)?)
            }
        };
        let Some(in_plane) = read else {
            continue;
        };
        if !in_plane.holds_every_curve(&pick, index) {
            continue;
        }
        in_plane.state(&pick, extrusion, inputs, losses)?;
    }
    Ok(())
}

impl<'a> InPlaneSketch<'a> {
    /// The curves at `height` along the normal of the Sketch plane.
    fn read(
        pick: &Pick<'_>,
        height: f64,
        inputs: &ExtrudeBindInputs<'a>,
        index: &SketchCurveIndex<'a>,
    ) -> Result<Option<Self>, CodecError> {
        let tolerance = inputs.resolution.linear_tolerance;
        let (spatial, placement) = (&pick.sketch, pick.placement);
        let Some(owner) = placement.owner_key() else {
            return Ok(None);
        };
        let id = crate::record_ids::neutral_sketch_id(placement);
        let mut entities = Vec::new();
        let mut curves = HashMap::new();
        let mut frame = None;
        for &curve in index.owner_curves(owner.0, owner.1) {
            let lowered = lowered(curve, height);
            let Some(geometry) = planar_curve(&lowered, tolerance)? else {
                continue;
            };
            let placed = index.spatial_entity_id(spatial, curve);
            let Some(entity) = inputs
                .resolution
                .spatial_entities
                .iter()
                .find(|entity| *entity.id() == placed)
            else {
                continue;
            };
            frame = frame.or_else(|| frame_of(placement, &lowered, entity));
            let entity = index.entity_id(&id, curve);
            entities.push(
                SketchEntity::new(entity.clone(), id.clone(), geometry)
                    .with_construction(curve.construction == Some(true))
                    .with_native_ref(Some(curve.id.clone())),
            );
            curves.insert(entity, (curve, placed));
        }
        let Some(frame) = frame else {
            return Ok(None);
        };
        entities.sort_by(|a, b| a.id().cmp(b.id()));
        let mut sketch = Sketch {
            id,
            name: None,
            visible: None,
            frame,
            origin: None,
            profiles: Vec::new(),
            native_ref: Some(placement.id.clone()),
        };
        close_profiles(
            inputs.resolution.ctx,
            std::slice::from_mut(&mut sketch),
            &entities,
            tolerance,
        )?;
        Ok(Some(Self {
            sketch,
            entities,
            curves,
        }))
    }

    /// Whether the rings name an in-plane curve, and no curve of the Sketch off
    /// the plane. A curve that the Sketch does not hold counts as it does on a
    /// planar Sketch.
    fn holds_every_curve(&self, pick: &Pick<'_>, index: &SketchCurveIndex<'_>) -> bool {
        let mut any = false;
        pick.names.iter().all(|&(primary, secondary)| {
            let name = |secondary| CurveName::of_entry(pick.stream, pick.owner, primary, secondary);
            let held =
                sole_named_curve_indexed(name(secondary), &self.sketch, index, &self.entities);
            any |= held.is_some();
            held.is_some() || index.named(name(0)).next().is_none()
        }) && any
    }

    fn state(
        &self,
        pick: &Pick<'_>,
        extrusion: &mut Extrusion<'_>,
        inputs: &ExtrudeBindInputs<'_>,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let work = inputs.resolution.profile_work.with_isolated_flags();
        let sketches = std::slice::from_ref(&self.sketch);
        let selections = inputs.curve_resolution;
        let resolution = inputs.resolution;
        let mut planar = extrusion.clone();
        // The readings take the curve selections of a group from its native pick.
        if !pick.is_group {
            planar.profile = ProfileRef::Planar(PlanarProfileRef::Sketch(self.sketch.id.clone()));
        }
        let mut notes = Vec::new();
        bind_one_extrude_profile_selection_indexed(
            &mut planar,
            &ExtrudeBindInputs {
                groups: inputs.groups,
                members: inputs.members,
                sketches,
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: selections.groups,
                    paths: EntitySelectionPathResolution {
                        sketches,
                        sketch_entities: &self.entities,
                        spatial_sketches: &[],
                        spatial_sketch_entities: &[],
                        ..selections.paths
                    },
                },
                resolution: ExtrudeProfileResolution {
                    entities: &self.entities,
                    spatial_sketches: &[],
                    spatial_entities: &[],
                    histories: resolution.histories,
                    scope_histories: resolution.scope_histories,
                    linear_tolerance: resolution.linear_tolerance,
                    angular_tolerance: resolution.angular_tolerance,
                    profile_work: &work,
                    ctx: resolution.ctx,
                },
            },
            None,
            &mut notes,
        )?;
        resolution.profile_work.note_skips_of(&work);
        let ProfileRef::Planar(PlanarProfileRef::SketchRegions { sketch, regions }) =
            &planar.profile
        else {
            return Ok(());
        };
        let unresolved = F3dLossCode::FeatureProfileRegionUnresolved.kind();
        if *sketch != self.sketch.id || notes.iter().any(|note| note.code == unresolved) {
            return Ok(());
        }
        let Some(pieces) = [EPS_CUT_MM, resolution.linear_tolerance]
            .into_iter()
            .find_map(|tolerance| self.outline(regions.as_slice(), tolerance))
        else {
            return Ok(());
        };
        let Ok(profile) = ProfileRef::spatial_sketch_pieces(pick.sketch.clone(), pieces) else {
            return Ok(());
        };
        let feature = &extrusion.feature;
        losses.retain(|loss| loss.code != unresolved || !loss.is_about(feature));
        notes.retain(|note| !losses.contains(note));
        losses.extend(notes);
        losses.push(F3dLossCode::FeatureSpatialProfileTransitionAssumed.note(format!(
            "Feature {feature} selects regions between the curves of a spatial Sketch that lie on the Sketch plane; its stored selection names pieces of these curves, and no curve off the plane is read as a boundary (DR-780)."
        )).with_entity(feature.as_str()));
        resolution.profile_work.count_notes_of(&work);
        extrusion.profile = profile;
        extrusion.inferred = true;
        extrusion.properties = planar.properties;
        Ok(())
    }

    /// The curves around the union of `regions`, loop by loop. A curve between
    /// two selected faces bounds nothing.
    fn outline(
        &self,
        regions: &[SketchProfileRegion],
        tolerance: f64,
    ) -> Option<Vec<DesignSpatialProfilePiece>> {
        let arrangement = Arrangement::within(&self.entities, &self.sketch.id, tolerance).ok()?;
        let picks = regions
            .iter()
            .map(|region| {
                Some(Picked::new(PickTarget::SketchRegion {
                    sketch: self.sketch.id.clone(),
                    region: self.region(&arrangement, region)?,
                }))
            })
            .collect::<Option<Vec<_>>>()?;
        let profile = OrderedSelection::named(Anchor::Input, picks).ok()?;
        let taken: BTreeSet<usize> = arrangement
            .taken(&profile)
            .ok()?
            .into_iter()
            .flatten()
            .collect();
        let faces = arrangement.faces().ok()?.faces();
        let mut edges = BTreeSet::<(&SketchEntityId, usize)>::new();
        for face in taken {
            let face = faces.get(face)?;
            for usage in face.outer.iter().chain(face.holes.iter().flatten()) {
                let index = usage.fragment.map_or(0, |fragment| fragment.index);
                let edge = (&usage.entity, usize::try_from(index).ok()?);
                if !edges.remove(&edge) {
                    edges.insert(edge);
                }
            }
        }
        let mut by_entity = BTreeMap::<&SketchEntityId, Vec<usize>>::new();
        for (entity, index) in edges {
            by_entity.entry(entity).or_default().push(index);
        }
        let mut bounds = Vec::new();
        for (entity, kept) in by_entity {
            let pieces = arrangement.piece_ends(entity).ok()?;
            if kept.len() == pieces.len() {
                let closes = self.closes(entity)?;
                let ends = [pieces.first()?[0], pieces.last()?[1]];
                bounds.push(Bound {
                    entity: entity.clone(),
                    whole: true,
                    ends: (!closes).then_some(ends),
                });
                continue;
            }
            for index in kept {
                bounds.push(Bound {
                    entity: entity.clone(),
                    whole: false,
                    ends: Some(*pieces.get(index)?),
                });
            }
        }
        self.pieces(&bounds, CUTS_PER_JOINT * tolerance.max(EPS_CUT_MM))
    }

    fn region(
        &self,
        arrangement: &Arrangement,
        region: &SketchProfileRegion,
    ) -> Option<SketchRegion> {
        match region {
            SketchProfileRegion::Loops { loops } => {
                let ring = |index: u32| {
                    let ring = self.sketch.profiles.get(usize::try_from(index).ok()?)?;
                    let uses = ring
                        .iter()
                        .map(|usage| BoundaryUse::whole(usage.entity.clone()));
                    Some(uses.collect::<Vec<_>>())
                };
                Some(SketchRegion {
                    outer: ring(loops.outer())?,
                    holes: loops
                        .holes()
                        .iter()
                        .map(|hole| ring(*hole))
                        .collect::<Option<_>>()?,
                    ..SketchRegion::new()
                })
            }
            SketchProfileRegion::Trimmed {
                outer_boundary,
                hole_boundaries,
            } => arrangement
                .region(outer_boundary.as_slice(), hole_boundaries)
                .ok(),
        }
    }

    fn closes(&self, entity: &SketchEntityId) -> Option<bool> {
        let entity = self.entities.iter().find(|held| held.id() == entity)?;
        Some(entity.geometry.curve()?.closes())
    }

    /// The pieces in the order of their loops. `None` where the open pieces do
    /// not close, or where more than two of them meet at one joint.
    fn pieces(&self, bounds: &[Bound], reach: f64) -> Option<Vec<DesignSpatialProfilePiece>> {
        let (open, closed): (Vec<_>, Vec<_>) =
            bounds.iter().partition(|bound| bound.ends.is_some());
        let points = open.iter().filter_map(|bound| bound.ends).flatten();
        let ends: Vec<[usize; 2]> = PointGrid::<_, 2>::of(reach, points)
            .joints()
            .chunks_exact(2)
            .map(|ends| [ends[0], ends[1]])
            .collect();
        let found = loops(&ends);
        if !found.loose.is_empty() || !found.branched.is_empty() {
            return None;
        }
        let chained = found.closed.iter().flatten().map(|link| link.curve);
        chained
            .map(|at| open.get(at).copied())
            .chain(closed.into_iter().map(Some))
            .map(|bound| self.piece(bound?))
            .collect()
    }

    fn piece(&self, bound: &Bound) -> Option<DesignSpatialProfilePiece> {
        let (curve, entity) = self.curves.get(&bound.entity)?;
        let interval = if bound.whole {
            None
        } else {
            Some(interval(curve.geometry.as_ref()?, bound.ends?)?)
        };
        Some(DesignSpatialProfilePiece {
            entity: entity.clone(),
            interval,
        })
    }
}

/// A point in the plane of `curve`, in the coordinates of the Sketch.
fn anchor(curve: &SketchCurveGeometry) -> Option<Point3> {
    match curve {
        SketchCurveGeometry::Line { start, .. } => Some(start.get()),
        SketchCurveGeometry::Arc { center, .. } | SketchCurveGeometry::Ellipse { center, .. } => {
            Some(center.get())
        }
        SketchCurveGeometry::Nurbs { .. } | SketchCurveGeometry::Conic { .. } => None,
    }
}

/// `curve` moved by `height` against the normal of the Sketch plane. A spline
/// off the Sketch plane has no geometry then.
fn lowered(curve: &SketchCurveIdentity, height: f64) -> Cow<'_, SketchCurveIdentity> {
    if height == 0.0 {
        return Cow::Borrowed(curve);
    }
    let lower = |point: &mut FinitePoint3| {
        let held = point.get();
        FinitePoint3::new(Point3::new(held.x, held.y, held.z - height)).map(|moved| *point = moved)
    };
    let mut moved = curve.clone();
    let placed = match &mut moved.geometry {
        Some(SketchCurveGeometry::Line { start, end, .. }) => {
            lower(start).and_then(|()| lower(end))
        }
        Some(
            SketchCurveGeometry::Arc { center, .. } | SketchCurveGeometry::Ellipse { center, .. },
        ) => lower(center),
        Some(SketchCurveGeometry::Nurbs { .. } | SketchCurveGeometry::Conic { .. }) | None => None,
    };
    if placed.is_none() {
        moved.geometry = None;
    }
    Cow::Owned(moved)
}

/// The plane of the in-plane curves in the coordinates of the design, from the
/// stored axes and one curve that the spatial Sketch places.
fn frame_of(
    placement: &DesignSketchPlacement,
    curve: &SketchCurveIdentity,
    entity: &SpatialSketchEntity,
) -> Option<SketchFrame> {
    let (placed, stored) = match (&entity.geometry, curve.geometry.as_ref()?) {
        (
            SpatialSketchGeometry::Line { start: placed, .. },
            SketchCurveGeometry::Line { start: stored, .. },
        )
        | (
            SpatialSketchGeometry::Circle { center: placed, .. }
            | SpatialSketchGeometry::Arc { center: placed, .. },
            SketchCurveGeometry::Arc { center: stored, .. },
        ) => (placed.get(), stored.get()),
        _ => return None,
    };
    let offset = placement_vector(placement, &Vector3::new(stored.x, stored.y, stored.z));
    SketchFrame::new(
        placed.translated(offset, -1.0),
        placement_vector(placement, &Vector3::new(0.0, 0.0, 1.0)),
        placement_vector(placement, &Vector3::new(1.0, 0.0, 0.0)),
    )
}

/// The piece from `start` to `end`, in the parameter of the carrier that the
/// spatial Sketch states for `curve`: the distance from the start of a line, the
/// stored angle of an arc or a circle. The ends follow the planar curve, whose
/// arcs run counterclockwise about the Sketch normal.
fn interval(curve: &SketchCurveGeometry, [start, end]: [Point2; 2]) -> Option<[FiniteReal; 2]> {
    let [low, high] = match curve {
        SketchCurveGeometry::Line { start: origin, .. } => {
            let origin = origin.get();
            [start, end].map(|point| (point.u - origin.x).hypot(point.v - origin.y))
        }
        SketchCurveGeometry::Arc {
            center,
            normal,
            reference_direction,
            start_angle,
            ..
        } => {
            let center = center.get();
            let normal = *normal.as_raw();
            let axis = *reference_direction.as_raw();
            let across = normal.cross(axis);
            let angle = |point: Point2| {
                let offset = Vector3::new(point.u - center.x, point.v - center.y, 0.0);
                offset.dot(across).atan2(offset.dot(axis))
            };
            let [first, last] = if normal.z > 0.0 {
                [start, end]
            } else {
                [end, start]
            }
            .map(angle);
            let turn = f64::rem_euclid(first - start_angle.get(), TAU);
            let turn = if TAU - turn <= EPS_ARC_START {
                0.0
            } else {
                turn
            };
            let low = start_angle.get() + turn;
            [low, low + f64::rem_euclid(last - first, TAU)]
        }
        _ => return None,
    };
    (low < high).then_some(())?;
    Some([FiniteReal::new(low)?, FiniteReal::new(high)?])
}

#[cfg(test)]
mod tests;
