// SPDX-License-Identifier: Apache-2.0
//! Resolved reference planes.

use crate::feature_list::{feature_id, feature_indices, keep_native, Kind, Listed, ListedIndex};
use crate::layout::{
    reference_plane, reference_plane_construction, reference_plane_construction_current,
    reference_plane_display,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::TypeTable;
use crate::psm::{Cluster, Object};
use crate::slots::{
    double_object, has_slot_header, is, scalar_object, typed_one_slot, vec3_at, SIDE_AGAINST,
    SIDE_ALONG,
};
use crate::units::MM_PER_M;
use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, InputReference, InputRole, PlaneValue, PostStep,
    Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{
    Anchor, OrderedSelection, PickTarget, Picked, PrincipalEntity,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::topology::Sense;
use cadmpeg_ir::units::reference::ReferenceRule;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use std::collections::BTreeMap;

mod parents;

pub(crate) const REF_PLANE_CLASS: &str = "ReferencePlaneObject";
const EPS_NORMAL_UNIT: f64 = 1e-6;
const EPS_OFFSET_MM: f64 = 1e-3;
const EPS_RECT_M: f64 = 1e-6;
const EPS_RECT_CLOSED: f64 = 1e-9;
/// Five-point closed display rectangle (`f64[3]` stride 24) (§8.2).
const RECT_POINTS: usize = 5;
const RECT_POINT_BYTES: usize = 24;
/// Slot header `(0x10, 0x8000_0000)` and trailing scalar slot offsets for older
/// construction slots (§8.2). Kept outside `layout.rs` so the generated layout
/// table stays synchronized with `docs/layouts/solidedge.toml`.
const OLDER_SLOT_HEADER: usize = 430;
const OLDER_VALUE_OFFSET: usize = 550;
const OLDER_SIDE_OFFSET: usize = 578;
const OLDER_OPTION_OFFSET: usize = 606;
const SLOT_HEADER_BYTES: usize = 8;
const SELECTOR_PARALLEL_OFFSET: f64 = 11.0;
const SELECTOR_ANGLE: f64 = 12.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConstructionOffsets {
    kind: usize,
    first_parent: usize,
    second_parent: usize,
    third_parent: usize,
    value: Option<usize>,
    side: Option<usize>,
    option: Option<usize>,
}

fn construction_offsets(bytes: &[u8]) -> Option<ConstructionOffsets> {
    if let Some(end) = crate::proxy::counted_name_end(bytes, b"JMCreateReferencePlane\0") {
        use crate::layout::reference_plane_parent_slots as slots;
        return Some(ConstructionOffsets {
            kind: end.checked_add(slots::KIND)?,
            first_parent: end.checked_add(slots::FIRST_PARENT)?,
            second_parent: end.checked_add(slots::SECOND_PARENT)?,
            third_parent: end.checked_add(slots::EDGE)?,
            value: end.checked_add(slots::MEASURE),
            side: end.checked_add(slots::SIDE),
            option: end.checked_add(slots::EDGE_SENSE),
        });
    }

    fixed_construction_offsets(bytes)
}

fn fixed_construction_offsets(bytes: &[u8]) -> Option<ConstructionOffsets> {
    if has_slot_header(bytes, reference_plane_construction_current::SLOT_TAG) {
        Some(ConstructionOffsets {
            kind: reference_plane_construction_current::KIND,
            first_parent: reference_plane_construction_current::FIRST_PARENT,
            second_parent: reference_plane_construction_current::SECOND_PARENT,
            third_parent: reference_plane_construction_current::THIRD_PARENT,
            value: Some(reference_plane_construction_current::VALUE),
            side: Some(reference_plane_construction_current::SIDE),
            option: Some(reference_plane_construction_current::OPTION),
        })
    } else if has_slot_header(bytes, OLDER_SLOT_HEADER) {
        let has_tail = bytes.len() > OLDER_VALUE_OFFSET - SLOT_HEADER_BYTES;
        Some(ConstructionOffsets {
            kind: reference_plane_construction::KIND,
            first_parent: reference_plane_construction::FIRST_PARENT,
            second_parent: reference_plane_construction::SECOND_PARENT,
            third_parent: reference_plane_construction::THIRD_PARENT,
            value: has_tail.then_some(OLDER_VALUE_OFFSET),
            side: has_tail.then_some(OLDER_SIDE_OFFSET),
            option: has_tail.then_some(OLDER_OPTION_OFFSET),
        })
    } else {
        None
    }
}

pub(crate) fn plane(object: &Object<'_>) -> Result<Construction<kinds::Plane>, String> {
    let point = vec3_at(object.bytes, reference_plane::POINT).ok_or_else(|| {
        "the reference-plane point slot 13 does not hold a finite value".to_owned()
    })?;
    let normal = vec3_at(object.bytes, reference_plane::NORMAL).ok_or_else(|| {
        "the reference-plane normal slot 37 does not hold a finite value".to_owned()
    })?;
    if (normal.norm() - 1.0).abs() > EPS_NORMAL_UNIT {
        return Err("the reference-plane normal slot 37 is not a unit vector".to_owned());
    }
    let origin = finite_point(Vector3::new(
        point.x * MM_PER_M,
        point.y * MM_PER_M,
        point.z * MM_PER_M,
    ))?;
    let normal = UnitVector3::normalized(normal)
        .ok_or_else(|| "the reference-plane normal slot 37 is not a unit vector".to_owned())?;
    let stored_x = vec3_at(object.bytes, reference_plane_display::X_AXIS)
        .filter(|candidate| {
            (candidate.norm() - 1.0).abs() <= EPS_NORMAL_UNIT
                && candidate.dot(*normal.as_raw()).abs() <= EPS_NORMAL_UNIT
        })
        .and_then(|candidate| normal.perpendicular_direction(candidate));
    let x_axis = stored_x.unwrap_or_else(|| ReferenceRule::SOLID_EDGE_PLANE.direction(normal));
    Ok(Construction::<kinds::Plane> {
        resolved: Some(PlaneValue {
            origin,
            normal,
            x_axis,
        }),
        ..Construction::default()
    })
}

fn display_settings(object: &Object<'_>) -> NativeOptions {
    let mut settings = BTreeMap::new();
    let Some(point) = vec3_at(object.bytes, reference_plane::POINT) else {
        return settings;
    };
    let Some(normal) = vec3_at(object.bytes, reference_plane::NORMAL) else {
        return settings;
    };
    let mut corners = Vec::with_capacity(RECT_POINTS);
    for index in 0..RECT_POINTS {
        let Some(corner) = index
            .checked_mul(RECT_POINT_BYTES)
            .and_then(|step| reference_plane_display::RECT_CORNER_0.checked_add(step))
            .and_then(|offset| vec3_at(object.bytes, offset))
        else {
            return settings;
        };
        corners.push(corner);
    }
    let closed = (corners[4] - corners[0]).norm() <= EPS_RECT_CLOSED;
    let coplanar = corners
        .iter()
        .all(|corner| (*corner - point).dot(normal).abs() <= EPS_RECT_M);
    let e0 = corners[1] - corners[0];
    let e1 = corners[2] - corners[1];
    let e2 = corners[3] - corners[2];
    let e3 = corners[4] - corners[3];
    let width = e0.norm();
    let height = e1.norm();
    let orthogonal = width > 0.0
        && height > 0.0
        && e0.dot(e1).abs() / (width * height) <= EPS_NORMAL_UNIT
        && (e2.norm() - width).abs() <= EPS_RECT_M
        && (e3.norm() - height).abs() <= EPS_RECT_M;
    if !(closed && coplanar && orthogonal) {
        return settings;
    }
    let key = |name| CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name);
    if let (Some(key), Some(value)) = (key("plane-width"), FiniteReal::new(width * MM_PER_M)) {
        settings.insert(key, NativeOption::Real(Dimension::Literal(value)));
    }
    if let (Some(key), Some(value)) = (key("plane-height"), FiniteReal::new(height * MM_PER_M)) {
        settings.insert(key, NativeOption::Real(Dimension::Literal(value)));
    }
    settings
}

/// Identify a principal coordinate plane from its stored plane geometry,
/// returning the principal entity and whether the stored normal opposes
/// [`PrincipalEntity::plane_normal`].
pub(crate) fn principal_plane_of(plane: &PlaneValue) -> Option<(PrincipalEntity, bool)> {
    let (entity, sense, distance) =
        PrincipalEntity::parallel_plane(plane.origin.get(), plane.normal, EPS_NORMAL_UNIT)?;
    (distance.abs() <= EPS_OFFSET_MM).then_some((entity, sense == Sense::Reversed))
}

/// Resolve a `ReferencePlaneObject` identifier to a neutral pick target
/// (either an earlier listed datum feature or an unlisted principal coordinate
/// plane), its resolved plane value, and whether its stored normal opposes the
/// IR reference normal.
pub(crate) fn plane_pick_target(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_index: &ListedIndex<'_>,
    owner_id: u32,
    rp_id: u32,
) -> Option<(PickTarget, PlaneValue, bool)> {
    let obj = cluster.object_of_class(types, rp_id, REF_PLANE_CLASS)?;
    let resolved = plane(&obj).ok()?.resolved?;
    if listed_index.contains(rp_id) {
        let is_ref_plane = matches!(
            listed_index.kind(rp_id),
            Some(Kind::Other(class)) if class == REF_PLANE_CLASS
        );
        if !is_ref_plane || !listed_index.lists_before(rp_id, owner_id) {
            return None;
        }
        Some((
            PickTarget::Datum {
                feature: feature_id(rp_id),
                part: None,
            },
            resolved,
            false,
        ))
    } else {
        let (entity, flipped) = principal_plane_of(&resolved)?;
        Some((
            PickTarget::Principal {
                entity,
                container: None,
            },
            resolved,
            flipped,
        ))
    }
}

fn typed_parallel_offset(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed_index: &ListedIndex<'_>,
    id: u32,
    resolved: &PlaneValue,
) -> Option<Construction<kinds::Plane>> {
    let object = cluster.object(id)?;
    let offsets = construction_offsets(object.bytes)?;
    let value_offset = offsets.value?;
    let side_offset = offsets.side?;
    let selector = View::u32_le_at(object.bytes, offsets.kind)
        .and_then(|sel_id| double_object(cluster, types, sel_id))?;
    if !is(selector, SELECTOR_PARALLEL_OFFSET) {
        return None;
    }
    let first_parent = View::u32_le_at(object.bytes, offsets.first_parent)?;
    let second_parent = View::u32_le_at(object.bytes, offsets.second_parent)?;
    let third_parent = View::u32_le_at(object.bytes, offsets.third_parent)?;
    if first_parent == 0 || second_parent != 0 || third_parent != 0 {
        return None;
    }
    let value_m = slot_scalar_at(cluster, types, object.bytes, value_offset)?;
    let side = slot_scalar_at(cluster, types, object.bytes, side_offset)?;
    if !value_m.is_finite() || !(is(side, SIDE_ALONG) || is(side, SIDE_AGAINST)) {
        return None;
    }
    let (target, parent_plane, flipped_ref) =
        plane_pick_target(cluster, types, listed_index, id, first_parent)?;
    let parent_normal = *parent_plane.normal.as_raw();
    let child_normal = *resolved.normal.as_raw();
    if child_normal.dot(parent_normal).abs() < 1.0 - EPS_NORMAL_UNIT {
        return None;
    }
    let child_o = resolved.origin.get();
    let parent_o = parent_plane.origin.get();
    let actual_along_parent = Vector3::new(
        child_o.x - parent_o.x,
        child_o.y - parent_o.y,
        child_o.z - parent_o.z,
    )
    .dot(parent_normal);
    let expected_along_parent = if is(side, SIDE_ALONG) {
        value_m * MM_PER_M
    } else {
        -value_m * MM_PER_M
    };
    if (actual_along_parent - expected_along_parent).abs() > EPS_OFFSET_MM {
        return None;
    }
    let signed_offset_mm = if flipped_ref {
        -expected_along_parent
    } else {
        expected_along_parent
    };
    let offset = Length::new(signed_offset_mm)?;
    let input = ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation: Relation::Offset,
        }),
        reference: Some(InputReference::Picks(OrderedSelection::one(
            Anchor::Input,
            Picked::new(target),
        ))),
        value: Some(ScalarDimension::Length(Dimension::Literal(offset))),
        ..ConstructionInput::new()
    };
    let ref_normal = if flipped_ref {
        parent_plane.normal.reversed()
    } else {
        parent_plane.normal
    };
    let after = if child_normal.dot(*ref_normal.as_raw()) < 0.0 {
        vec![PostStep::Flip(Dimension::Literal(true))]
    } else {
        Vec::new()
    };
    Some(Construction {
        inputs: vec![input],
        after,
        resolved: Some(resolved.clone()),
        ..Construction::default()
    })
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    let listed_index = ListedIndex::from_listed(listed);
    for entry in listed {
        if !matches!(&entry.kind, Kind::Other(class) if class == REF_PLANE_CLASS) {
            continue;
        }
        let object = cluster.object(entry.object);
        let result = object
            .as_ref()
            .ok_or_else(|| "the plane object is absent".to_owned())
            .and_then(plane);
        match result {
            Ok(plane) => {
                let followed = object
                    .as_ref()
                    .filter(|object| parents::function_end(object).is_some())
                    .and_then(|object| {
                        plane.resolved.as_ref().map(|resolved| {
                            parents::inputs(cluster, types, object, resolved, &listed_index, ir)
                        })
                    });
                if let Some(feature) = feature_indices
                    .get(&feature_id(entry.object))
                    .and_then(|&i| ir.design.features.get_mut(i))
                {
                    let source_settings = object.as_ref().map(display_settings).unwrap_or_default();
                    let unread = unread_construction(cluster, types, entry.object);
                    let mut assumption = None;
                    let mut refusal = None;
                    let typed = if unread.is_empty() {
                        match followed {
                            Some(Ok(followed)) => {
                                assumption = followed.assumed;
                                Some(Construction {
                                    inputs: followed.inputs,
                                    after: followed.after,
                                    ..plane.clone()
                                })
                            }
                            Some(Err(reason)) => {
                                refusal = Some(reason);
                                None
                            }
                            None => plane.resolved.as_ref().and_then(|resolved| {
                                typed_parallel_offset(
                                    cluster,
                                    types,
                                    &listed_index,
                                    entry.object,
                                    resolved,
                                )
                            }),
                        }
                    } else {
                        refusal = Some("the construction has unread slots".to_owned());
                        None
                    };
                    let assumed = typed.is_none();
                    feature.definition.operation = FeatureOperation::Datum(Box::new(Datum {
                        native_options: stored_options(cluster, types, entry.object),
                        source_settings,
                        ..Datum::new(DatumElement::Plane(typed.unwrap_or(plane)))
                    }));
                    if !unread.is_empty() {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                        losses.push(SolidEdgeLossCode::FeaturePlaneUnread.note(format!(
                            "reference-plane object {:#x}: the {} do not read; the plane is stated at its stored position without them",
                            entry.object,
                            unread.join(", ")
                        )));
                    }
                    if let Some(reason) = assumption {
                        losses.push(SolidEdgeLossCode::FeaturePlaneOriginAssumed.note(format!(
                            "reference-plane object {:#x}: {reason}",
                            entry.object
                        )));
                    }
                    if assumed {
                        losses.push(
                            SolidEdgeLossCode::FeaturePlaneConstructionAssumed.note(format!(
                            "reference-plane object {:#x}: the reference plane is stated at its stored \
                             position and orientation and does not follow its parents or construction \
                             parameters; the construction method, parent identifiers, parameter value, \
                             side, and option remain native; {}",
                            entry.object,
                            refusal.as_deref().unwrap_or("the construction operands do not read")
                        )),
                        );
                    }
                }
            }
            Err(reason) => {
                if let Some(feature) = feature_indices
                    .get(&feature_id(entry.object))
                    .and_then(|&i| ir.design.features.get_mut(i))
                {
                    keep_native(
                        feature,
                        REF_PLANE_CLASS,
                        stored_options(cluster, types, entry.object),
                    );
                }
                losses.push(
                    SolidEdgeLossCode::FeaturePlaneUnread
                        .note(format!("reference-plane object {}: {reason}", entry.object)),
                );
            }
        }
    }
}

