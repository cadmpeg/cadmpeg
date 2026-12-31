// SPDX-License-Identifier: Apache-2.0
//! Extrusion operands and native profile selections.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashSet;

use cadmpeg_ir::scalar::UnitVector3;

use super::operation::{
    BodyBoolean, Extent, ExtrudeOrigin, FaceSelection, Operation, PlaneSource, PlaneTarget, Side,
    Termination,
};
use super::{
    boolean, enum16, extent_target_plane, extent_target_point, extrusion_side, references,
    resolve_direction, resolve_property, slot_property, ExtrusionSideSlots, PmDcFeature,
    PmDcFeatureEnumFamily, PmDcFeaturePropertyKind, PmDcFeatureReferenceFamily, ProjectionIndex,
    EXTENT_DISTANCE, EXTENT_FROM_PLANE_DISTANCE, EXTENT_FROM_TO, EXTENT_SYMMETRIC_DISTANCE,
    EXTENT_THROUGH_ALL, EXTENT_TO, EXTENT_TO_NEXT,
};
use crate::label::PmDcFeatureLabel;
use crate::sketch::read::PlaneFrame;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::regions::linear_form::{LinearForm, Side as LimitSide};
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
        losses.push(super::sheet_cut::layout_loss());
        losses.extend(super::sheet_cut::control_losses(source, index));
    }
    if projected.is_none() {
        losses.push(operand_loss());
    }
    let operations = index.operations.borrow();
    if let (Some(Ok(_)), Some(operation)) = (&projected, operations.get(&source.id())) {
        if operation.has_native_section() {
            losses.push(profile_loss());
        }
        for _ in 0..selected_face_targets(operation, FaceSelection::Surface) {
            losses.push(crate::loss::InventorLossCode::FeatureExtrusionTargetFaceNative.note(
                "Extrusion target retains its parametric surface record as a native face selection; the stored parameters do not identify the body face.",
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
    if projected.is_none() {
        losses.push(operand_loss());
    }
    let operations = index.operations.borrow();
    if let (Some(Ok(_)), Some(operation)) = (&projected, operations.get(&source.id())) {
        if operation.has_native_section() {
            losses.push(profile_loss());
        }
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

pub(super) fn terminations(operation: &Operation) -> Vec<&Termination> {
    let Operation::Extrude { extent, .. } = operation else {
        return Vec::new();
    };
    match extent.as_ref() {
        Extent::One(side) | Extent::Symmetric(side) => vec![&side.termination],
        Extent::Two { first, second } => vec![&first.termination, &second.termination],
    }
}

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
    pub(super) plane_side_assumed: bool,
}

const SURFACE_OPERATION: u16 = 5;

const EPS_TRAVEL_CROSSING: f64 = 1e-6;
const EPS_PLANE_PARALLEL: f64 = 1e-9;
const EPS_FACE_GAP: f64 = 1e-6;
const EPS_POINT_AHEAD: f64 = 1e-6;

fn profile_axes(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<PlaneFrame> {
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
    if !resolve_direction(source, 2, index)?.is_plain() {
        return None;
    }
    let PlaneFrame {
        origin: profile_origin,
        normal,
        u_axis,
    } = profile_axes(source, label, index)?;
    let travel = *direction.as_raw();
    let profile_origin = profile_origin.get();
    let ahead = point.origin.vector_from(profile_origin).dot(travel);
    let reversed = (ahead > EPS_POINT_AHEAD)
        .then(|| ExtrudeDirection::reversal_against_normal(*direction, normal))??;
    let oriented_normal = Vector3::from(if reversed { normal.negated() } else { normal });
    let plane = PlaneFrame::new(point.origin, oriented_normal, u_axis.into())?;
    Some(Termination::ToPlane(PlaneTarget {
        plane,
        native: cadmpeg_core::text::NonBlankString::new(point.native)?,
        source: PlaneSource::WorkPoint,
    }))
}

fn plane_is_ahead(
    travel: UnitVector3,
    axes: &PlaneFrame,
    profile: Option<&(FrameValue, Vec<&PlanarCurve>)>,
    plane: &PlaneFrame,
) -> Option<bool> {
    let travel = *travel.as_raw();
    let range = profile
        .and_then(|(frame, curves)| {
            distance_to(plane, frame, travel)?.range_over(curves.iter().copied())
        })
        .or_else(|| {
            let offset = plane.origin.get().vector_from(axes.origin.get());
            cadmpeg_ir::topology::parallel::directions(
                plane.normal,
                cadmpeg_ir::scalar::UnitVector3::normalized(travel)?,
                (2.0 * EPS_PLANE_PARALLEL).sqrt(),
            )
            .is_some()
            .then(|| [offset.dot(travel); 2])
        })?;
    LimitSide::of(range, EPS_POINT_AHEAD).positive()
}

fn distance_to(plane: &PlaneFrame, frame: &FrameValue, travel: Vector3) -> Option<LinearForm> {
    let plane = (plane.origin.get(), *plane.normal.as_raw());
    LinearForm::along_to_plane(frame, travel, plane, EPS_TRAVEL_CROSSING)
}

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
                == crate::pmdc::type_id_string(crate::pmdc::class_offsets::PART_OPERATION_TYPE)
                && operation.part_operation() == Some(1)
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
        (Output::Solid, code) => BodyBoolean::from_code(code)?,
        (Output::Surface, SURFACE_OPERATION) => BodyBoolean::NewBody,
        (Output::Surface, _) => return None,
    };
    let direction_record = resolve_direction(source, 2, index)?;
    let mut direction = direction_record.unit()?;
    if boolean(source, 3, index)? {
        direction = direction.reversed();
    }
    let extent_value = if label.class_id() == super::sheet_cut::CLASS_ID {
        super::sheet_cut::extent(source, index)?
    } else {
        enum16(source, 6, PmDcFeatureEnumFamily::Extent, index)?
    };
    let symmetric = boolean(source, 7, index)?;
    let second_extent = source.slot_is_set(29);
    let first = extrusion_side(
        source,
        index,
        ExtrusionSideSlots::FIRST,
        extent_value,
        label,
        &direction,
    )?;
    let mut plane_side_assumed = false;
    if extent_value == EXTENT_TO {
        if let Termination::ToPlane(target) = &first.termination {
            let ahead = profile_axes(source, label, index).and_then(|axes| {
                let profile = profile_curves(source, label, index);
                plane_is_ahead(direction, &axes, profile.as_ref(), &target.plane)
            });
            match ahead {
                Some(true) => {}
                Some(false) => direction = direction.reversed(),
                None => plane_side_assumed = true,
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
            profile_curves(source, label, index)
        })
    {
        return None;
    }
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
        if !direction_record.is_plain() {
            return None;
        }
        let axes = profile_axes(source, label, index)?;
        let normal = axes.normal;
        ExtrudeDirection::reversal_against_normal(direction, normal)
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

fn selected_profile_curves<'a>(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    profile: &crate::feature::maps::ProfileRead,
    index: &'a ProjectionIndex<'_>,
) -> Option<(FrameValue, Vec<&'a PlanarCurve>)> {
    let axes = profile_axes(source, label, index)?;
    let frame =
        FrameValue::from_normal_and_u_axis(axes.origin, axes.normal.into(), axes.u_axis.into())?;
    let mut ids = Vec::new();
    match profile {
        crate::feature::maps::ProfileRead::Entities { entities, .. } => {
            ids.extend(
                entities
                    .iter()
                    .map(cadmpeg_ir::design::ids::SketchEntityId::as_str),
            );
        }
        crate::feature::maps::ProfileRead::Regions { regions, .. } => {
            for region in regions {
                match region {
                    crate::feature::maps::RegionRead::Loops { outer, holes } => {
                        ids.extend(
                            outer
                                .iter()
                                .map(cadmpeg_ir::design::ids::SketchEntityId::as_str),
                        );
                        ids.extend(
                            holes
                                .iter()
                                .flatten()
                                .map(cadmpeg_ir::design::ids::SketchEntityId::as_str),
                        );
                    }
                    crate::feature::maps::RegionRead::Trimmed { outer, holes } => {
                        ids.extend(outer.iter().map(|piece| piece.entity.as_str()));
                        ids.extend(holes.iter().flatten().map(|piece| piece.entity.as_str()));
                    }
                }
            }
        }
        crate::feature::maps::ProfileRead::Native(_)
        | crate::feature::maps::ProfileRead::Selection { .. } => return None,
    }
    if ids.is_empty() {
        return None;
    }
    let curves = ids
        .into_iter()
        .map(|id| index.neutral_entities.get(id)?.curve.planar.as_ref())
        .collect::<Option<Vec<_>>>()?;
    Some((frame, curves))
}

/// Resolves the terminating-plane side from the selected profile curves when
/// the whole-sketch check could not decide it (for example, because unused
/// curves in the sketch were incomplete or crossed the terminating plane).
///
/// Returns `true` when the side remains assumed.
pub(super) fn refine_plane_side(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    profile: &crate::feature::maps::ProfileRead,
    extent: &Extent,
    direction: &mut UnitVector3,
    profile_normal: &mut Option<bool>,
    index: &ProjectionIndex<'_>,
) -> bool {
    let (Extent::One(first) | Extent::Two { first, .. }) = extent else {
        return true;
    };
    let Termination::ToPlane(target) = &first.termination else {
        return true;
    };
    let ahead = profile_axes(source, label, index).and_then(|axes| {
        let selected = selected_profile_curves(source, label, profile, index)?;
        plane_is_ahead(*direction, &axes, Some(&selected), &target.plane)
    });
    match ahead {
        Some(true) => false,
        Some(false) => {
            *direction = direction.reversed();
            *profile_normal = profile_normal.map(|reversed| !reversed);
            false
        }
        None => true,
    }
}

fn profile_curves<'a>(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &'a ProjectionIndex<'_>,
) -> Option<(FrameValue, Vec<&'a PlanarCurve>)> {
    let [participant] = label.participants.references() else {
        return None;
    };
    let sketch_key = (
        source.identity.segment_token.as_str(),
        participant.record_ordinal()?,
    );
    let sketch = index.sketches.get(&sketch_key)?.as_ref()?;
    if index.incomplete_sketches.contains(&sketch_key) {
        return None;
    }
    let neutral = index.sketch_ids.get(sketch.id().as_str())?;
    let axes = profile_axes(source, label, index)?;
    let frame =
        FrameValue::from_normal_and_u_axis(axes.origin, axes.normal.into(), axes.u_axis.into())?;
    let curves = index
        .neutral_entities
        .values()
        .filter(|entity| entity.sketch == *neutral && !entity.is_construction())
        .map(|entity| entity.curve.planar.as_ref())
        .collect::<Option<_>>()?;
    Some((frame, curves))
}

fn surface_extent<'a>(
    origin: &ExtrudeOrigin,
    extent: &Extent,
    travel: &UnitVector3,
    profile: impl FnOnce() -> Option<(FrameValue, Vec<&'a PlanarCurve>)>,
) -> bool {
    if let Extent::Symmetric(Side {
        termination: Termination::Blind(_),
        draft: None,
        ..
    }) = extent
    {
        return matches!(origin, ExtrudeOrigin::ProfilePlane);
    }
    let Extent::One(Side {
        termination, draft, ..
    }) = extent
    else {
        return false;
    };
    match (origin, termination) {
        (ExtrudeOrigin::ProfilePlane, Termination::Blind(_)) if draft.is_none() => true,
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
            let (from_normal, to_normal) = (*from.normal.as_raw(), *to.normal.as_raw());
            let to_toward = to_normal.dot(travel);
            if from_normal.dot(travel).abs() <= EPS_TRAVEL_CROSSING
                || to_toward.abs() <= EPS_TRAVEL_CROSSING
            {
                return false;
            }
            let least = profile()
                .and_then(|(frame, curves)| {
                    let to_form = distance_to(to, &frame, travel)?;
                    let from_form = distance_to(from, &frame, travel)?;
                    let gap = LinearForm {
                        constant: to_form.constant - from_form.constant,
                        slope: [
                            to_form.slope[0] - from_form.slope[0],
                            to_form.slope[1] - from_form.slope[1],
                        ],
                    };
                    let [least, _] = gap.range_over(curves)?;
                    Some(least)
                })
                .or_else(|| {
                    let between = to.origin.get().vector_from(from.origin.get());
                    cadmpeg_ir::topology::parallel::directions(
                        from.normal,
                        to.normal,
                        (2.0 * EPS_PLANE_PARALLEL).sqrt(),
                    )
                    .is_some()
                    .then(|| between.dot(to_normal) / to_toward)
                });
            least.is_some_and(|least| least > EPS_FACE_GAP)
        }
        _ => false,
    }
}

pub(super) fn boundary_patch_is_single_or_repeated(slots: &[crate::pmdc::PmDcReference]) -> bool {
    let (Some(repeated), Some(profile)) = (slots.get(23), slots.get(1)) else {
        return false;
    };
    repeated.index() == 0 || repeated == profile
}

pub(super) fn native_profile(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<super::maps::ProfileRead> {
    let slots = source.properties.references();
    if label.class_id() != super::sheet_cut::CLASS_ID
        && !boundary_patch_is_single_or_repeated(slots)
    {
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
    if !crate::pmdc::type_id_eq(
        patch.identity.type_id.as_str(),
        crate::pmdc::class_offsets::BOUNDARY_PATCH_TYPE,
    ) {
        return None;
    }
    super::boundary_selections(
        source,
        1,
        index,
        true,
        Some(crate::pmdc::class_offsets::PROFILE_SELECTION_TYPE),
    )?;
    if !resolve_direction(source, 2, index)?.is_plain() {
        return None;
    }
    let text = patch.id();
    Some(super::maps::ProfileRead::Native(text))
}

pub(super) fn profile_loss() -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::InventorLossCode::FeatureExtrusionProfileNative.note(
        "Extrusion retains its boundary-patch profile selection; a selected ring does not join a projected curve of the consumed sketch.",
    )
}

pub(super) fn operand_loss() -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::InventorLossCode::FeatureExtrusionOperandsNative
        .note("Extrusion construction operands remain in the native feature definition.")
}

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
