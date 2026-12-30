// SPDX-License-Identifier: Apache-2.0
//! Operations on whole bodies and on selected faces in the v11 design layer
//! (§6.4, §6.5).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::construction::{Construction, ConstructionInput};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body::{
    DeleteBodies, ReplaceFaces, Retention, ScaleFactors, TransformBodies, TransformMode,
    TransformStep, Transformation,
};
use cadmpeg_ir::design::ops::dressup::{Offset, OffsetResult, OffsetSet, Thicken};
use cadmpeg_ir::design::ops::shared::Locus;
use cadmpeg_ir::design::options::{
    Boolean, BooleanOp, NativeOptions, SheetOutput, Solidify, Targets, Thickness, WallSide,
};
use cadmpeg_ir::design::selection::SetSelection;
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::{FiniteReal, Length, NonZeroReal, PositiveLength};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::Exactness;

use super::body::{Source, MM_PER_CM};
use crate::design::feature_project::move_owners::move_parameter_owners;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::align::DesignAlignEnvelope;
use cadmpeg_f3d_native::records::feature::body_ops::{DesignScaleFactors, DesignScaleOperation};
use cadmpeg_f3d_native::records::feature::direct_face::{
    DesignModifyOperation, DesignMoveOperation, DesignOffsetFacesOperation,
    DesignThickenBooleanOperation, DesignThickenOperation,
};
use cadmpeg_f3d_native::records::feature::surface_ops::{
    DesignReplaceFaceOperation, DesignSurfaceOffsetOperation, DesignSurfaceOffsetSupport,
};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";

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
    } else {
        source.assume(
            F3dLossCode::ThickenFrameAssumed,
            "the members of the face and body groups are read as the thickened faces, because the prefix has no closed reading (DR-503)",
        );
        source.unstated("the result and the tangent chain");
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
        thickness,
        join: stored
            .and_then(|stored| stored.rounded_corners)
            .map(super::body::offset_join),
        boolean,
        native_options,
        ..Thicken::new(faces)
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
    let outside = signed > 0.0;
    match source.owned(PositiveLength::new(size)?, size, Quantity::LENGTH, record) {
        Dimension::Negated(parameter) => {
            let wall = Some(Dimension::Negated(parameter));
            let none = Some(Dimension::Literal(Length::new(0.0)?));
            Some(if outside {
                Thickness::Offsets {
                    outside: wall,
                    inside: none,
                }
            } else {
                Thickness::Offsets {
                    outside: none,
                    inside: wall,
                }
            })
        }
        value => Some(Thickness::OneSide {
            value: Some(value),
            side: Some(if outside {
                WallSide::Outside
            } else {
                WallSide::Inside
            }),
        }),
    }
}

fn bodies(source: &mut Source<'_>, operand: &'static str) -> SetSelection {
    let group = source.group(DesignOperandRole::BODIES_A);
    source.members(group, operand)
}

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
        ..Transformation::new()
    }
}

pub(super) fn assume_references(
    code: F3dLossCode,
    stored: &DesignMoveOperation,
    moved: &[&DesignConstructionOperandGroup],
    classified: &[u32],
    note: &str,
    source: &mut Source<'_>,
) {
    let auxiliary = source
        .scope
        .reference_members()
        .values()
        .copied()
        .filter(|index| {
            *index != stored.transform_record_index
                && !classified.contains(index)
                && !moved.iter().any(|group| {
                    group.record_index == *index
                        || group.members().iter().any(|member| member.value == *index)
                })
        })
        .collect::<Vec<_>>();
    if !auxiliary.is_empty() {
        source.assume(
            code,
            format_args!(
                "the references {auxiliary:?} are assumed to leave the stored motion unchanged{note}"
            ),
        );
    }
}

fn transform_bodies(bodies: SetSelection, transformation: Transformation) -> FeatureOperation {
    FeatureOperation::TransformBodies(Box::new(TransformBodies {
        mode: Some(TransformMode::Move),
        ..TransformBodies::new(bodies, transformation)
    }))
}