fn slot_scalar_at(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    bytes: &[u8],
    offset: usize,
) -> Option<f64> {
    let header_at = offset.checked_sub(SLOT_HEADER_BYTES)?;
    let target_id = typed_one_slot(bytes, header_at)?;
    scalar_object(cluster, types, target_id)
}

fn stored_options(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> NativeOptions {
    let Some(object) = cluster.object(id) else {
        return BTreeMap::new();
    };
    let Some(offsets) = construction_offsets(object.bytes) else {
        return BTreeMap::new();
    };
    let mut options = stored_options_at(cluster, types, &object, offsets, "");
    if let Some(fixed) = fixed_construction_offsets(object.bytes).filter(|fixed| *fixed != offsets)
    {
        options.extend(stored_options_at(cluster, types, &object, fixed, "fixed-"));
    }
    options
}

fn stored_options_at(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    offsets: ConstructionOffsets,
    prefix: &str,
) -> NativeOptions {
    let mut options = BTreeMap::new();
    let key = |name| {
        CodecName::new(
            &cadmpeg_ir::codec_id!("solidedge"),
            &format!("{prefix}{name}"),
        )
    };
    let selector_id = View::u32_le_at(object.bytes, offsets.kind);
    if let (Some(id), Some(key)) = (selector_id, key("plane-construction-selector-object")) {
        options.insert(
            key,
            NativeOption::Integer(Dimension::Literal(i64::from(id))),
        );
    }
    let selector = selector_id.and_then(|id| double_object(cluster, types, id));
    if let (Some(value), Some(key)) = (
        selector.and_then(FiniteReal::new),
        key("plane-construction-kind"),
    ) {
        options.insert(key, NativeOption::Real(Dimension::Literal(value)));
    }
    let first_parent = View::u32_le_at(object.bytes, offsets.first_parent);
    let second_parent = View::u32_le_at(object.bytes, offsets.second_parent);
    let third_parent = View::u32_le_at(object.bytes, offsets.third_parent);
    for (value, name) in [
        (first_parent, "plane-first-parent-object"),
        (second_parent, "plane-second-parent-object"),
        (third_parent, "plane-third-parent-object"),
    ] {
        if let (Some(value), Some(key)) = (value, key(name)) {
            options.insert(
                key,
                NativeOption::Integer(Dimension::Literal(i64::from(value))),
            );
        }
    }
    if let Some(end) = parents::function_end(object).filter(|_| prefix.is_empty()) {
        if let (Some(value), Some(key)) = (
            end.checked_add(crate::layout::reference_plane_parent_slots::KEY_POINT)
                .and_then(|at| View::u32_le_at(object.bytes, at)),
            key("plane-key-point-object"),
        ) {
            options.insert(
                key,
                NativeOption::Integer(Dimension::Literal(i64::from(value))),
            );
        }
    }
    let param_value = offsets
        .value
        .and_then(|offset| slot_scalar_at(cluster, types, object.bytes, offset));
    if let (Some(value), Some(key)) = (
        param_value.and_then(FiniteReal::new),
        key("plane-construction-value"),
    ) {
        options.insert(key, NativeOption::Real(Dimension::Literal(value)));
    }
    if let Some(side_value) = offsets
        .side
        .and_then(|offset| slot_scalar_at(cluster, types, object.bytes, offset))
        .and_then(FiniteReal::new)
    {
        if let Some(key) = key("plane-construction-side") {
            options.insert(key, NativeOption::Real(Dimension::Literal(side_value)));
        }
    }
    if let Some(option_value) = offsets
        .option
        .and_then(|offset| slot_scalar_at(cluster, types, object.bytes, offset))
        .and_then(FiniteReal::new)
    {
        if let Some(key) = key("plane-construction-option") {
            options.insert(key, NativeOption::Real(Dimension::Literal(option_value)));
        }
    }
    let method = match (
        selector,
        first_parent,
        second_parent,
        third_parent,
        param_value,
    ) {
        (Some(kind), Some(p1), Some(0), _, Some(_))
            if is(kind, SELECTOR_PARALLEL_OFFSET) && p1 != 0 =>
        {
            Some("parallel-offset")
        }
        (Some(kind), Some(p1), _, Some(0), Some(_)) if is(kind, SELECTOR_ANGLE) && p1 != 0 => {
            Some("angle")
        }
        _ => None,
    };
    if let (Some(method), Some(key)) = (
        method.and_then(NonBlankString::new),
        key("plane-construction-method"),
    ) {
        options.insert(key, NativeOption::Text(Dimension::Literal(method)));
    }
    options
}

fn unread_construction(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Vec<&'static str> {
    let Some(object) = cluster.object(id) else {
        return Vec::new();
    };
    let offsets = construction_offsets(object.bytes);
    let mut unread = unread_construction_at(cluster, types, &object, offsets);
    if let Some(fixed) =
        fixed_construction_offsets(object.bytes).filter(|fixed| Some(*fixed) != offsets)
    {
        for slot in unread_construction_at(cluster, types, &object, Some(fixed)) {
            if !unread.contains(&slot) {
                unread.push(slot);
            }
        }
    }
    unread
}

fn unread_construction_at(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    offsets: Option<ConstructionOffsets>,
) -> Vec<&'static str> {
    let Some(offsets) = offsets else {
        return vec!["construction slot header"];
    };
    let mut unread = Vec::new();
    match View::u32_le_at(object.bytes, offsets.kind) {
        None => unread.push("construction selector slot"),
        Some(0) => {}
        Some(selector) => {
            if double_object(cluster, types, selector).is_none() {
                unread.push("construction selector value");
            }
        }
    }
    for (offset, name) in [
        (offsets.first_parent, "first parent slot"),
        (offsets.second_parent, "second parent slot"),
        (offsets.third_parent, "third parent slot"),
    ] {
        if View::u32_le_at(object.bytes, offset).is_none() {
            unread.push(name);
        }
    }
    for (offset, slot_name, value_name) in [
        (offsets.value, "parameter value slot", "parameter value"),
        (offsets.side, "side slot", "side value"),
        (offsets.option, "option slot", "option value"),
    ] {
        let Some(offset) = offset else {
            continue;
        };
        let Some(header_at) = offset.checked_sub(SLOT_HEADER_BYTES) else {
            unread.push(slot_name);
            continue;
        };
        match typed_one_slot(object.bytes, header_at) {
            None => unread.push(slot_name),
            Some(0) => {}
            Some(target) => {
                if scalar_object(cluster, types, target).is_none() {
                    unread.push(value_name);
                }
            }
        }
    }
    unread
}

