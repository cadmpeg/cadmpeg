// SPDX-License-Identifier: Apache-2.0
//! The solid primitives of a Design.

use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveReal;
use cadmpeg_ir::transform::Transform;

use crate::design::decode::placement_construction::{sole_record, support_frame};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::primitives::{
    DesignBoxPrimitive, DesignTorusPosition, DesignTorusPrimitive,
};
use cadmpeg_f3d_native::records::feature::scope::{
    DesignParameterScope, DesignScopePayload, DesignWorkPlaneInputSelection,
};
use cadmpeg_f3d_native::records::placement_construction::DesignPlacementConstruction;
use cadmpeg_f3d_native::records::sketch_placement::SketchPlacementMatrix;

use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;

#[derive(Clone, Copy)]
pub(crate) struct Size {
    pub(crate) value: f64,
    pub(crate) record: u32,
}

pub(crate) enum Shape {
    Box([Size; 3]),
    Cylinder {
        diameter: Size,
        height: Size,
    },
    Sphere {
        diameter: Size,
    },
    Torus {
        major: Size,
        minor: Size,
        position: DesignTorusPosition,
    },
}

pub(crate) struct Primitive {
    pub(crate) shape: Shape,
    pub(crate) frame: Option<Transform>,
    pub(crate) placement: Option<u32>,
    /// The entity selection that the placement is built on.
    pub(crate) support: Option<DesignWorkPlaneInputSelection>,
    pub(crate) operation: DesignExtrudeOperation,
}

fn size(value: f64, record: u32) -> Size {
    Size { value, record }
}

fn frame(matrix: SketchPlacementMatrix) -> Option<Transform> {
    let [x, y, z, _] = matrix.rows();
    Transform::affine([x, y, z].map(|[x, y, z, translation]| [x, y, z, translation * MM_PER_CM]))
}

pub(crate) fn read(
    scope: &DesignParameterScope,
    placements: &[DesignPlacementConstruction],
    losses: &mut Vec<LossNote>,
) -> Option<Primitive> {
    Some(match scope.payload() {
        DesignScopePayload::BoxPrimitive(Some(stored)) => {
            let (frame, placement) = box_frame(scope, stored, placements, losses)?;
            let signed = [stored.length.get(), stored.width.get(), stored.height.get()];
            let [x, y, z] = signed.map(|value| value.min(0.0) * MM_PER_CM);
            let corner =
                Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])?;
            Primitive {
                shape: Shape::Box([
                    size(signed[0].abs(), stored.length_record_index),
                    size(signed[1].abs(), stored.width_record_index),
                    size(signed[2].abs(), stored.height_record_index),
                ]),
                frame: Some(frame.compose(corner).ok()?),
                placement,
                support: stored.support_selection.clone(),
                operation: stored.operation,
            }
        }
        DesignScopePayload::CylinderPrimitive(Some(stored)) => {
            let frame = match &stored.transform {
                Some(matrix) => {
                    let direction = stored.height.get().signum();
                    let [x, y, z, _] = matrix.value.rows();
                    Some(Transform::affine([x, y, z].map(
                        |[x, y, z, translation]| {
                            [x, y * direction, z * direction, translation * MM_PER_CM]
                        },
                    ))?)
                }
                None => None,
            };
            Primitive {
                shape: Shape::Cylinder {
                    diameter: size(stored.diameter.get(), stored.diameter_record_index),
                    height: size(stored.height.get().abs(), stored.height_record_index),
                },
                frame,
                placement: stored
                    .construction
                    .as_ref()
                    .map(|construction| construction.placement_record_index),
                support: stored.support_selection.clone(),
                operation: stored.operation,
            }
        }
        DesignScopePayload::SpherePrimitive(Some(stored)) => {
            let support = Transform::from_matrix(
                stored
                    .support_transform
                    .map_or(SketchPlacementMatrix::IDENTITY, |support| support.value)
                    .rows(),
            )?;
            let local = Transform::from_matrix(stored.transform.rows())?;
            let frame = support
                .compose(local)
                .ok()?
                .scaled_translation(PositiveReal::new(MM_PER_CM)?)?;
            Primitive {
                shape: Shape::Sphere {
                    diameter: size(stored.diameter.get(), stored.diameter_record_index),
                },
                frame: Some(frame),
                placement: stored.placement_record_index,
                support: None,
                operation: stored.operation,
            }
        }
        DesignScopePayload::TorusPrimitive(Some(stored)) => {
            let minor = stored.minor_diameter.get();
            let major = stored.major_diameter.get()
                + match stored.position {
                    DesignTorusPosition::OnCenter | DesignTorusPosition::Unknown(_) => 0.0,
                    DesignTorusPosition::Outside => minor,
                    DesignTorusPosition::Inside => -minor,
                };
            Primitive {
                shape: Shape::Torus {
                    major: size(major, stored.major_diameter_record_index),
                    minor: size(minor, stored.minor_diameter_record_index),
                    position: stored.position,
                },
                frame: Some(torus_frame(scope, stored, placements, losses)?),
                placement: Some(stored.placement_record_index),
                support: None,
                operation: stored.operation,
            }
        }
        _ => return None,
    })
}

