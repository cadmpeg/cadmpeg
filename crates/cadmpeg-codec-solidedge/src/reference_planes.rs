// SPDX-License-Identifier: Apache-2.0
//! Resolved reference planes.

use crate::extents::{
    has_slot_header, is, scalar_object, typed_one_slot, vec3_at, DOUBLE_CLASS, MM_PER_M,
};
use crate::features::{feature_id, feature_indices, Kind, Listed};
use crate::layout::double_value;
use crate::layout::{
    reference_plane, reference_plane_construction, reference_plane_construction_current,
    reference_plane_display,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::TypeTable;
use crate::psm::{Cluster, Object};
use cadmpeg_core::decode::View;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{kinds, Construction, PlaneValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use std::collections::BTreeMap;

const EPS_NORMAL_UNIT: f64 = 1e-6;
const EPS_RECT_M: f64 = 1e-6;
const EPS_RECT_CLOSED: f64 = 1e-9;
/// Five-point closed display rectangle (`f64[3]` stride 24) (§8.2).
const RECT_POINTS: usize = 5;
const RECT_POINT_BYTES: usize = 24;
/// Slot header `(0x10, 0x8000_0000)` offset for older construction slots (§8.2).
const OLDER_SLOT_HEADER: usize = 430;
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
        Some(ConstructionOffsets {
            kind: reference_plane_construction::KIND,
            first_parent: reference_plane_construction::FIRST_PARENT,
            second_parent: reference_plane_construction::SECOND_PARENT,
            third_parent: reference_plane_construction::THIRD_PARENT,
            value: None,
            side: None,
            option: None,
        })
    } else {
        None
    }
}

