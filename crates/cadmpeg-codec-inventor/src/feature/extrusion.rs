// SPDX-License-Identifier: Apache-2.0
//! Extrusion operands and native profile selections.

use std::collections::HashSet;

use cadmpeg_ir::units::UnitVector3;

use super::operation::{
    BodyBoolean, Extent, ExtrudeOrigin, FaceSelection, Operation, PlaneFrame, PlaneSource,
    PlaneTarget, Side, Termination,
};
use super::{
    boolean, enum16, extent_target_plane, extent_target_point, extrusion_side, references,
    resolve_direction, resolve_property, slot_property, ExtrusionSideSlots, PmDcFeature,
    PmDcFeatureEnumFamily, PmDcFeatureLabel, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily,
    ProjectionIndex, EXTENT_DISTANCE, EXTENT_FROM_PLANE_DISTANCE, EXTENT_FROM_TO,
    EXTENT_SYMMETRIC_DISTANCE, EXTENT_THROUGH_ALL, EXTENT_TO, EXTENT_TO_NEXT,
};
use cadmpeg_ir::math::Vector3;

pub(super) fn project(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<super::result::FeatureResult, cadmpeg_core::CodecError>> {
    let sheet_cut = label.class_id() == super::sheet_cut::CLASS_ID;
    if sheet_cut && !super::sheet_cut::accepts(source, index) {
        losses.push(operand_loss());
        return None;
    }
    let projected = super::project_extrusion(ctx, source, label, index, losses);
    if sheet_cut && matches!(projected, Some(Ok(_))) {
        let [layout, controls] = super::sheet_cut::losses();
        losses.push(layout);
        if super::sheet_cut::control_slots(source)
            .into_iter()
            .any(|slot| boolean(source, slot, index) == Some(true))
        {
            losses.push(controls);
        }
    }
    if projected.is_none() {
        losses.push(operand_loss());
    }
    let operations = index.operations.borrow();
    if let (Some(Ok(_)), Some(operation)) = (&projected, operations.get(&source.id())) {
        if operation.has_native_section() {
            losses.push(profile_loss());
        }
        for _ in 0..stored_face_targets(operation) {
            losses.push(crate::loss::InventorLossCode::FeatureExtrusionTargetFaceNative.note(
                "Extrusion target retains its stored planar face geometry; its body-face identity remains unresolved.",
            ));
        }
        for _ in 0..selected_face_targets(operation, FaceSelection::Surface) {
            losses.push(crate::loss::InventorLossCode::FeatureExtrusionTargetFaceNative.note(
                "Extrusion target retains its parametric surface record as a native face selection; the stored parameters do not identify the body face.",
            ));
        }
        for _ in 0..selected_face_targets(operation, FaceSelection::Item) {
            losses.push(crate::loss::InventorLossCode::FeatureExtrusionTargetFaceNative.note(
                "Extrusion target retains its face item as a native face selection; the stored selector does not identify the body face.",
            ));
        }
        if super::enum16(source, 6, PmDcFeatureEnumFamily::Extent, index)
            == Some(EXTENT_FROM_PLANE_DISTANCE)
        {
            losses.push(crate::loss::InventorLossCode::FeatureExtrusionStartControlUnread.note(
                "The start-plane Boolean of the extent has no established construction meaning; the side reads its start plane and length without it.",
            ));
        }
    }
    projected
}

pub(super) fn project_surface(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<super::result::FeatureResult, cadmpeg_core::CodecError>> {
    let projected = super::project_surface_extrusion(ctx, source, label, index, losses);
    let operations = index.operations.borrow();
    if let (Some(Ok(_)), Some(operation)) = (&projected, operations.get(&source.id())) {
        losses.push(crate::loss::InventorLossCode::FeatureExtrusionProfileNative.note(
            "Surface extrusion retains its boundary-patch profile selection; the selected curves have no resolved neutral profile.",
        ));
        for _ in 0..stored_face_targets(operation) {
            losses.push(crate::loss::InventorLossCode::FeatureExtrusionTargetFaceNative.note(
                "Extrusion target retains its stored planar face geometry; its body-face identity remains unresolved.",
            ));
        }
        losses.push(crate::loss::InventorLossCode::FeatureSurfaceExtrusionPolarityAssumed.note(
            "Surface extrusion direction assumes the Boolean slot 3 polarity of the solid extrusion form: true reverses the stored direction, and false keeps it.",
        ));
        if source
            .properties
            .references()
            .get(14)
            .is_some_and(|slot| slot.index() != 0)
        {
            losses.push(crate::loss::InventorLossCode::FeatureSurfaceExtrusionSolidBoundAssumed.note(
                "Surface extrusion reads its neutral through-all extent as bounded by the selected solid body; the neutral extent names no body.",
            ));
        }
    }
    projected
}

/// The terminations of an extrusion record.
fn terminations(operation: &Operation) -> Vec<&Termination> {
    let Operation::Extrude { extent, .. } = operation else {
        return Vec::new();
    };
    match extent.as_ref() {
        Extent::One(side) | Extent::Symmetric(side) => vec![&side.termination],
        Extent::Two { first, second } => vec![&first.termination, &second.termination],
    }
}

/// The start and end planes that the record reads from a stored planar face.
fn stored_face_targets(operation: &Operation) -> usize {
    let is_face =
        |target: &PlaneTarget| usize::from(matches!(target.source, PlaneSource::FaceSurface));
    let start = match operation {
        Operation::Extrude {
            origin: ExtrudeOrigin::Plane(target),
            ..
        } => is_face(target),
        _ => 0,
    };
    let ends = terminations(operation).into_iter().map(|end| match end {
        Termination::ToPlane(target) => is_face(target),
        _ => 0,
    });
    start + ends.sum::<usize>()
}

/// The ends of the record that select a face by a stored record without a
/// carrier: the parametric surface form and the face-item form.
fn selected_face_targets(operation: &Operation, source: FaceSelection) -> usize {
    terminations(operation)
        .into_iter()
        .filter(|end| {
            matches!(
                end,
                Termination::ToFace {
                    source: actual,
                    ..
                } if *actual == source
            )
        })
        .count()
}

/// The body kind that an extrusion produces.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Output {
    Solid,
    Surface,
}

pub(super) struct Operands {
    pub(super) profile_normal: Option<bool>,
    pub(super) op: BodyBoolean,
    pub(super) direction: UnitVector3,
    pub(super) origin: ExtrudeOrigin,
    pub(super) extent: Extent,
    /// The terminating plane states no side of the profile plane, so the
    /// stored reverse Boolean supplies the travel.
    pub(super) plane_side_assumed: bool,
}

/// Part-operation value of a surface feature. It creates a new surface body.
const SURFACE_OPERATION: u16 = 5;

/// Largest departure of the travel direction from the profile-plane normal,
/// as a cosine deficit, that still counts as perpendicular to the profile plane.
const EPS_TRAVEL_NORMAL: f64 = 1e-9;
/// Smallest cosine between the travel direction and a face-plane normal for
/// the travel to cross the plane. It is a cosine bound, not a distance.
const EPS_TRAVEL_CROSSING: f64 = 1e-6;
/// Largest departure of the cosine between two face-plane normals from 1, in
/// absolute value, that still counts as parallel planes.
const EPS_PLANE_PARALLEL: f64 = 1e-9;
/// Smallest distance in millimetres, along the travel direction, between the
/// start face plane and the end face plane.
const EPS_FACE_GAP: f64 = 1e-6;
/// Smallest distance in millimetres by which a work point lies ahead of the
/// profile plane.
const EPS_POINT_AHEAD: f64 = 1e-6;

/// The axes of the planar sketch the extrusion consumes.
fn profile_axes(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<crate::sketch::read::SketchAxes> {
    let [participant] = label.participants.references() else {
        return None;
    };
    let sketch = index
        .sketches
        .get(&(
            source.identity.segment_token.as_str(),
            participant.record_ordinal()?,
        ))?
        .as_ref()?;
    crate::sketch::project_placement(sketch, &index.transforms, &index.directions)
}

pub(super) fn work_point_plane(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    direction: &UnitVector3,
) -> Option<Termination> {
    let point = extent_target_point(source, index, ExtrusionSideSlots::FIRST)?;
    let direction_record = resolve_direction(source, 2, index)?;
    if direction_record.entity_flags != 0
        || direction_record.parameter.get() != 0.0
        || direction_record.extension.is_some_and(|value| value != 0)
    {
        return None;
    }
    let crate::sketch::read::SketchAxes {
        origin: profile_origin,
        normal,
        u_axis,
    } = profile_axes(source, label, index)?;
    let normal = normal.get();
    let travel = *direction.as_raw();
    let profile_origin = profile_origin.get();
    let ahead = point.origin.vector_from(profile_origin).dot(travel);
    if !(travel.dot(normal).abs() >= 1.0 - EPS_TRAVEL_NORMAL && ahead > EPS_POINT_AHEAD) {
        return None;
    }
    let oriented_normal = if travel.dot(normal) < 0.0 {
        normal.scale(-1.0)
    } else {
        normal
    };
    let plane = super::operation::PlaneFrame::new(point.origin, oriented_normal, u_axis.get())?;
    Some(Termination::ToPlane(PlaneTarget {
        plane,
        native: cadmpeg_core::text::NonBlankString::new(point.native)?,
        source: PlaneSource::WorkPoint,
    }))
}

/// Where the plane of a to-plane extent lies along the travel.
#[derive(Clone, Copy)]
enum PlaneSide {
    /// The plane lies ahead of the profile plane.
    Ahead,
    /// The plane lies behind the profile plane.
    Behind,
    /// The plane is not perpendicular to the travel, so it states no side.
    Slanted,
    /// The travel meets the plane at the profile origin.
    Unstated,
}

/// The side of the profile plane that the terminating plane lies on. A
/// perpendicular plane ahead of or behind the profile plane states the side of
/// the travel; any other plane states none.
fn plane_side(
    travel: UnitVector3,
    axes: &crate::sketch::read::SketchAxes,
    plane: &PlaneFrame,
) -> PlaneSide {
    let travel = *travel.as_raw();
    if plane.normal.get().dot(travel).abs() < 1.0 - EPS_PLANE_PARALLEL {
        return PlaneSide::Slanted;
    }
    let offset = plane
        .origin
        .get()
        .vector_from(axes.origin.get())
        .dot(travel);
    if offset.abs() <= EPS_POINT_AHEAD {
        PlaneSide::Unstated
    } else if offset > 0.0 {
        PlaneSide::Ahead
    } else {
        PlaneSide::Behind
    }
}

/// The bodies an extrusion acts on, as its result collection names them: a new
/// body names the body it makes, and a cut, join, or intersection names the
/// bodies it changes. An empty operand when the collection is absent or holds a
/// record that is not a surface-body wrapper.
pub(super) fn target_bodies(
    source: &PmDcFeature,
    collection: Option<usize>,
    index: &ProjectionIndex<'_>,
) -> crate::feature::maps::BodyOperand {
    let empty = || crate::feature::maps::BodyOperand::set(Vec::new());
    let Some(collection) = collection else {
        return empty();
    };
    let Some(items) = references(
        source,
        collection,
        PmDcFeatureReferenceFamily::ObjectCollection,
        index,
    ) else {
        return empty();
    };
    let token = source.identity.segment_token.as_str();
    let mut names = Vec::new();
    for reference in items.references() {
        let Some(body) = resolve_property(token, reference.index(), index) else {
            return empty();
        };
        if !matches!(body.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }) {
            return empty();
        }
        names.push(body.id());
    }
    match slot_property(source, collection, index) {
        Some(group) => crate::feature::maps::BodyOperand::grouped(group.id(), names),
        None => empty(),
    }
}

/// The wrapper records that new-body solid extrusions store in their result
/// collections, each with the history position of its extrusion.
pub(super) fn solid_result_wrappers<'a>(
    features: &'a [PmDcFeature],
    is_extrusion: impl Fn(&PmDcFeature) -> bool,
    properties: &std::collections::HashMap<(&'a str, u32), Option<&'a super::PmDcFeatureProperty>>,
    positions: &std::collections::HashMap<(&'a str, u32), u64>,
) -> std::collections::HashMap<(&'a str, u32), u64> {
    let mut wrappers = std::collections::HashMap::new();
    for feature in features.iter().filter(|feature| is_extrusion(feature)) {
        let token = feature.identity.segment_token.as_str();
        let Some(&position) = positions.get(&(token, feature.identity.record_ordinal)) else {
            continue;
        };
        let property = |slot: usize| {
            let ordinal = feature
                .properties
                .references()
                .get(slot)?
                .record_ordinal()?;
            properties.get(&(token, ordinal))?.as_ref().copied()
        };
        let new_body = property(0).is_some_and(|operation| {
            operation.identity.type_id.as_str()
                == crate::pmdc::type_id_string(super::PART_OPERATION_TYPE)
                && matches!(
                    operation.kind,
                    PmDcFeaturePropertyKind::Enumeration {
                        family: PmDcFeatureEnumFamily::PartOperation,
                        type_value: 5,
                        value: 1,
                    }
                )
        });
        let Some(PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::ObjectCollection,
            items,
        }) = property(26).map(|collection| &collection.kind)
        else {
            continue;
        };
        if new_body {
            wrappers.extend(
                items
                    .references()
                    .iter()
                    .filter_map(|reference| Some(((token, reference.record_ordinal()?), position))),
            );
        }
    }
    wrappers
}

/// Whether slot 14 of a surface extrusion is null or selects the surface-body
/// wrapper of a solid body that a new-body solid extrusion at an earlier
/// history position created. The wrapper differs from the slot-16 result
/// wrapper.
pub(super) fn surface_input_is_solid(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> bool {
    let slots = source.properties.references();
    let Some(input) = slots.get(14).filter(|slot| slot.index() != 0) else {
        return true;
    };
    let token = source.identity.segment_token.as_str();
    let (Some(ordinal), Some(result)) = (
        input.record_ordinal(),
        slots.get(16).and_then(|slot| slot.record_ordinal()),
    ) else {
        return false;
    };
    let Some(&position) = index
        .positions
        .get(&(token, source.identity.record_ordinal))
    else {
        return false;
    };
    ordinal != result
        && index
            .solid_wrappers
            .get(&(token, ordinal))
            .is_some_and(|&created| created < position)
        && super::resolve_property(token, input.index(), index).is_some_and(|wrapper| {
            matches!(wrapper.kind, PmDcFeaturePropertyKind::SurfaceBody { .. })
        })
}

pub(super) fn indexed_operands(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    output: Output,
) -> Option<Operands> {
    let operation = enum16(source, 0, PmDcFeatureEnumFamily::PartOperation, index)?;
    let op = match (output, operation) {
        (Output::Solid, 1) | (Output::Surface, SURFACE_OPERATION) => BodyBoolean::NewBody,
        (Output::Solid, 2) => BodyBoolean::Cut,
        (Output::Solid, 3) => BodyBoolean::Join,
        (Output::Solid, 4) => BodyBoolean::Intersect,
        _ => return None,
    };
    let direction_record = resolve_direction(source, 2, index)?;
    let mut direction = cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(
        direction_record.direction[0].get(),
        direction_record.direction[1].get(),
        direction_record.direction[2].get(),
    ))?;
    if boolean(source, 3, index)? {
        direction = direction.reversed();
    }
    let extent_value = if label.class_id() == super::sheet_cut::CLASS_ID {
        super::sheet_cut::extent(source, index)?
    } else {
        enum16(source, 6, PmDcFeatureEnumFamily::Extent, index)?
    };
    let symmetric = boolean(source, 7, index)?;
    let second_extent = source
        .properties
        .references()
        .get(29)
        .is_some_and(|reference| reference.index() != 0);
    let first = extrusion_side(
        source,
        index,
        ExtrusionSideSlots::FIRST,
        extent_value,
        label,
        &direction,
    )?;
    // A to-plane extent runs towards its plane, whichever side of the profile
    // plane the plane lies on. The reverse Boolean does not state that side.
    let mut plane_side_assumed = false;
    if extent_value == EXTENT_TO {
        if let Termination::ToPlane(target) = &first.termination {
            match profile_axes(source, label, index)
                .map(|axes| plane_side(direction, &axes, &target.plane))
            {
                Some(PlaneSide::Ahead) => {}
                Some(PlaneSide::Behind) => direction = direction.reversed(),
                Some(PlaneSide::Slanted | PlaneSide::Unstated) | None => {
                    plane_side_assumed = true;
                }
            }
        }
    }
    let origin = if matches!(extent_value, EXTENT_FROM_TO | EXTENT_FROM_PLANE_DISTANCE) {
        ExtrudeOrigin::Plane(extent_target_plane(source, index, 8, 10, 17)?)
    } else {
        ExtrudeOrigin::ProfilePlane
    };
    let extent = match (extent_value, symmetric, second_extent) {
        (EXTENT_SYMMETRIC_DISTANCE | EXTENT_THROUGH_ALL, true, false) => Extent::Symmetric(first),
        (EXTENT_SYMMETRIC_DISTANCE, false, _) | (_, true, true) => return None,
        (_, true, false) => return None,
        (_, false, true) => {
            let second_value = enum16(source, 29, PmDcFeatureEnumFamily::Extent, index)?;
            if !matches!(
                second_value,
                EXTENT_DISTANCE | EXTENT_TO_NEXT | EXTENT_THROUGH_ALL
            ) || extent_value == EXTENT_FROM_TO
            {
                return None;
            }
            Extent::Two {
                first,
                second: extrusion_side(
                    source,
                    index,
                    ExtrusionSideSlots::SECOND,
                    second_value,
                    label,
                    &direction,
                )?,
            }
        }
        (_, false, false) => Extent::One(first),
    };
    if output == Output::Surface
        && !surface_extent(&origin, &extent, &direction, || {
            profile_corners(source, label, index)
        })
    {
        return None;
    }
    // The solid body of slot 14 bounds a through-all extent; no other extent
    // reads it.
    if output == Output::Surface
        && source
            .properties
            .references()
            .get(14)
            .is_some_and(|slot| slot.index() != 0)
        && !matches!(
            &extent,
            Extent::One(Side {
                termination: Termination::ThroughAll,
                ..
            })
        )
    {
        return None;
    }
    let profile_normal = (|| {
        if !native_direction_controls(
            direction_record.entity_flags,
            direction_record.parameter.get(),
            direction_record.extension,
        ) {
            return None;
        }
        let axes = profile_axes(source, label, index)?;
        normal_sense(direction, axes.normal.get())
    })();
    Some(Operands {
        profile_normal,
        op,
        direction,
        origin,
        extent,
        plane_side_assumed,
    })
}

/// The sketches, by record key, that hold a record which is not a construction
/// line and has no neutral entity: a native line, a block instance, an arc
/// whose end is off its circle or an entity whose id cannot be minted. The
/// neutral curves of such a sketch do not bound its profile.
pub(crate) fn incomplete_sketches<'a>(
    raw: &'a [crate::sketch::PmDcSketchEntity],
    neutral: &[crate::sketch::read::ReadEntity],
) -> HashSet<(&'a str, u32)> {
    let projected = neutral
        .iter()
        .filter_map(|entity| entity.native_ref.as_deref())
        .collect::<HashSet<_>>();
    raw.iter()
        .filter(|entity| {
            !crate::sketch::marks_construction(entity) && !projected.contains(entity.id().as_str())
        })
        .filter_map(|entity| {
            Some((
                entity.identity.segment_token.as_str(),
                entity.sketch.index().checked_sub(1)?,
            ))
        })
        .collect()
}

