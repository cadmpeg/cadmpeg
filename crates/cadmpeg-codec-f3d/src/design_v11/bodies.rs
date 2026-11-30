// SPDX-License-Identifier: Apache-2.0
//! Operations on whole bodies and on selected faces in the v11 design layer
//! (§6.4, §6.5).

use cadmpeg_ir::design::construction::Construction;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{
    DeleteBodies, MoveFaces, ReplaceFaces, Retention, ScaleFactors, TransformBodies, TransformMode,
    TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet, Thicken};
use cadmpeg_ir::design::ops::shared::Locus;
use cadmpeg_ir::design::options::{
    Boolean, BooleanOp, NativeOptions, SheetOutput, Solidify, Targets, Thickness, WallSide,
};
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FiniteReal, Length, NonZeroReal, PositiveLength};
use cadmpeg_ir::transform::Transform;

use super::body::{construction, Source, MM_PER_CM};
use crate::records::feature::body_ops::{DesignScaleFactors, DesignScaleOperation};
use crate::records::feature::direct_face::{
    DesignMoveOperation, DesignOffsetFacesOperation, DesignThickenBooleanOperation,
    DesignThickenOperation,
};
use crate::records::feature::surface_ops::{
    DesignReplaceFaceOperation, DesignSurfaceOffsetOperation, DesignSurfaceOffsetSupport,
};
use crate::records::topology::extrude_selection::DesignOperandRole;
use crate::records::topology::face::DesignFaceOperand;

