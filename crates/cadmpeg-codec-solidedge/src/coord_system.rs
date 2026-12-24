// SPDX-License-Identifier: Apache-2.0
//! User coordinate systems (`CLSID_JMCoordinateSystem`, `docs/formats/solidedge.md` §8.2).

use std::collections::BTreeMap;

use cadmpeg_core::decode::View;
use cadmpeg_ir::design::construction::{kinds, Construction, FrameValue};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Unstated;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::extents::{DOUBLE_CLASS, MM_PER_M};
use crate::features::{feature_id, Kind, Listed};
use crate::layout::double_value;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::counted_name_end;
use crate::psm::{Cluster, Object, TypeTable};

/// The PSM class of a user coordinate system.
pub(crate) const CSYS_CLASS: &str = "CLSID_JMCoordinateSystem";
/// The associative function name stored inside a listed coordinate system.
const CSYS_FUNCTION: &[u8] = b"JMCoordinateSystemAssocFunction\0";
/// Offset of the 13-`f64` world transform (`R` row-major, `t` metres, `1.0`) (§8.2).
const TRANSFORM_OFFSET: usize = 1727;
const ORIGIN_OFFSET: usize = TRANSFORM_OFFSET + 9 * 8;
const ONE_OFFSET: usize = TRANSFORM_OFFSET + 12 * 8;
/// Target-ID offsets relative to the end of [`CSYS_FUNCTION`].
const ANGLE_OFFSETS: [(usize, &str); 3] = [
    (68, "csys-angle-x"),
    (96, "csys-angle-y"),
    (124, "csys-angle-z"),
];
const OFFSET_OFFSETS: [(usize, &str); 3] = [
    (152, "csys-offset-x"),
    (180, "csys-offset-y"),
    (208, "csys-offset-z"),
];
const MODE_OFFSET: usize = 236;
const PARENT_OFFSET: usize = 516;
const EPS_UNIT: f64 = 1e-6;

fn vec3_at(bytes: &[u8], at: usize) -> Option<Vector3> {
    let x = View::f64_le_at(bytes, at)?;
    let y = View::f64_le_at(bytes, at.checked_add(8)?)?;
    let z = View::f64_le_at(bytes, at.checked_add(16)?)?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some(Vector3::new(x, y, z))
}

fn scalar_at(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Option<f64> {
    if id == 0 {
        return None;
    }
    let object = cluster.object(id)?;
    match types.class_name(object.form, object.flags) {
        Some(DOUBLE_CLASS) => {
            View::f64_le_at(object.bytes, double_value::VALUE).filter(|value| value.is_finite())
        }
        Some("CLSID_JDim") => crate::dimension::value(object.bytes),
        _ => None,
    }
}

/// Read the right-handed orthonormal world frame at offset 1727, in millimetres.
pub(crate) fn frame(object: &Object<'_>) -> Result<Construction<kinds::Frame>, String> {
    let bytes = object.bytes;
    let x = vec3_at(bytes, TRANSFORM_OFFSET).ok_or("transform x-axis is absent or non-finite")?;
    let y =
        vec3_at(bytes, TRANSFORM_OFFSET + 24).ok_or("transform y-axis is absent or non-finite")?;
    let z =
        vec3_at(bytes, TRANSFORM_OFFSET + 48).ok_or("transform z-axis is absent or non-finite")?;
    let origin = vec3_at(bytes, ORIGIN_OFFSET).ok_or("transform origin is absent or non-finite")?;
    let one = View::f64_le_at(bytes, ONE_OFFSET)
        .filter(|value| value.is_finite())
        .ok_or("transform trailing scale word is absent or non-finite")?;
    if (one - 1.0).abs() > EPS_UNIT {
        return Err("transform trailing scale word is not 1.0".to_owned());
    }
    let unit = (x.norm() - 1.0).abs() <= EPS_UNIT
        && (y.norm() - 1.0).abs() <= EPS_UNIT
        && (z.norm() - 1.0).abs() <= EPS_UNIT;
    let ortho =
        x.dot(y).abs() <= EPS_UNIT && y.dot(z).abs() <= EPS_UNIT && z.dot(x).abs() <= EPS_UNIT;
    let right_handed = x.cross(y).dot(z) >= 1.0 - EPS_UNIT;
    if !(unit && ortho && right_handed) {
        return Err("transform rotation is not right-handed orthonormal".to_owned());
    }
    let resolved = FrameValue {
        origin: FinitePoint3::new(Point3::new(
            origin.x * MM_PER_M,
            origin.y * MM_PER_M,
            origin.z * MM_PER_M,
        ))
        .ok_or("transform origin overflows millimetres")?,
        x_axis: UnitVector3::normalized(x).ok_or("x-axis is degenerate")?,
        y_axis: UnitVector3::normalized(y).ok_or("y-axis is degenerate")?,
        z_axis: UnitVector3::normalized(z).ok_or("z-axis is degenerate")?,
    };
    Ok(Construction::<kinds::Frame> {
        resolved: Some(resolved),
        ..Construction::default()
    })
}

fn stored_options(cluster: &Cluster<'_>, types: &TypeTable, object: &Object<'_>) -> NativeOptions {
    let mut options = NativeOptions::new();
    let Some(end) = counted_name_end(object.bytes, CSYS_FUNCTION) else {
        return options;
    };
    let key = |name| CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), name);
    for (rel, name) in ANGLE_OFFSETS.into_iter().chain(OFFSET_OFFSETS) {
        if let Some(value) = end
            .checked_add(rel)
            .and_then(|at| View::u32_le_at(object.bytes, at))
            .and_then(|id| scalar_at(cluster, types, id))
            .and_then(FiniteReal::new)
        {
            if let Some(key) = key(name) {
                options.insert(key, NativeOption::Real(Dimension::Literal(value)));
            }
        }
    }
    if let Some(mode) = end
        .checked_add(MODE_OFFSET)
        .and_then(|at| View::u32_le_at(object.bytes, at))
        .and_then(|id| scalar_at(cluster, types, id))
        .and_then(FiniteReal::new)
    {
        if let Some(key) = key("csys-mode") {
            options.insert(key, NativeOption::Real(Dimension::Literal(mode)));
        }
    }
    if let Some(parent) = end
        .checked_add(PARENT_OFFSET)
        .and_then(|at| View::u32_le_at(object.bytes, at))
        .filter(|&id| id != 0)
    {
        if let Some(key) = key("csys-parent-object") {
            options.insert(
                key,
                NativeOption::Integer(Dimension::Literal(i64::from(parent))),
            );
        }
    }
    options
}