fn finite_point(at: Vector3) -> Result<FinitePoint3, String> {
    FinitePoint3::new(Point3::new(at.x, at.y, at.z)).ok_or_else(|| {
        "the reference-plane point slot 13 is not finite after unit conversion".to_owned()
    })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]
    use super::*;

    fn write_slot(bytes: &mut [u8], header_at: usize, target: u32) {
        bytes[header_at..header_at + 4].copy_from_slice(&crate::slots::TAG_ONE.to_le_bytes());
        bytes[header_at + 4..header_at + 8].copy_from_slice(&crate::slots::MARK_REF.to_le_bytes());
        bytes[header_at + 8..header_at + 12].copy_from_slice(&target.to_le_bytes());
    }

    fn double_body(value: f64) -> Vec<u8> {
        value.to_le_bytes().to_vec()
    }

    #[test]
    fn older_offset_438_plane_and_angle_method_read_without_unread_slots() {
        use crate::psm::SpaceMap;
        use crate::test_support::{cluster_and_map, type_table, Object as TestObject};

        let mut old_body = vec![0_u8; 640];
        write_slot(&mut old_body, 430, 20);
        write_slot(&mut old_body, 430 + 28, 30);
        write_slot(&mut old_body, 430 + 56, 31);
        write_slot(&mut old_body, 430 + 84, 0);
        write_slot(&mut old_body, 430 + 112, 24);
        write_slot(&mut old_body, 430 + 140, 25);
        write_slot(&mut old_body, 430 + 168, 26);

        let mut short_old_body = vec![0_u8; 560];
        write_slot(&mut short_old_body, 430, 20);
        write_slot(&mut short_old_body, 430 + 28, 30);
        write_slot(&mut short_old_body, 430 + 56, 31);
        write_slot(&mut short_old_body, 430 + 84, 0);

        let mut angle_body = vec![0_u8; 640];
        let header = reference_plane_construction_current::SLOT_TAG;
        write_slot(&mut angle_body, header, 23);
        write_slot(&mut angle_body, header + 28, 30);
        write_slot(&mut angle_body, header + 56, 31);
        write_slot(&mut angle_body, header + 84, 0);
        write_slot(&mut angle_body, header + 112, 24);
        write_slot(&mut angle_body, header + 140, 0);
        write_slot(&mut angle_body, header + 168, 0);

        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: old_body[8..].to_vec(),
            },
            TestObject {
                id: 11,
                form: 0,
                flags: 0,
                body: angle_body[8..].to_vec(),
            },
            TestObject {
                id: 12,
                form: 0,
                flags: 0,
                body: short_old_body[8..].to_vec(),
            },
            TestObject {
                id: 20,
                form: 1,
                flags: 0,
                body: double_body(SELECTOR_PARALLEL_OFFSET),
            },
            TestObject {
                id: 23,
                form: 1,
                flags: 0,
                body: double_body(SELECTOR_ANGLE),
            },
            TestObject {
                id: 24,
                form: 1,
                flags: 0,
                body: double_body(std::f64::consts::FRAC_PI_4),
            },
            TestObject {
                id: 25,
                form: 1,
                flags: 0,
                body: double_body(SIDE_ALONG),
            },
            TestObject {
                id: 26,
                form: 1,
                flags: 0,
                body: double_body(3.0),
            },
        ];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(
            &["ReferencePlaneObject", "Double Value Object"],
            &[],
        ))
        .unwrap();
        assert!(unread_construction(&cluster, &types, 10).is_empty());
        assert!(unread_construction(&cluster, &types, 11).is_empty());
        assert_eq!(
            unread_construction(&cluster, &types, 12),
            vec!["parameter value slot", "side slot", "option slot"]
        );
        let old_options = stored_options(&cluster, &types, 10);
        for (name, expected) in [
            ("plane-construction-value", std::f64::consts::FRAC_PI_4),
            ("plane-construction-side", SIDE_ALONG),
            ("plane-construction-option", 3.0),
        ] {
            let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name).unwrap();
            assert_eq!(
                old_options.get(&key),
                Some(&NativeOption::Real(Dimension::Literal(
                    FiniteReal::new(expected).unwrap()
                ))),
                "{name}"
            );
        }
        let method_key = CodecName::new(
            &cadmpeg_ir::codec_id!("solidedge"),
            "plane-construction-method",
        )
        .unwrap();
        assert_eq!(
            stored_options(&cluster, &types, 11).get(&method_key),
            Some(&NativeOption::Text(Dimension::Literal(
                NonBlankString::new("angle").unwrap()
            )))
        );
    }

    fn plane_body_with_offset(
        origin_m: [f64; 3],
        normal: [f64; 3],
        x_axis: [f64; 3],
        slots: Option<(u32, u32, u32, u32)>,
    ) -> Vec<u8> {
        let mut raw = vec![0_u8; 640];
        for (idx, val) in origin_m.into_iter().enumerate() {
            raw[reference_plane::POINT + idx * 8..reference_plane::POINT + (idx + 1) * 8]
                .copy_from_slice(&val.to_le_bytes());
        }
        for (idx, val) in normal.into_iter().enumerate() {
            raw[reference_plane::NORMAL + idx * 8..reference_plane::NORMAL + (idx + 1) * 8]
                .copy_from_slice(&val.to_le_bytes());
        }
        for (idx, val) in x_axis.into_iter().enumerate() {
            raw[reference_plane_display::X_AXIS + idx * 8
                ..reference_plane_display::X_AXIS + (idx + 1) * 8]
                .copy_from_slice(&val.to_le_bytes());
        }
        if let Some((sel_id, parent_id, val_id, side_id)) = slots {
            let header = reference_plane_construction_current::SLOT_TAG;
            write_slot(&mut raw, header, sel_id);
            write_slot(&mut raw, header + 28, parent_id);
            write_slot(&mut raw, header + 56, 0);
            write_slot(&mut raw, header + 84, 0);
            write_slot(&mut raw, header + 112, val_id);
            write_slot(&mut raw, header + 140, side_id);
            write_slot(&mut raw, header + 168, 0);
        }
        raw[8..].to_vec()
    }

    #[test]
    fn parallel_offset_from_principal_and_listed_datum_planes_projects_typed_offset() {
        use crate::psm::SpaceMap;
        use crate::test_support::{cluster_and_map, type_table, Object as TestObject};
        use cadmpeg_ir::design::feature::OperationFamily;

        let objects = [
            // Base XY (33) and Solid Edge Front XZ (35, normal (0, -1, 0)).
            TestObject {
                id: 33,
                form: 0,
                flags: 0,
                body: plane_body_with_offset(
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                    None,
                ),
            },
            TestObject {
                id: 35,
                form: 0,
                flags: 0,
                body: plane_body_with_offset(
                    [0.0, 0.0, 0.0],
                    [0.0, -1.0, 0.0],
                    [1.0, 0.0, 0.0],
                    None,
                ),
            },
            // Listed offset from XY (+50 mm, side 2).
            TestObject {
                id: 100,
                form: 0,
                flags: 0,
                body: plane_body_with_offset(
                    [0.0, 0.0, 0.05],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                    Some((200, 33, 201, 202)),
                ),
            },
            // Listed offset from XZ (normal (0, -1, 0)) side 1 => y = +135 mm, flipped relative to XzPlane (+Y).
            TestObject {
                id: 101,
                form: 0,
                flags: 0,
                body: plane_body_with_offset(
                    [0.0, 0.135, 0.0],
                    [0.0, -1.0, 0.0],
                    [1.0, 0.0, 0.0],
                    Some((200, 35, 203, 204)),
                ),
            },
            // Listed offset from earlier datum 100 (-25 mm, side 1 => z = +25 mm).
            TestObject {
                id: 102,
                form: 0,
                flags: 0,
                body: plane_body_with_offset(
                    [0.0, 0.0, 0.025],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                    Some((200, 100, 205, 204)),
                ),
            },
            // Mismatched stored origin (z = 90 mm vs value 50 mm) must fall back to assumed.
            TestObject {
                id: 103,
                form: 0,
                flags: 0,
                body: plane_body_with_offset(
                    [0.0, 0.0, 0.09],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                    Some((200, 33, 201, 202)),
                ),
            },
            TestObject {
                id: 200,
                form: 1,
                flags: 0,
                body: double_body(SELECTOR_PARALLEL_OFFSET),
            },
            TestObject {
                id: 201,
                form: 1,
                flags: 0,
                body: double_body(0.05),
            },
            TestObject {
                id: 202,
                form: 1,
                flags: 0,
                body: double_body(SIDE_ALONG),
            },
            TestObject {
                id: 203,
                form: 1,
                flags: 0,
                body: double_body(0.135),
            },
            TestObject {
                id: 204,
                form: 1,
                flags: 0,
                body: double_body(SIDE_AGAINST),
            },
            TestObject {
                id: 205,
                form: 1,
                flags: 0,
                body: double_body(0.025),
            },
        ];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types =
            TypeTable::parse(&type_table(&[REF_PLANE_CLASS, "Double Value Object"], &[])).unwrap();

        let listed: Vec<Listed> = [100, 101, 102, 103]
            .into_iter()
            .map(|id| Listed {
                object: id,
                kind: Kind::Other(REF_PLANE_CLASS.to_owned()),
                suppressed: Some(false),
            })
            .collect();
        let datum = || FeatureOperation::unresolved(OperationFamily::Datum);
        let mut ir = crate::test_support::design_of([100, 101, 102, 103].map(|id| (id, datum())));
        let mut losses = Vec::new();
        project(&cluster, &types, &listed, &mut ir, &mut losses);

        // Only plane 103 (mismatched origin) should charge plane-construction-assumed.
        let assumed: Vec<_> = losses
            .iter()
            .filter(|l| l.code.local_code() == "feature.plane-construction-assumed")
            .collect();
        assert_eq!(assumed.len(), 1, "{assumed:?}");

        let plane_of = |idx: usize| match &ir.design.features[idx].definition.operation {
            FeatureOperation::Datum(d) => match &d.element {
                DatumElement::Plane(p) => p,
                other => panic!("expected plane, got {other:?}"),
            },
            other => panic!("expected datum, got {other:?}"),
        };

        // 100: +50 mm offset from XyPlane, no flip.
        let p100 = plane_of(0);
        assert_eq!(p100.inputs.len(), 1);
        assert!(p100.after.is_empty());
        assert_eq!(
            p100.inputs[0].value,
            Some(ScalarDimension::Length(Dimension::Literal(
                Length::new(50.0).unwrap()
            )))
        );

        // 101: +135 mm offset along XzPlane (+Y), flipped normal (-Y).
        let p101 = plane_of(1);
        assert_eq!(p101.inputs.len(), 1);
        assert_eq!(p101.after, vec![PostStep::Flip(Dimension::Literal(true))]);
        assert_eq!(
            p101.inputs[0].value,
            Some(ScalarDimension::Length(Dimension::Literal(
                Length::new(135.0).unwrap()
            )))
        );

        // 102: -25 mm offset from datum 100.
        let p102 = plane_of(2);
        assert_eq!(p102.inputs.len(), 1);
        assert!(p102.after.is_empty());
        assert_eq!(
            p102.inputs[0].value,
            Some(ScalarDimension::Length(Dimension::Literal(
                Length::new(-25.0).unwrap()
            )))
        );

        // 103: refused, resolved-only.
        let p103 = plane_of(3);
        assert!(p103.inputs.is_empty());
    }
}
