// SPDX-License-Identifier: Apache-2.0
//! The solid primitives of a Design.

use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;

use crate::ids::native_stream;
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::DesignExtrudeOperation;
use crate::records::feature::primitives::DesignBoxPrimitive;
use crate::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use crate::records::placement_construction::DesignPlacementConstruction;
use crate::records::sketch_placement::SketchPlacementMatrix;

const MM_PER_CM: f64 = 10.0;

/// A size in centimetres and the record that holds it.
#[derive(Clone, Copy)]
pub(crate) struct Size {
    pub(crate) value: f64,
    pub(crate) record: u32,
}

pub(crate) enum Shape {
    /// The sizes along the axes of the frame.
    Box([Size; 3]),
    /// A cylinder along the z axis of the frame.
    Cylinder {
        diameter: Size,
        height: Size,
    },
    Sphere {
        diameter: Size,
    },
    /// A torus about the z axis of the frame.
    Torus {
        major: Size,
        minor: Size,
    },
}

/// The primitive that a scope stores.
pub(crate) struct Primitive {
    pub(crate) shape: Shape,
    /// The frame in millimetres; `None` where it is not read.
    pub(crate) frame: Option<Transform>,
    /// The record that the frame is constructed from.
    pub(crate) placement: Option<u32>,
    pub(crate) operation: DesignExtrudeOperation,
}

fn size(value: f64, record: u32) -> Size {
    Size { value, record }
}

/// The frame of `matrix`, whose translation is in centimetres.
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
            // A negative size runs against its axis: the corner moves to the
            // other end of that edge.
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
                operation: stored.operation,
            }
        }
        DesignScopePayload::CylinderPrimitive(Some(stored)) => {
            let frame = match &stored.transform {
                // A negative height runs against the axis of the stored frame.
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
                operation: stored.operation,
            }
        }
        DesignScopePayload::SpherePrimitive(Some(stored)) => {
            let support = stored
                .support_transform
                .map_or(SketchPlacementMatrix::IDENTITY, |support| support.value);
            let local = stored.transform.rows();
            let row = |axis: usize| {
                let along = |column: usize| {
                    support[axis][0] * local[0][column]
                        + support[axis][1] * local[1][column]
                        + support[axis][2] * local[2][column]
                };
                [
                    along(0),
                    along(1),
                    along(2),
                    (along(3) + support[axis][3]) * MM_PER_CM,
                ]
            };
            Primitive {
                shape: Shape::Sphere {
                    diameter: size(stored.diameter.get(), stored.diameter_record_index),
                },
                frame: Some(Transform::affine([row(0), row(1), row(2)])?),
                placement: stored.placement_record_index,
                operation: stored.operation,
            }
        }
        DesignScopePayload::TorusPrimitive(Some(stored)) => Primitive {
            shape: Shape::Torus {
                major: size(
                    stored.major_diameter.get(),
                    stored.major_diameter_record_index,
                ),
                minor: size(
                    stored.minor_diameter.get(),
                    stored.minor_diameter_record_index,
                ),
            },
            frame: Some(frame(stored.transform)?),
            placement: None,
            operation: stored.operation,
        },
        _ => return None,
    })
}

/// The frame of a box in model space and the record of its support. The frame
/// that the box stores lies in its support frame, and the planar offsets move
/// the corner along the axes of the stored frame.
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
    let [x, y, z, _] = matrix.rows();
    let local = Transform::affine([x, y, z].map(|[x, y, z, translation]| {
        [
            x,
            y,
            z,
            (translation + x * offset_x + y * offset_y) * MM_PER_CM,
        ]
    }))?;
    // The placement precedes the first of the five owner members, whose
    // order need not follow the box fields.
    let members: Vec<u32> = scope.reference_members().values().copied().collect();
    let owners = [
        stored.length_record_index,
        stored.width_record_index,
        stored.height_record_index,
        stored.offset_x_record_index,
        stored.offset_y_record_index,
    ];
    let record = members
        .iter()
        .position(|member| owners.contains(member))
        .and_then(|ordinal| ordinal.checked_sub(1))
        .and_then(|ordinal| members.get(ordinal))
        .copied();
    let support = record.and_then(|record| support_frame(scope, record, placements));
    let composed =
        support.and_then(|(support, assumed)| Some((support.compose(local).ok()?, assumed)));
    let (placed, assumption) = match composed {
        Some((placed, false)) => (placed, None),
        Some((placed, true)) => (
            placed,
            Some((
                F3dLossCode::FeatureBoxSupportFlagsAssumed,
                "uses its stored support frame despite unresolved placement flags",
            )),
        ),
        None => (
            local,
            Some((
                F3dLossCode::FeatureBoxSupportFrameAssumed,
                "applies an identity support frame because its placement construction has no unique usable frame",
            )),
        ),
    };
    if let Some((code, assumption)) = assumption {
        losses.push(code.note(format!("Box scope {} {assumption} (DR-123)", scope.id)));
    }
    if offset_x != 0.0 || offset_y != 0.0 {
        losses.push(F3dLossCode::FeatureBoxOffsetFrameAssumed.note(format!(
            "Box scope {} applies its planar offsets along the stored frame's local axes (DR-123)",
            scope.id
        )));
    }
    Some((placed, record))
}

/// The frame of the placement construction at `record`, and whether its flags
/// leave the frame assumed.
fn support_frame(
    scope: &DesignParameterScope,
    record: u32,
    placements: &[DesignPlacementConstruction],
) -> Option<(Transform, bool)> {
    let stream = native_stream(&scope.id)?;
    let mut candidates = placements.iter().filter(|placement| {
        native_stream(&placement.id) == Some(stream) && placement.record_index == u64::from(record)
    });
    let placement = candidates.next().filter(|_| candidates.next().is_none())?;
    let checked = crate::design::decode::placement_construction::checked_solved_frame(placement);
    let fields = &placement.fields;
    let assumed =
        checked.is_none() || fields.inferred_x_axis.value != 0 || fields.inferred_z_axis.value != 0;
    let matrix = checked
        .map(|frame| frame.value)
        .or_else(|| fields.matrix.as_ref().map(|matrix| matrix.value))
        .or_else(|| {
            let identity = fields.identity.as_ref()?;
            identity.value.then_some(SketchPlacementMatrix::IDENTITY)
        })?;
    frame(matrix)
        .filter(Transform::is_proper_rigid)
        .map(|frame| (frame, assumed))
}