/// Project listed `CLSID_JMCoordinateSystem` features onto datum frames.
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
        .map(|(index, feature)| (feature.id.clone(), index))
        .collect::<BTreeMap<_, _>>();
    for entry in listed {
        if !matches!(&entry.kind, Kind::Other(class) if class == CSYS_CLASS) {
            continue;
        }
        let Some(feature) = feature_indices
            .get(&feature_id(entry.object))
            .and_then(|&index| ir.design.features.get_mut(index))
        else {
            continue;
        };
        let Some(object) = cluster.object(entry.object) else {
            feature.unstated = Some(Unstated::Members);
            losses.push(SolidEdgeLossCode::FeatureCsysUnread.note(format!(
                "coordinate system {:#x}: object is absent",
                entry.object
            )));
            continue;
        };
        let native_options = stored_options(cluster, types, &object);
        match frame(&object) {
            Ok(built) => {
                feature.definition.operation = FeatureOperation::Datum(Box::new(Datum {
                    element: DatumElement::Frame(built),
                    link: None,
                    native_options,
                    source_settings: BTreeMap::new(),
                }));
                losses.push(
                    SolidEdgeLossCode::FeatureCsysConstructionAssumed.note(format!(
                        "coordinate system {:#x} is stated at its stored world frame and does not \
                     follow its parent",
                        entry.object
                    )),
                );
            }
            Err(reason) => {
                if let Some(kind) = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), CSYS_CLASS)
                {
                    feature.definition.operation = FeatureOperation::Native {
                        kind,
                        marker: None,
                        native_options,
                        source_settings: BTreeMap::new(),
                    };
                }
                feature.unstated = Some(Unstated::Members);
                losses.push(
                    SolidEdgeLossCode::FeatureCsysUnread
                        .note(format!("coordinate system {:#x}: {reason}", entry.object)),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::psm::SpaceMap;
    use crate::test_support::{cluster_and_map, type_table, Object as TestObject};

    fn write_f64(bytes: &mut [u8], at: usize, value: f64) {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
    }

    fn csys_bytes(axes: [[f64; 3]; 3], origin_m: [f64; 3], one: f64) -> Vec<u8> {
        let mut bytes = vec![0_u8; 1838];
        let name_at = 200;
        bytes[name_at..name_at + 4]
            .copy_from_slice(&u32::try_from(CSYS_FUNCTION.len()).unwrap().to_le_bytes());
        bytes[name_at + 4..name_at + 4 + CSYS_FUNCTION.len()].copy_from_slice(CSYS_FUNCTION);
        let end = name_at + 4 + CSYS_FUNCTION.len();
        bytes[end + 68..end + 72].copy_from_slice(&20_u32.to_le_bytes());
        bytes[end + 152..end + 156].copy_from_slice(&21_u32.to_le_bytes());
        bytes[end + 236..end + 240].copy_from_slice(&22_u32.to_le_bytes());
        bytes[end + 516..end + 520].copy_from_slice(&30_u32.to_le_bytes());
        for (row, axis) in axes.into_iter().enumerate() {
            for (col, val) in axis.into_iter().enumerate() {
                write_f64(&mut bytes, TRANSFORM_OFFSET + row * 24 + col * 8, val);
            }
        }
        for (idx, val) in origin_m.into_iter().enumerate() {
            write_f64(&mut bytes, ORIGIN_OFFSET + idx * 8, val);
        }
        write_f64(&mut bytes, ONE_OFFSET, one);
        bytes
    }

    #[test]
    fn valid_csys_reads_right_handed_frame_in_mm_and_retains_parent() {
        let raw = csys_bytes(
            [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
            [0.01, -0.02, 0.03],
            1.0,
        );
        let objects = [
            TestObject {
                id: 10,
                form: 0,
                flags: 0,
                body: raw[8..].to_vec(),
            },
            TestObject {
                id: 20,
                form: 1,
                flags: 0,
                body: std::f64::consts::FRAC_PI_2.to_le_bytes().to_vec(),
            },
            TestObject {
                id: 21,
                form: 1,
                flags: 0,
                body: 0.01_f64.to_le_bytes().to_vec(),
            },
            TestObject {
                id: 22,
                form: 1,
                flags: 0,
                body: 2.0_f64.to_le_bytes().to_vec(),
            },
        ];
        let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
        let map = SpaceMap::parse(&map_bytes).unwrap();
        let maps = [(0, map)];
        let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
        let types = TypeTable::parse(&type_table(&[CSYS_CLASS, DOUBLE_CLASS], &[])).unwrap();
        let listed = [Listed {
            object: 10,
            kind: Kind::Other(CSYS_CLASS.to_owned()),
            suppressed: None,
        }];
        let mut ir = CadIr::empty();
        ir.design
            .features
            .push(cadmpeg_ir::design::feature::Feature {
                id: feature_id(10),
                name: None,
                suppressed: None,
                definition: cadmpeg_ir::design::feature::FeatureDefinition {
                    operation: FeatureOperation::unresolved(
                        cadmpeg_ir::design::feature::OperationFamily::Datum,
                    ),
                    assembly: None,
                    refine: None,
                    fuzzy_tolerance: None,
                },
                placement: None,
                component: None,
                driven_by: None,
                unstated: None,
                native_ref: None,
            });
        let mut losses = Vec::new();
        project(&cluster, &types, &listed, &mut ir, &mut losses);
        let FeatureOperation::Datum(datum) = &ir.design.features[0].definition.operation else {
            panic!("expected Datum");
        };
        let DatumElement::Frame(built) = &datum.element else {
            panic!("expected Frame");
        };
        let resolved = built.resolved.as_ref().unwrap();
        assert_eq!(
            resolved.origin,
            FinitePoint3::new(Point3::new(10.0, -20.0, 30.0)).unwrap()
        );
        assert_eq!(
            resolved.x_axis,
            UnitVector3::normalized(Vector3::new(0.0, 0.0, -1.0)).unwrap()
        );
        assert_eq!(
            resolved.z_axis,
            UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0)).unwrap()
        );
        let parent_key =
            CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), "csys-parent-object").unwrap();
        assert_eq!(
            datum.native_options.get(&parent_key),
            Some(&NativeOption::Integer(Dimension::Literal(30)))
        );
        assert!(losses
            .iter()
            .any(|loss| loss.code.local_code() == "feature.csys-construction-assumed"));
    }

    #[test]
    fn left_handed_or_scaled_csys_stays_unread() {
        let left_handed = csys_bytes(
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, -1.0]],
            [0.0; 3],
            1.0,
        );
        let scaled = csys_bytes(
            [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            [0.0; 3],
            2.0,
        );
        for raw in [left_handed, scaled] {
            let obj = Object {
                id: 1,
                form: 0,
                flags: 0,
                bytes: &raw,
            };
            assert!(frame(&obj).is_err());
        }
    }
}