/// The model-space corners of the bounding boxes of the non-construction
/// curves of the profile sketch. Every point of the profile lies inside the
/// hull of these corners. `None` when the sketch is unplaced, holds a record
/// without a neutral entity (see [`incomplete_sketches`]), or holds a curve
/// kind whose box this function does not evaluate (points, lines, circles and
/// arcs).
fn profile_corners(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<Vec<Vector3>> {
    use cadmpeg_ir::design::ops::sketch::PlanarCurve as Curve;
    let [participant] = label.participants.references() else {
        return None;
    };
    let token = source.identity.segment_token.as_str();
    let sketch = index
        .sketches
        .get(&(token, participant.record_ordinal()?))?
        .as_ref()?;
    let sketch_key = (token, participant.record_ordinal()?);
    if index.incomplete_sketches.contains(&sketch_key) {
        return None;
    }
    let neutral = index.sketch_ids.get(sketch.id().as_str())?;
    let crate::sketch::read::SketchAxes {
        origin,
        normal,
        u_axis,
    } = crate::sketch::project_placement(sketch, &index.transforms, &index.directions)?;
    let (origin, normal, u_axis) = (origin.get(), normal.get(), u_axis.get());
    let v_axis = normal.cross(u_axis);
    let at = |u: f64, v: f64| {
        let point = origin.translated(u_axis, u).translated(v_axis, v);
        Vector3::new(point.x, point.y, point.z)
    };
    let mut corners = Vec::new();
    for entity in index.neutral_entities.values() {
        if entity.sketch != *neutral || entity.construction {
            continue;
        }
        match entity.curve.planar.as_ref()? {
            Curve::Point(position) => {
                let position = position.get();
                corners.push(at(position.u, position.v));
            }
            Curve::Line { start, end } => {
                let (start, end) = (start.get(), end.get());
                corners.push(at(start.u, start.v));
                corners.push(at(end.u, end.v));
            }
            // The box of the full circle contains every arc of it.
            Curve::Circle { center, radius } | Curve::Arc { center, radius, .. } => {
                let center = center.get();
                let reach = radius.get();
                for (du, dv) in [(-1.0, -1.0), (-1.0, 1.0), (1.0, -1.0), (1.0, 1.0)] {
                    corners.push(at(center.u + du * reach, center.v + dv * reach));
                }
            }
            _ => return None,
        }
    }
    Some(corners)
}

/// The surface extrusion extents that the format model defines: one side from
/// the profile plane, through all or to a plane face; or from a start face to
/// an end face, where the travel direction crosses both planes and the travel
/// line through every profile point meets the start plane before the end
/// plane by more than [`EPS_FACE_GAP`]. The distance between the two meeting
/// points is affine in the profile point, so the corners of the profile
/// curve boxes bound it. Without profile corners, parallel planes are ordered
/// at the start plane origin, where their point-independent gap is exact.
fn surface_extent(
    origin: &ExtrudeOrigin,
    extent: &Extent,
    travel: &UnitVector3,
    profile_corners: impl FnOnce() -> Option<Vec<Vector3>>,
) -> bool {
    let Extent::One(Side { termination, .. }) = extent else {
        return false;
    };
    match (origin, termination) {
        (
            ExtrudeOrigin::ProfilePlane,
            Termination::ThroughAll
            | Termination::ToPlane(PlaneTarget {
                source: PlaneSource::FaceSurface,
                ..
            }),
        ) => true,
        (
            ExtrudeOrigin::Plane(PlaneTarget {
                plane: from,
                source: PlaneSource::FaceSurface,
                ..
            }),
            Termination::ToPlane(PlaneTarget {
                plane: to,
                source: PlaneSource::FaceSurface,
                ..
            }),
        ) => {
            let travel = *travel.as_raw();
            let (from_normal, to_normal) = (from.normal.get(), to.normal.get());
            let (from_origin, to_origin) = (from.origin.get(), to.origin.get());
            let (from_toward, to_toward) = (from_normal.dot(travel), to_normal.dot(travel));
            if from_toward.abs() <= EPS_TRAVEL_CROSSING || to_toward.abs() <= EPS_TRAVEL_CROSSING {
                return false;
            }
            let parallel = from_normal.dot(to_normal).abs() >= 1.0 - EPS_PLANE_PARALLEL;
            let points = match profile_corners() {
                Some(corners) if !corners.is_empty() => corners,
                _ if parallel => {
                    vec![Vector3::new(from_origin.x, from_origin.y, from_origin.z)]
                }
                _ => return false,
            };
            // Travel from the point to each plane; the planes are met in the
            // order start, end when the end distance exceeds the start distance.
            let meets =
                |origin: cadmpeg_ir::math::Point3, normal: Vector3, toward: f64, p: Vector3| {
                    Vector3::new(origin.x - p.x, origin.y - p.y, origin.z - p.z).dot(normal)
                        / toward
                };
            points.iter().all(|point| {
                meets(to_origin, to_normal, to_toward, *point)
                    - meets(from_origin, from_normal, from_toward, *point)
                    > EPS_FACE_GAP
            })
        }
        _ => false,
    }
}

pub(super) fn native_profile(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<super::maps::ProfileRead> {
    let slots = source.properties.references();
    if label.class_id() != super::sheet_cut::CLASS_ID && slots.get(23)? != slots.get(1)? {
        return None;
    }
    let [participant] = label.participants.references() else {
        return None;
    };
    let token = source.identity.segment_token.as_str();
    let sketch = index
        .sketches
        .get(&(token, participant.record_ordinal()?))?
        .as_ref()?;
    if index.sketch_ids.contains_key(sketch.id().as_str()) {
        return None;
    }
    let patch = super::slot_property(source, 1, index)?;
    if patch.identity.type_id.as_str() != crate::pmdc::type_id_string(super::BOUNDARY_PATCH_TYPE) {
        return None;
    }
    let boundary = references(source, 1, PmDcFeatureReferenceFamily::BoundaryPatch, index)?;
    let selection_type = crate::pmdc::type_id_string(super::PROFILE_SELECTION_TYPE);
    let mut distinct = HashSet::new();
    if boundary.references().is_empty()
        || !boundary.references().iter().all(|reference| {
            if !distinct.insert(reference.index()) {
                return false;
            }
            let Some(property) = resolve_property(token, reference.index(), index) else {
                return false;
            };
            if property.identity.type_id.as_str() != selection_type {
                return false;
            }
            let PmDcFeaturePropertyKind::ProfileSelection {
                entity_link,
                value: 0,
            } = property.kind
            else {
                return false;
            };
            entity_link
                .record_ordinal()
                .is_some_and(|ordinal| index.entity_style_links.contains(&(token, ordinal)))
        })
    {
        return None;
    }
    let direction = resolve_direction(source, 2, index)?;
    if !native_direction_controls(
        direction.entity_flags,
        direction.parameter.get(),
        direction.extension,
    ) {
        return None;
    }
    let text = super::slot_property(source, 1, index)?.id();
    Some(super::maps::ProfileRead::Native(text))
}

pub(super) fn native_direction_controls(
    flags: u32,
    parameter: f64,
    extension: Option<u32>,
) -> bool {
    flags == 0 && parameter == 0.0 && extension.is_none_or(|value| value == 0)
}

pub(super) fn profile_loss() -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::InventorLossCode::FeatureExtrusionProfileNative.note(
        "Extrusion retains its boundary-patch profile selection; the consumed planar sketch has no closed neutral graph.",
    )
}

pub(super) fn operand_loss() -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::InventorLossCode::FeatureExtrusionOperandsNative
        .note("Extrusion construction operands remain in the native feature definition.")
}