fn torus_frame(
    scope: &DesignParameterScope,
    stored: &DesignTorusPrimitive,
    placements: &[DesignPlacementConstruction],
    losses: &mut Vec<LossNote>,
) -> Option<Transform> {
    let mut assume = |code: F3dLossCode, assumption: &str| {
        losses.push(code.note(format!("Torus scope {} {assumption} (DR-552)", scope.id)));
    };
    if stored.local_frame_assumed {
        assume(
            F3dLossCode::TorusLocalFrameAssumed,
            "uses the rigid local matrix despite an unresolved matrix marker",
        );
    }
    if let DesignTorusPosition::Unknown(code) = stored.position {
        assume(
            F3dLossCode::TorusPositionAssumed,
            &format!(
                "reads its major diameter on the tube centres although position {code} is unknown"
            ),
        );
    }
    let local = frame(stored.transform)?;
    let (placed, support) = supported(
        scope,
        Some(stored.placement_record_index),
        placements,
        local,
    );
    match support {
        Support::Settled => {}
        Support::FlagsAssumed => {
            assume(F3dLossCode::TorusPlacementFlagsAssumed, FLAGS_ASSUMED);
        }
        Support::Identity => {
            assume(F3dLossCode::TorusPlacementFrameAssumed, IDENTITY_ASSUMED);
        }
    }
    Some(placed)
}

const FLAGS_ASSUMED: &str = "uses its stored support frame despite unresolved placement flags";
const IDENTITY_ASSUMED: &str = "applies an identity support frame because its placement construction has no unique usable frame";

enum Support {
    Settled,
    FlagsAssumed,
    Identity,
}

fn supported(
    scope: &DesignParameterScope,
    record: Option<u32>,
    placements: &[DesignPlacementConstruction],
    local: Transform,
) -> (Transform, Support) {
    record
        .and_then(|record| sole_record(scope, record, placements))
        .and_then(support_frame)
        .and_then(|(support, assumed)| Some((frame(support.value)?.compose(local).ok()?, assumed)))
        .map_or((local, Support::Identity), |(placed, assumed)| {
            let support = if assumed {
                Support::FlagsAssumed
            } else {
                Support::Settled
            };
            (placed, support)
        })
}

fn box_frame(
    scope: &DesignParameterScope,
    stored: &DesignBoxPrimitive,
    placements: &[DesignPlacementConstruction],
    losses: &mut Vec<LossNote>,
) -> Option<(Transform, Option<u32>)> {
    let [offset_x, offset_y] = [stored.offset_x.get(), stored.offset_y.get()];
    let Some(matrix) = stored.transform else {
        let frame = Transform::affine([
            [1.0, 0.0, 0.0, offset_x * MM_PER_CM],
            [0.0, 1.0, 0.0, offset_y * MM_PER_CM],
            [0.0, 0.0, 1.0, 0.0],
        ])?;
        return Some((frame, None));
    };
    let [x, y, z, _] = matrix.value.rows();
    let local = Transform::affine([x, y, z].map(|[x, y, z, translation]| {
        [
            x,
            y,
            z,
            (translation + x * offset_x + y * offset_y) * MM_PER_CM,
        ]
    }))?;
    let record = box_placement_record(scope, stored);
    let (placed, support) = supported(scope, record, placements, local);
    let assumption = match support {
        Support::Settled => None,
        Support::FlagsAssumed => Some((F3dLossCode::FeatureBoxSupportFlagsAssumed, FLAGS_ASSUMED)),
        Support::Identity => Some((F3dLossCode::FeatureBoxSupportFrameAssumed, IDENTITY_ASSUMED)),
    };
    if let Some((code, assumption)) = assumption {
        let named = record.map_or_else(
            || "its references name none".to_owned(),
            |record| format!("record {record}"),
        );
        losses.push(code.note(format!(
            "Box scope {} {assumption}: {named} (DR-123).",
            scope.id
        )));
    }
    if offset_x != 0.0 || offset_y != 0.0 {
        losses.push(F3dLossCode::FeatureBoxOffsetFrameAssumed.note(format!(
            "Box scope {} applies its planar offsets along the stored frame's local axes (DR-123).",
            scope.id
        )));
    }
    Some((placed, record))
}

/// The placement of a box: the ordered reference before the first of its five
/// owners, whose order can differ from that of the box fields.
fn box_placement_record(scope: &DesignParameterScope, stored: &DesignBoxPrimitive) -> Option<u32> {
    let owners = [
        stored.length_record_index,
        stored.width_record_index,
        stored.height_record_index,
        stored.offset_x_record_index,
        stored.offset_y_record_index,
    ];
    member_before(scope, |member| owners.contains(&member))
}