/// The plane of a `ReferencePlaneObject` as a construction, in millimetres.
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
    let stored_x = vec3_at(object.bytes, reference_plane_display::X_AXIS)
        .filter(|candidate| {
            (candidate.norm() - 1.0).abs() <= EPS_NORMAL_UNIT
                && candidate.dot(normal).abs() <= EPS_NORMAL_UNIT
        })
        .and_then(UnitVector3::normalized);
    let x_axis = match stored_x {
        Some(axis) => axis,
        None => {
            let basis = if normal.x.abs() <= normal.y.abs() && normal.x.abs() <= normal.z.abs() {
                Vector3::new(1.0, 0.0, 0.0)
            } else if normal.y.abs() <= normal.z.abs() {
                Vector3::new(0.0, 1.0, 0.0)
            } else {
                Vector3::new(0.0, 0.0, 1.0)
            };
            UnitVector3::normalized(normal.cross(basis))
                .ok_or_else(|| "the reference plane frame is degenerate".to_owned())?
        }
    };
    Ok(Construction::<kinds::Plane> {
        resolved: Some(PlaneValue {
            origin: finite_point(Vector3::new(
                point.x * MM_PER_M,
                point.y * MM_PER_M,
                point.z * MM_PER_M,
            ))?,
            normal: UnitVector3::normalized(normal).ok_or_else(|| {
                "the reference-plane normal slot 37 is not a unit vector".to_owned()
            })?,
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

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = feature_indices(&ir.design.features);
    for entry in listed {
        if !matches!(&entry.kind, Kind::Other(class) if class == "ReferencePlaneObject") {
            continue;
        }
        let object = cluster.object(entry.object);
        let result = object
            .as_ref()
            .ok_or_else(|| "the plane object is absent".to_owned())
            .and_then(plane);
        match result {
            Ok(plane) => {
                if let Some(feature) = feature_indices
                    .get(&feature_id(entry.object))
                    .and_then(|&i| ir.design.features.get_mut(i))
                {
                    let source_settings = object.as_ref().map(display_settings).unwrap_or_default();
                    feature.definition.operation = FeatureOperation::Datum(Box::new(Datum {
                        element: DatumElement::Plane(plane),
                        link: None,
                        native_options: stored_options(cluster, types, entry.object),
                        source_settings,
                    }));
                    let unread = unread_construction(cluster, types, entry.object);
                    if !unread.is_empty() {
                        feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                        losses.push(SolidEdgeLossCode::FeaturePlaneUnread.note(format!(
                            "reference-plane object {:#x}: the {} do not read; the plane is stated at its stored position without them",
                            entry.object,
                            unread.join(", ")
                        )));
                    }
                    losses.push(
                        SolidEdgeLossCode::FeaturePlaneConstructionAssumed.note(format!(
                        "reference-plane object {:#x}: the reference plane is stated at its stored \
                         position and orientation and does not follow its parents or construction \
                         parameters; the construction method, parent identifiers, parameter value, \
                         side, and option remain native",
                        entry.object
                    )),
                    );
                }
            }
            Err(reason) => {
                if let Some(feature) = feature_indices
                    .get(&feature_id(entry.object))
                    .and_then(|&i| ir.design.features.get_mut(i))
                {
                    if let Some(kind) =
                        CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "ReferencePlaneObject")
                    {
                        feature.definition.operation = FeatureOperation::Native {
                            kind,
                            marker: None,
                            native_options: stored_options(cluster, types, entry.object),
                            source_settings: BTreeMap::new(),
                        };
                    }
                }
                losses.push(
                    SolidEdgeLossCode::FeaturePlaneUnread
                        .note(format!("reference-plane object {}: {reason}", entry.object)),
                );
            }
        }
    }
}

fn double_selector_value(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<f64> {
    cluster
        .object(id)
        .filter(|target| types.class_name(target.form, target.flags) == Some(DOUBLE_CLASS))
        .and_then(|target| View::f64_le_at(target.bytes, double_value::VALUE))
        .filter(|value| value.is_finite())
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
    let mut options = BTreeMap::new();
    let Some(object) = cluster.object(id) else {
        return options;
    };
    let Some(offsets) = construction_offsets(object.bytes) else {
        return options;
    };
    let key = |name| CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name);
    let selector_id = View::u32_le_at(object.bytes, offsets.kind);
    if let (Some(id), Some(key)) = (selector_id, key("plane-construction-selector-object")) {
        options.insert(
            key,
            NativeOption::Integer(Dimension::Literal(i64::from(id))),
        );
    }
    let selector = selector_id.and_then(|id| double_selector_value(cluster, types, id));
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

/// The construction slots of a plane object that do not read: a slot that
/// lies outside the object, or a stored selector object with no finite value.
fn unread_construction(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Vec<&'static str> {
    let Some(object) = cluster.object(id) else {
        return Vec::new();
    };
    let Some(offsets) = construction_offsets(object.bytes) else {
        return vec!["construction slot header"];
    };
    let mut unread = Vec::new();
    match View::u32_le_at(object.bytes, offsets.kind) {
        None => unread.push("construction selector slot"),
        Some(0) => {}
        Some(selector) => {
            if double_selector_value(cluster, types, selector).is_none() {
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

    fn object(bytes: &[u8]) -> Object<'_> {
        Object {
            id: 1,
            form: 0,
            flags: 0,
            bytes,
        }
    }

    #[test]
    fn stored_plane_preserves_point_and_normal() {
        let mut bytes = vec![0; reference_plane::LEN];
        for (offset, value) in [
            (reference_plane::POINT, 0.025_f64),
            (reference_plane::NORMAL + 16, 1.0),
        ] {
            bytes[offset..offset + 8].copy_from_slice(&value.to_le_bytes());
        }
        let resolved = plane(&object(&bytes)).unwrap().resolved.unwrap();
        assert_eq!(
            resolved.origin,
            FinitePoint3::new(Point3::new(25.0, 0.0, 0.0)).unwrap()
        );
        assert_eq!(
            resolved.normal,
            UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap()
        );
    }

    #[test]
    fn non_finite_point_names_its_slot() {
        let mut bytes = vec![0; reference_plane::LEN];
        bytes[reference_plane::POINT..reference_plane::POINT + 8]
            .copy_from_slice(&f64::NAN.to_le_bytes());
        assert!(plane(&object(&bytes))
            .unwrap_err()
            .contains("point slot 13"));
    }

    #[test]
    fn invalid_plane_stays_unread() {
        assert!(plane(&object(&[0; reference_plane::LEN])).is_err());
        assert!(plane(&object(&[0; 12])).is_err());
    }

    fn write_f64(bytes: &mut [u8], at: usize, value: f64) {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn write_vec3(bytes: &mut [u8], at: usize, value: [f64; 3]) {
        for (index, item) in value.into_iter().enumerate() {
            write_f64(bytes, at + index * 8, item);
        }
    }

    fn write_slot(bytes: &mut [u8], header_at: usize, target: u32) {
        bytes[header_at..header_at + 4].copy_from_slice(&crate::extents::TAG_ONE.to_le_bytes());
        bytes[header_at + 4..header_at + 8]
            .copy_from_slice(&crate::extents::MARK_REF.to_le_bytes());
        bytes[header_at + 8..header_at + 12].copy_from_slice(&target.to_le_bytes());
    }

    fn double_body(value: f64) -> Vec<u8> {
        value.to_le_bytes().to_vec()
    }

    #[test]
    fn current_offset_441_plane_reads_xaxis_rect_and_parallel_offset() {
        use crate::psm::SpaceMap;
        use crate::test_support::{cluster_and_map, type_table, Object as TestObject};

        let mut body = vec![0_u8; 640];
        write_vec3(&mut body, reference_plane::POINT, [0.0, 0.0, 0.02]);
        write_vec3(&mut body, reference_plane::NORMAL, [0.0, 0.0, 1.0]);
        write_vec3(&mut body, reference_plane_display::X_AXIS, [0.0, 1.0, 0.0]);
        for (index, corner) in [
            [-0.01, -0.02, 0.02],
            [0.01, -0.02, 0.02],
            [0.01, 0.02, 0.02],
            [-0.01, 0.02, 0.02],
            [-0.01, -0.02, 0.02],
        ]
        .into_iter()
        .enumerate()
        {
            write_vec3(
                &mut body,
                reference_plane_display::RECT_CORNER_0 + index * RECT_POINT_BYTES,
                corner,
            );
        }
        let header = reference_plane_construction_current::SLOT_TAG;
        write_slot(&mut body, header, 20);
        write_slot(&mut body, header + 28, 30);
        write_slot(&mut body, header + 56, 0);
        write_slot(&mut body, header + 84, 0);
        write_slot(&mut body, header + 112, 21);
        write_slot(&mut body, header + 140, 22);
        write_slot(&mut body, header + 168, 0);

        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: body[8..].to_vec(),
            },
            TestObject {
                id: 20,
                form: 1,
                flags: 0,
                body: double_body(SELECTOR_PARALLEL_OFFSET),
            },
            TestObject {
                id: 21,
                form: 1,
                flags: 0,
                body: double_body(0.02),
            },
            TestObject {
                id: 22,
                form: 1,
                flags: 0,
                body: double_body(2.0),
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
        let obj = cluster.object(10).unwrap();
        let resolved = plane(&obj).unwrap().resolved.unwrap();
        assert_eq!(
            resolved.x_axis,
            UnitVector3::normalized(Vector3::new(0.0, 1.0, 0.0)).unwrap()
        );
        assert!(unread_construction(&cluster, &types, 10).is_empty());
        let settings = display_settings(&obj);
        let width_key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "plane-width").unwrap();
        let height_key =
            CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "plane-height").unwrap();
        assert_eq!(
            settings.get(&width_key),
            Some(&NativeOption::Real(Dimension::Literal(
                FiniteReal::new(20.0).unwrap()
            )))
        );
        assert_eq!(
            settings.get(&height_key),
            Some(&NativeOption::Real(Dimension::Literal(
                FiniteReal::new(40.0).unwrap()
            )))
        );
        let options = stored_options(&cluster, &types, 10);
        let method_key = CodecName::new(
            &cadmpeg_ir::codec_id!("solidedge"),
            "plane-construction-method",
        )
        .unwrap();
        assert_eq!(
            options.get(&method_key),
            Some(&NativeOption::Text(Dimension::Literal(
                NonBlankString::new("parallel-offset").unwrap()
            )))
        );
    }

    #[test]
    fn older_offset_438_plane_and_angle_method_read_without_unread_slots() {
        use crate::psm::SpaceMap;
        use crate::test_support::{cluster_and_map, type_table, Object as TestObject};

        let mut old_body = vec![0_u8; 560];
        write_slot(&mut old_body, 430, 20);
        write_slot(&mut old_body, 430 + 28, 30);
        write_slot(&mut old_body, 430 + 56, 31);
        write_slot(&mut old_body, 430 + 84, 0);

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

    #[test]
    fn plane_without_construction_header_reports_unread() {
        use crate::psm::SpaceMap;
        use crate::test_support::{cluster_and_map, type_table, Object as TestObject};

        let body = vec![0_u8; 640];
        let objects = [TestObject {
            id: 10,
            form: 0,
            flags: 0,
            body: body[8..].to_vec(),
        }];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(&["ReferencePlaneObject"], &[])).unwrap();
        assert!(stored_options(&cluster, &types, 10).is_empty());
        assert_eq!(
            unread_construction(&cluster, &types, 10),
            vec!["construction slot header"]
        );
    }

    #[test]
    fn truncated_optional_slots_in_current_plane_report_unread() {
        use crate::psm::SpaceMap;
        use crate::test_support::{cluster_and_map, type_table, Object as TestObject};

        let mut body = vec![0_u8; 560];
        let header = reference_plane_construction_current::SLOT_TAG;
        write_slot(&mut body, header, 20);
        write_slot(&mut body, header + 28, 30);
        write_slot(&mut body, header + 56, 0);
        write_slot(&mut body, header + 84, 0);
        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: body[8..].to_vec(),
            },
            TestObject {
                id: 20,
                form: 1,
                flags: 0,
                body: double_body(SELECTOR_PARALLEL_OFFSET),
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
        assert_eq!(
            unread_construction(&cluster, &types, 10),
            vec!["parameter value slot", "side slot", "option slot"]
        );
    }
}