/// The zero-control fixed fields shared by a plane and a parametric face
/// surface: three null references, the version-dependent extension, state 1.
pub(super) fn zero_surface_controls(
    version: u8,
    references: [crate::pmdc::PmDcReference; 3],
    extension: Option<u32>,
    state: u8,
) -> bool {
    references == [crate::pmdc::PmDcReference::from_packed(0); 3]
        && extension == (version >= super::SURFACE_EXTENSION_FIRST_MAJOR).then_some(0)
        && state == 1
}

pub(super) fn plane_surface_controls(
    version: u8,
    references: [crate::pmdc::PmDcReference; 3],
    extension: Option<u32>,
    state: u8,
    form: u32,
    value: u32,
) -> bool {
    zero_surface_controls(version, references, extension, state)
        && form == super::PLANE_SURFACE_FORM
        && value == 0
}

fn normal_sense(direction: UnitVector3, normal: Vector3) -> Option<bool> {
    let travel = *direction.as_raw();
    (travel.cross(normal).norm() <= EPS_TRAVEL_NORMAL).then_some(travel.dot(normal) < 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_normal_sense_requires_parallel_travel() {
        assert_eq!(
            normal_sense(UnitVector3::Z_AXIS, Vector3::new(0.0, 0.0, 1.0)),
            Some(false)
        );
        assert_eq!(
            normal_sense(UnitVector3::Z_AXIS.reversed(), Vector3::new(0.0, 0.0, 1.0)),
            Some(true)
        );
        assert_eq!(
            normal_sense(UnitVector3::X_AXIS, Vector3::new(0.0, 0.0, 1.0)),
            None
        );
    }
}
