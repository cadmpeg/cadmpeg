// SPDX-License-Identifier: Apache-2.0
//! Resolved reference planes.

use crate::construction;
use crate::extents::{real_at, MM_PER_M};
use crate::features::{feature_id, Kind, Listed};
use crate::layout::double_value;
use crate::layout::{reference_plane, reference_plane_construction};
use crate::loss::SolidEdgeLossCode;
use crate::psm::TypeTable;
use crate::psm::{Cluster, Object};
use cadmpeg_core::decode::View;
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

const REAL: usize = 8;
const EPS_NORMAL_UNIT: f64 = 1e-6;

/// The plane of a `ReferencePlaneObject` as a construction, in millimetres.
pub(crate) fn plane(object: &Object<'_>) -> Result<Construction<kinds::Plane>, String> {
    let at = |base: usize, slot: &str| -> Result<Vector3, String> {
        let get = |index: usize| {
            index
                .checked_mul(REAL)
                .and_then(|bytes| base.checked_add(bytes))
                .ok_or_else(|| "an offset overflows".to_owned())
                .and_then(|offset| real_at(object, offset, slot))
        };
        Ok(Vector3::new(get(0)?, get(1)?, get(2)?))
    };
    let point = at(reference_plane::POINT, "reference-plane point slot 13")?;
    let normal = at(reference_plane::NORMAL, "reference-plane normal slot 37")?;
    if (normal.norm() - 1.0).abs() > EPS_NORMAL_UNIT {
        return Err("the reference-plane normal slot 37 is not a unit vector".to_owned());
    }
    let basis = if normal.x.abs() <= normal.y.abs() && normal.x.abs() <= normal.z.abs() {
        Vector3::new(1.0, 0.0, 0.0)
    } else if normal.y.abs() <= normal.z.abs() {
        Vector3::new(0.0, 1.0, 0.0)
    } else {
        Vector3::new(0.0, 0.0, 1.0)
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
            x_axis: UnitVector3::normalized(normal.cross(basis))
                .ok_or_else(|| "the reference plane frame is degenerate".to_owned())?,
        }),
        ..construction::empty()
    })
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let feature_indices = ir
        .design
        .features
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id.clone(), i))
        .collect::<std::collections::BTreeMap<_, _>>();
    for entry in listed {
        if !matches!(&entry.kind, Kind::Other(class) if class == "ReferencePlaneObject") {
            continue;
        }
        let result = cluster
            .object(entry.object)
            .ok_or_else(|| "the plane object is absent".to_owned())
            .and_then(|object| plane(&object));
        match result {
            Ok(plane) => {
                if let Some(feature) = feature_indices
                    .get(&feature_id(entry.object))
                    .and_then(|&i| ir.design.features.get_mut(i))
                {
                    feature.definition.operation = FeatureOperation::Datum(Box::new(Datum {
                        element: DatumElement::Plane(plane),
                        link: None,
                        native_options: stored_options(cluster, types, entry.object),
                        source_settings: BTreeMap::new(),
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
                    losses.push(SolidEdgeLossCode::FeaturePlaneConstructionAssumed.note("the reference plane is stated at its stored position and does not follow its parents; the construction selector and parent identifiers remain native"));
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

fn stored_options(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> NativeOptions {
    let mut options = BTreeMap::new();
    let Some(object) = cluster.object(id) else {
        return options;
    };
    let key = |name| CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name);
    if let (Some(id), Some(key)) = (
        View::u32_le_at(object.bytes, reference_plane_construction::KIND),
        key("plane-construction-selector-object"),
    ) {
        options.insert(
            key,
            NativeOption::Integer(Dimension::Literal(i64::from(id))),
        );
    }
    if let Some(target) = View::u32_le_at(object.bytes, reference_plane_construction::KIND)
        .and_then(|id| cluster.object(id))
        .filter(|target| types.class_name(target.form, target.flags) == Some("Double Value Object"))
    {
        if let Some(value) =
            View::f64_le_at(target.bytes, double_value::VALUE).and_then(FiniteReal::new)
        {
            if let Some(key) = key("plane-construction-kind") {
                options.insert(key, NativeOption::Real(Dimension::Literal(value)));
            }
        }
    }
    for (offset, name) in [
        (
            reference_plane_construction::FIRST_PARENT,
            "plane-first-parent-object",
        ),
        (
            reference_plane_construction::SECOND_PARENT,
            "plane-second-parent-object",
        ),
        (
            reference_plane_construction::THIRD_PARENT,
            "plane-third-parent-object",
        ),
    ] {
        if let (Some(value), Some(key)) = (View::u32_le_at(object.bytes, offset), key(name)) {
            options.insert(
                key,
                NativeOption::Integer(Dimension::Literal(i64::from(value))),
            );
        }
    }
    options
}

/// The construction slots of a plane object that do not read: a slot that
/// lies outside the object, or a stored selector object with no finite value.
fn unread_construction(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Vec<&'static str> {
    let Some(object) = cluster.object(id) else {
        return Vec::new();
    };
    let mut unread = Vec::new();
    match View::u32_le_at(object.bytes, reference_plane_construction::KIND) {
        None => unread.push("construction selector slot"),
        Some(0) => {}
        Some(selector) => {
            let value = cluster
                .object(selector)
                .filter(|target| {
                    types.class_name(target.form, target.flags) == Some("Double Value Object")
                })
                .and_then(|target| View::f64_le_at(target.bytes, double_value::VALUE))
                .filter(|value| value.is_finite());
            if value.is_none() {
                unread.push("construction selector value");
            }
        }
    }
    for (offset, name) in [
        (
            reference_plane_construction::FIRST_PARENT,
            "first parent slot",
        ),
        (
            reference_plane_construction::SECOND_PARENT,
            "second parent slot",
        ),
        (
            reference_plane_construction::THIRD_PARENT,
            "third parent slot",
        ),
    ] {
        if View::u32_le_at(object.bytes, offset).is_none() {
            unread.push(name);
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
}