/// The ordered reference of `scope` before the first one that `named` holds for.
fn member_before(scope: &DesignParameterScope, named: impl Fn(u32) -> bool) -> Option<u32> {
    let members: Vec<u32> = scope.reference_members().values().copied().collect();
    let ordinal = members.iter().position(|member| named(*member))?;
    members.get(ordinal.checked_sub(1)?).copied()
}

/// The record of the support selection of a box or cylinder that stores a
/// placement: the ordered reference before the placement.
pub(crate) fn support_selection_record(scope: &DesignParameterScope) -> Option<u32> {
    let placement = match scope.payload() {
        DesignScopePayload::BoxPrimitive(Some(stored)) if stored.transform.is_some() => {
            box_placement_record(scope, stored)?
        }
        DesignScopePayload::CylinderPrimitive(Some(stored)) => {
            stored.construction.as_ref()?.placement_record_index
        }
        _ => return None,
    };
    member_before(scope, |member| member == placement)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::placement_construction::primitive_scope;
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_f3d_native::records::feature::primitives::{
        DesignCylinderPrimitive, DesignSolidPrimitive,
    };
    use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;

    #[test]
    fn sphere_primitive_cancels_large_translations_without_overflow() {
        let sphere = json::from_value(cadmpeg_core::json!({
            "placement_record_index": 255,
            "transform": [
                [1.0, 0.0, 0.0, 1.29e308],
                [0.0, 1.0, 0.0, 1.29e308],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0]
            ],
            "transform_offset": 20,
            "support_transform": {
                "value": [
                    [0.6, 0.8, 0.0, -1.79e308],
                    [-0.8, 0.6, 0.0, 0.258e308],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0]
                ],
                "offset": 40
            },
            "diameter": 1.7,
            "diameter_record_index": 259,
            "diameter_offset": 440,
            "operation": "new_body",
            "operation_offset": 20
        }))
        .unwrap();
        let scope = primitive_scope(
            "f3d:Design/BulkStream.dat:scope#1",
            DesignFeatureKind::SpherePrimitive,
            vec![251, 255, 259, 264],
            DesignSolidPrimitive::Sphere(sphere),
        );
        let mut losses = Vec::new();
        let primitive =
            read(&scope, &[], &mut losses).expect("canceling sphere translations must succeed");
        let tx = primitive.frame.expect("frame").translation().get().x;
        assert!((tx - 1.6e307).abs() < 1.0e294, "got {tx}");
    }

    #[test]
    fn the_support_selection_is_the_member_before_the_placement() {
        let scope = |kind, members: &[u32], primitive| {
            primitive_scope(
                "f3d:Design/BulkStream.dat:scope#1",
                kind,
                members.to_vec(),
                primitive,
            )
        };
        let mut wire = cadmpeg_core::json!({
            "length":2.0,"length_record_index":61,"length_offset":0,
            "width":3.0,"width_record_index":62,"width_offset":0,
            "height":4.0,"height_record_index":63,"height_offset":0,
            "offset_x":0.0,"offset_x_record_index":64,"offset_x_offset":0,
            "offset_y":0.0,"offset_y_record_index":65,"offset_y_offset":0,
            "operation":"join","operation_offset":0
        });
        let unplaced: DesignBoxPrimitive = json::from_value(wire.clone()).unwrap();
        wire["transform"] = cadmpeg_core::json!([
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0]
        ]);
        wire["transform_offset"] = cadmpeg_core::json!(72);
        let placed: DesignBoxPrimitive = json::from_value(wire).unwrap();
        for members in [
            &[70, 71, 20, 21, 61, 62, 63, 64, 65, 66][..],
            &[20, 21, 61, 62, 63, 64, 65, 66, 70, 71],
        ] {
            for (stored, expected) in [(&unplaced, None), (&placed, Some(20))] {
                let stored = DesignSolidPrimitive::Box(stored.clone());
                let scope = scope(DesignFeatureKind::BoxPrimitive, members, stored);
                assert_eq!(support_selection_record(&scope), expected, "{members:?}");
            }
        }

        let cylinder: DesignCylinderPrimitive = json::from_value(cadmpeg_core::json!({
            "height":2.0,"height_record_index":61,"height_offset":0,
            "diameter":1.0,"diameter_record_index":62,"diameter_offset":0,
            "construction":{"placement_record_index":21},
            "operation":"join","operation_offset":0
        }))
        .unwrap();
        for (members, expected) in [
            (&[70, 71, 20, 21, 61, 62, 63][..], Some(20)),
            (&[20, 21, 61, 62, 63][..], Some(20)),
            (&[21, 61, 62, 63][..], None),
        ] {
            let stored = DesignSolidPrimitive::Cylinder(cylinder.clone());
            let scope = scope(DesignFeatureKind::CylinderPrimitive, members, stored);
            assert_eq!(support_selection_record(&scope), expected, "{members:?}");
        }
    }
}