pub(super) fn move_bodies(
    stored: &DesignMoveOperation,
    source: &mut Source<'_>,
) -> FeatureOperation {
    let group = source.group(DesignOperandRole::BODIES_A);
    let bodies = source.members(group, "the moved bodies");
    let motion = motion(stored, source);
    if motion.resolved.is_some() {
        let scope = source.scope;
        if stored.scope_body_group.is_some()
            && source.component.is_some()
            && !source.read.in_root_component(scope)
        {
            source.assume(
                F3dLossCode::FeatureMoveTransformAssumed,
                "the matrix that the scope stores is read in the coordinates of the component that owns the feature (DR-306)",
            );
        }
        let owners = scope
            .reference_members()
            .values()
            .filter_map(|record| source.read.scalar_owner(scope, *record));
        let (classified, note) = match move_parameter_owners(scope, stored, owners) {
            Some((records, true)) => (records, ""),
            Some((_, false)) => (Vec::new(), ", and its parameter owners disagree with it"),
            None => (Vec::new(), ""),
        };
        assume_references(
            F3dLossCode::FeatureMoveScopeReferencesAssumed,
            stored,
            group.as_slice(),
            &classified,
            note,
            source,
        );
    }
    transform_bodies(bodies, motion)
}

pub(super) fn modify(stored: &DesignModifyOperation, source: &mut Source<'_>) -> FeatureOperation {
    let listed = &stored.body_group_record_indices;
    let operation = move_groups(&stored.motion, listed, source);
    if !stored.motion.preserves_orientation() {
        return operation;
    }
    let scope = source.scope;
    let references = scope
        .reference_members()
        .values()
        .copied()
        .collect::<Vec<_>>();
    let unlisted = references
        .iter()
        .skip(1)
        .step_by(2)
        .take(listed.len())
        .collect::<Vec<_>>();
    if !unlisted.is_empty() {
        source.assume(
            F3dLossCode::FeatureModifyUnlistedGroupsAssumed,
            format_args!(
                "the body groups {unlisted:?} that the operation does not list are assumed to select the moved bodies (DR-374)"
            ),
        );
    }
    let member = |record: u32| {
        let group = source.read.group_at(scope, record)?;
        match group.members() {
            [member] if group.role() == DesignOperandRole::BODIES_A => Some(member.value),
            _ => None,
        }
    };
    let mut breaks = Vec::new();
    if let Some(limit) = listed.len().checked_mul(2) {
        for ordinal in 0..limit {
            let Some(pair) = ordinal.checked_mul(2) else {
                break;
            };
            let Some(group_index) = pair.checked_add(1) else {
                break;
            };
            let Some(&group) = references.get(group_index) else {
                break;
            };
            let following = pair.checked_add(2).and_then(|i| references.get(i).copied());
            let held = member(group);
            if held.is_none() || held != following {
                breaks.push(group);
            }
        }
    }
    if !breaks.is_empty() {
        source.assume(
            F3dLossCode::FeatureModifyTableAssumed,
            format_args!(
                "the references {breaks:?} are not groups of one body before its member, and are assumed to leave the moved bodies unchanged (DR-374)"
            ),
        );
    }
    if let Some(state) = scope.history_state_id() {
        source.assume(
            F3dLossCode::FeatureModifyStateAssumed,
            format_args!(
                "history state {state} is assumed to leave the motion of the transform record unchanged (DR-374)"
            ),
        );
    }
    operation
}

pub(super) fn align(
    stored: &DesignAlignEnvelope,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let motion = stored.motion.as_ref()?;
    let operation = move_groups(motion, &[stored.second_reference.value], source);
    if motion.preserves_orientation() {
        source.assume(
            F3dLossCode::FeatureAlignMotionAssumed,
            format_args!(
                "source code {} and the references of the scope are assumed to leave the matrix of constructor {} unchanged (DR-120)",
                stored.source_code.value, motion.transform_record_index
            ),
        );
        if motion
            .prefix
            .as_ref()
            .is_some_and(|prefix| prefix.matrix_omitted)
        {
            source.assume(
                F3dLossCode::FeatureAlignIdentityAssumed,
                format_args!(
                    "the omitted-matrix marker of constructor {} is read as no motion (DR-120)",
                    motion.transform_record_index
                ),
            );
        }
    }
    Some(operation)
}

pub(super) fn move_groups(
    stored: &DesignMoveOperation,
    groups: &[u32],
    source: &mut Source<'_>,
) -> FeatureOperation {
    let bodies = source.listed(groups.iter().copied(), "the moved bodies");
    let motion = motion(stored, source);
    transform_bodies(bodies, motion)
}