/// A thickening of the members of the groups that the operation lists, else of
/// each face and body group. A symmetric thickening stores the thickness of
/// each side.
pub(super) fn thicken(
    stored: Option<&DesignThickenOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const FACES: &str = "the faces to thicken";
    let listed = stored.map_or(&[][..], |stored| &stored.group_record_indices);
    let mut faces = if listed.is_empty() {
        source.role_members(
            |role| {
                matches!(
                    role,
                    DesignOperandRole::ROLE_0X5 | DesignOperandRole::ROLE_0X12
                )
            },
            FACES,
        )
    } else {
        source.listed(listed.iter().copied(), FACES)
    };
    let mut native_options = NativeOptions::new();
    if let Some(stored) = stored {
        faces = super::body::expanded(faces, stored.tangent_chain, &mut native_options);
    }
    let thickness = stored.and_then(|stored| thickness(stored, source));
    if thickness.is_none() {
        source.unstated("the thickness");
    }
    let boolean = stored.map(|stored| match stored.boolean {
        None => Boolean::NewBody,
        Some(boolean) => Boolean::Apply {
            op: match boolean.operation {
                DesignThickenBooleanOperation::Join => BooleanOp::Join,
                DesignThickenBooleanOperation::Cut => BooleanOp::Cut,
                DesignThickenBooleanOperation::Intersect => BooleanOp::Intersect,
            },
            targets: Some(Targets::Selected(
                source.listed([boolean.target_group_record_index], "the target bodies"),
            )),
        },
    });
    FeatureOperation::Thicken(Box::new(Thicken {
        faces,
        thickness,
        boolean,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

fn thickness(stored: &DesignThickenOperation, source: &Source<'_>) -> Option<Thickness> {
    let signed = stored.signed_thickness?.get() * MM_PER_CM;
    let size = signed.abs();
    let record = stored.thickness_record_index;
    if stored.symmetric {
        let side = source.owned(Length::new(size)?, size, Quantity::LENGTH, record);
        return Some(Thickness::Offsets {
            outside: Some(side.clone()),
            inside: Some(side),
        });
    }
    Some(Thickness::OneSide {
        value: Some(source.owned(PositiveLength::new(size)?, size, Quantity::LENGTH, record)),
        side: Some(if signed > 0.0 {
            WallSide::Outside
        } else {
            WallSide::Inside
        }),
    })
}

/// The bodies that the one body group of the scope selects.
fn bodies(source: &mut Source<'_>, operand: &'static str) -> SetSelection {
    let group = source.group(DesignOperandRole::BODIES_A);
    source.members(group, operand)
}

/// The motion that `stored` holds as a matrix.
fn motion(stored: &DesignMoveOperation, source: &mut Source<'_>) -> Transformation {
    let [x, y, z, _] = stored
        .transform
        .rows()
        .map(|[x, y, z, translation]| [x, y, z, translation * MM_PER_CM]);
    let fixed = Transform::affine([x, y, z]).filter(|_| stored.preserves_orientation());
    let step = match fixed {
        Some(fixed) => TransformStep::Fixed(fixed),
        None => {
            source.unstated("the motion");
            TransformStep::Native(cadmpeg_core::nonblank_literal!("f3d:motion"))
        }
    };
    Transformation {
        steps: vec![step],
        resolved: fixed,
    }
}

fn transform_bodies(bodies: SetSelection, transformation: Transformation) -> FeatureOperation {
    FeatureOperation::TransformBodies(Box::new(TransformBodies {
        bodies,
        transformation,
        mode: Some(TransformMode::Move),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

pub(super) fn move_bodies(
    stored: &DesignMoveOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let bodies = bodies(source, "the moved bodies");
    let motion = motion(stored, source);
    transform_bodies(bodies, motion)
}

/// A motion of the bodies of the groups at `groups`.
pub(super) fn move_groups(
    stored: &DesignMoveOperation,
    groups: &[u32],
    source: &mut Source<'_>,
) -> FeatureOperation {
    let bodies = source.listed(groups.iter().copied(), "the moved bodies");
    let motion = motion(stored, source);
    transform_bodies(bodies, motion)
}

/// A motion of the faces of the group that the motion names.
pub(super) fn move_faces(
    stored: &DesignMoveOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const FACES: &str = "the moved faces";
    let faces = match &stored.face_group {
        Some(group) => source.listed([group.value], FACES),
        None => {
            let group = source.group(DesignOperandRole::ROLE_0X10);
            source.members(group, FACES)
        }
    };
    FeatureOperation::MoveFaces(Box::new(MoveFaces {
        faces,
        transformation: motion(stored, source),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// A scale of the bodies of the listed groups about the stored center, else
/// about the point of the center record.
pub(super) fn scale(stored: &DesignScaleOperation, source: &mut Source<'_>) -> FeatureOperation {
    let bodies = source.listed(
        std::iter::once(stored.body_group_record_index)
            .chain(stored.further_body_group_record_indices.iter().copied()),
        "the scaled bodies",
    );
    let factor = |value, role, source: &Source<'_>| match source
        .role(role, &ValueKind::Quantity(Quantity::REAL))
    {
        Some(parameter) => Dimension::Parameter(parameter.id.clone()),
        None => Dimension::Literal(NonZeroReal::from(value)),
    };
    let factors = match stored.factors {
        DesignScaleFactors::Uniform { factor: value, .. } => {
            ScaleFactors::Uniform(factor(value, "ScaleFactor", source))
        }
        DesignScaleFactors::PerAxis { factors, .. } => ScaleFactors::PerAxis {
            factors: factors.map(|value| Some(Dimension::Literal(NonZeroReal::from(value)))),
            frame: None,
        },
    };
    let resolved = stored.center_position.and_then(|center| {
        let [x, y, z] = center.value.map(FiniteReal::get);
        FinitePoint3::new(Point3::new(x * MM_PER_CM, y * MM_PER_CM, z * MM_PER_CM))
    });
    let reference = super::body::input(
        source.records([stored.center_record_index], "the center"),
        Some((
            cadmpeg_ir::design::construction::Subject::Whole,
            cadmpeg_ir::design::construction::Relation::Coincident,
        )),
    );
    let center: Construction<_> = construction(vec![reference], resolved);
    transform_bodies(
        bodies,
        Transformation {
            steps: vec![TransformStep::Scale {
                center: Some(Locus::Point(Box::new(center))),
                factors: Some(factors),
            }],
            resolved: None,
        },
    )
}

pub(super) fn remove_bodies(source: &mut Source<'_>) -> FeatureOperation {
    FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
        bodies: bodies(source, "the removed bodies"),
        retain: Some(Retention::DeleteSelected),
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

fn offset(sets: Vec<OffsetSet>, result: OffsetResult) -> FeatureOperation {
    FeatureOperation::Offset(Box::new(Offset {
        sets,
        result,
        join: None,
        face_meeting: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    }))
}

/// An offset of the faces of the face group, else of the faces that the scope
/// references outside its groups.
pub(super) fn offset_faces(
    stored: Option<&DesignOffsetFacesOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const FACES: &str = "the offset faces";
    let faces = match source.group(DesignOperandRole::ROLE_0X10) {
        Some(group) => source.members(Some(group), FACES),
        None => {
            let records = source
                .read
                .direct_faces(source.scope)
                .into_iter()
                .map(DesignFaceOperand::record_index)
                .collect::<Vec<_>>();
            source.records(records, FACES)
        }
    };
    let distance = match stored {
        Some(stored) => {
            let value = stored.distance.get() * MM_PER_CM;
            Length::new(value).map(|length| {
                source.owned(
                    length,
                    value,
                    Quantity::LENGTH,
                    stored.distance_record_index,
                )
            })
        }
        None => source
            .role("distance", &ValueKind::Quantity(Quantity::LENGTH))
            .map(|parameter| Dimension::Parameter(parameter.id.clone())),
    };
    if distance.is_none() {
        source.unstated("the distance");
    }
    offset(vec![OffsetSet { faces, distance }], OffsetResult::Move {})
}

pub(super) fn offset_surface(
    stored: &DesignSurfaceOffsetOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const FACES: &str = "the offset faces";
    let faces = match &stored.support {
        DesignSurfaceOffsetSupport::FaceGroups {
            group_record_indices,
        } => source.listed(group_record_indices.iter().copied(), FACES),
        DesignSurfaceOffsetSupport::BoundaryCarrier {
            boundary_record_index,
            ..
        }
        | DesignSurfaceOffsetSupport::BodyCarrier {
            boundary_record_index,
            ..
        } => source.records([*boundary_record_index], FACES),
    };
    let value = stored.distance.get() * MM_PER_CM;
    let distance = Length::new(value).map(|length| {
        source.owned(
            length,
            value,
            Quantity::LENGTH,
            stored.distance_record_index,
        )
    });
    if distance.is_none() {
        source.unstated("the distance");
    }
    offset(
        vec![OffsetSet { faces, distance }],
        OffsetResult::Copy(SheetOutput {
            solid: Some(Solidify::Sheet),
            boolean: Some(Boolean::NewBody),
        }),
    )
}

/// A replacement of the faces of the target groups by those of the replacement
/// groups: the listed groups, else the groups of the two roles.
pub(super) fn replace_faces(
    stored: Option<&DesignReplaceFaceOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const FACES: &str = "the replaced faces";
    const REPLACEMENT: &str = "the replacement faces";
    let mut native_options = NativeOptions::new();
    let (faces, replacement) = match stored {
        Some(stored) => (
            super::body::expanded(
                source.listed(stored.target_group_record_indices.iter().copied(), FACES),
                stored.tangent_chain,
                &mut native_options,
            ),
            source.listed(
                stored.replacement_group_record_indices.iter().copied(),
                REPLACEMENT,
            ),
        ),
        None => {
            source.unstated("the tangent chain of the replaced faces");
            (
                source.role_members(|role| role == DesignOperandRole::ROLE_0X10, FACES),
                source.role_members(
                    |role| {
                        matches!(
                            role,
                            DesignOperandRole::ROLE_0X9 | DesignOperandRole::ROLE_0X21
                        )
                    },
                    REPLACEMENT,
                ),
            )
        }
    };
    FeatureOperation::ReplaceFaces(Box::new(ReplaceFaces {
        faces,
        replacement,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

#[cfg(test)]
mod tests;