pub(super) fn scale(stored: &DesignScaleOperation, source: &mut Source<'_>) -> FeatureOperation {
    let bodies = source.listed(
        std::iter::once(stored.body_group_record_index)
            .chain(stored.further_body_group_record_indices.iter().copied()),
        "the scaled bodies",
    );
    let unlisted = source
        .read
        .groups(source.scope)
        .iter()
        .filter(|group| group.role() == DesignOperandRole::BODIES_A)
        .map(|group| group.record_index)
        .filter(|record| {
            *record != stored.body_group_record_index
                && !stored.further_body_group_record_indices.contains(record)
        })
        .collect::<Vec<_>>();
    if !unlisted.is_empty() {
        source.assume(
            F3dLossCode::FeatureScaleUnlistedGroupsAssumed,
            format_args!(
                "the body groups {unlisted:?} that the operation does not list are assumed to select the scaled bodies"
            ),
        );
    }
    let resolved = stored.center_position.and_then(|center| {
        let [x, y, z] = center.value.map(FiniteReal::get);
        FinitePoint3::new(Point3::new(x * MM_PER_CM, y * MM_PER_CM, z * MM_PER_CM))
    });
    if resolved.is_none() {
        source.unstated("the position of the center");
    }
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
            factors: std::array::from_fn(|axis| {
                Some(factor(
                    factors[axis],
                    ["ScaleX", "ScaleY", "ScaleZ"][axis],
                    source,
                ))
            }),
            frame: None,
        },
    };
    let reference =
        ConstructionInput::coincident(source.records([stored.center_record_index], "the center"));
    let center: Construction<_> = Construction::new(vec![reference], resolved);
    if stored.assumed_layout || !unlisted.is_empty() {
        source.mark("value.bodies", Exactness::Inferred);
    }
    if stored.assumed_layout {
        source.mark("value.transformation", Exactness::Inferred);
    }
    transform_bodies(
        bodies,
        Transformation {
            steps: vec![TransformStep::Scale {
                center: Some(Locus::Point(Box::new(center))),
                factors: Some(factors),
            }],
            ..Transformation::new()
        },
    )
}

pub(super) fn remove_bodies(source: &mut Source<'_>) -> FeatureOperation {
    FeatureOperation::DeleteBodies(Box::new(DeleteBodies {
        retain: Some(Retention::DeleteSelected),
        ..DeleteBodies::new(bodies(source, "the removed bodies"))
    }))
}

fn offset(sets: Vec<OffsetSet>, result: OffsetResult) -> FeatureOperation {
    FeatureOperation::Offset(Box::new(Offset {
        sets,
        ..Offset::new(result)
    }))
}

pub(super) fn offset_faces(
    stored: Option<&DesignOffsetFacesOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const FACES: &str = "the offset faces";
    let group = source.group(DesignOperandRole::ROLE_0X10);
    let moved = source
        .read
        .bound_move_faces(source.feature)
        .filter(|picks| {
            group.is_none_or(|group| !source.read.members_state(source.scope, group, picks))
        });
    let faces = match moved {
        Some(picks) => {
            source.bound_move_faces = true;
            source.selection(picks, FACES)
        }
        None => match group {
            Some(group) => source.members(Some(group), FACES),
            None => {
                let records = source
                    .read
                    .direct_faces(source.scope)
                    .iter()
                    .map(|operand| operand.record_index())
                    .collect::<Vec<_>>();
                source.records(records, FACES)
            }
        },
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
    offset(
        vec![OffsetSet {
            distance,
            ..OffsetSet::new(faces)
        }],
        OffsetResult::Move {},
    )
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
        vec![OffsetSet {
            distance,
            ..OffsetSet::new(faces)
        }],
        OffsetResult::Copy(SheetOutput {
            solid: Some(Solidify::Sheet),
            boolean: Some(Boolean::NewBody),
            ..SheetOutput::new()
        }),
    )
}

pub(super) fn replace_faces(
    stored: Option<&DesignReplaceFaceOperation>,
    source: &mut Source<'_>,
) -> FeatureOperation {
    const FACES: &str = "the replaced faces";
    const REPLACEMENT: &str = "the replacement faces";
    let mut native_options = NativeOptions::new();
    match stored {
        Some(stored) => {
            if let Some(word) = stored.flagged_prefix_word {
                source.assume(
                    F3dLossCode::ReplaceFaceFlaggedPrefixWordAssumed,
                    format_args!("prefix word {word} is assumed not to change the operation (DR-810)"),
                );
            }
            if stored.trailing_identity.as_str() != NULL_GUID {
                source.assume(
                    F3dLossCode::ReplaceFaceIdentityAssumed,
                    format_args!(
                        "the trailing identity {} is assumed not to change the operation (DR-810)",
                        stored.trailing_identity.as_str()
                    ),
                );
            }
        }
        None => source.assume(
            F3dLossCode::ReplaceFaceFrameAssumed,
            "the groups of role 0x10 are read as the replaced faces and those of roles 0x09 and 0x21 as the replacement, because the prefix is not read (DR-810)",
        ),
    }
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
        native_options,
        ..ReplaceFaces::new(faces, replacement)
    }))
}

#[cfg(test)]
mod tests;
