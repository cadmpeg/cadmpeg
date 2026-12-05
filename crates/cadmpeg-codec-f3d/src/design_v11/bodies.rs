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
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FiniteReal, Length, NonZeroReal, PositiveLength};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FinitePoint3;

use super::body::{construction, Source, MM_PER_CM};
use crate::design::feature_project::move_owners::move_parameter_owners;
use crate::loss::F3dLossCode;
use crate::records::feature::align::DesignAlignEnvelope;
use crate::records::feature::body_ops::{DesignScaleFactors, DesignScaleOperation};
use crate::records::feature::direct_face::{
    DesignModifyOperation, DesignMoveOperation, DesignOffsetFacesOperation,
    DesignThickenBooleanOperation, DesignThickenOperation,
};
use crate::records::feature::surface_ops::{
    DesignReplaceFaceOperation, DesignSurfaceOffsetOperation, DesignSurfaceOffsetSupport,
};
use crate::records::topology::construction::DesignConstructionOperandGroup;
use crate::records::topology::extrude_selection::DesignOperandRole;

const NULL_GUID: &str = "00000000-0000-0000-0000-000000000000";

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
        faces,
        thickness,
        boolean,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The thickness of `stored`. A one-sided thickness whose parameter holds the
/// signed value binds that parameter negated, which only a signed offset can:
/// the wall is then the offset on its side and zero on the other.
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

/// Assume that the references of the scope outside `moved`, `classified` and
/// the transform record leave the stored motion unchanged.
fn assume_references(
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
    let group = source.group(DesignOperandRole::BODIES_A);
    let bodies = source.members(group, "the moved bodies");
    let motion = motion(stored, source);
    if motion.resolved.is_some() {
        let scope = source.scope;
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

/// A motion of the bodies of the groups that a Modify feature lists. Its
/// ordered references hold two groups of one member for each listed group.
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
    let breaks = (0..2 * listed.len())
        .filter_map(|ordinal| {
            let group = *references.get(1 + 2 * ordinal)?;
            let following = references.get(2 + 2 * ordinal).copied();
            let held = member(group);
            (held.is_none() || held != following).then_some(group)
        })
        .collect::<Vec<_>>();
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

/// The motion of an Align feature, whose body group its envelope names.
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
    let (faces, group) = match &stored.face_group {
        Some(named) => {
            let group = source.read.group_at(source.scope, named.value);
            (source.listed([named.value], FACES), group)
        }
        None => {
            let group = source.group(DesignOperandRole::ROLE_0X10);
            (source.members(group, FACES), group)
        }
    };
    let transformation = motion(stored, source);
    if transformation.resolved.is_some() {
        source.assume(
            F3dLossCode::FeatureMoveFaceMatrixAssumed,
            format_args!(
                "transform record {} is read as a motion of the input faces in model coordinates, in centimetres (DR-401)",
                stored.transform_record_index
            ),
        );
        assume_references(
            F3dLossCode::FeatureMoveFaceScopeReferencesAssumed,
            stored,
            group.as_slice(),
            &[],
            " (DR-401)",
            source,
        );
    }
    if stored.face_group.is_none() && group.is_some() {
        source.assume(
            F3dLossCode::FeatureMoveFaceScopeReferencesAssumed,
            "the one group of the face role is read as the moved faces (DR-402)",
        );
    }
    FeatureOperation::MoveFaces(Box::new(MoveFaces {
        faces,
        transformation,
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
    if stored.matrix_offset.is_some() {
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
                .iter()
                .map(|operand| operand.record_index())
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
    match stored {
        Some(stored) => {
            source.assume(
                F3dLossCode::ReplaceFaceTangentChainAssumed,
                "the prefix Boolean is read as the tangent chain of the replaced faces (DR-810)",
            );
            if let Some(word) = stored.flagged_prefix_word {
                source.assume(
                    F3dLossCode::ReplaceFaceFlaggedPrefixWordAssumed,
                    format_args!("prefix word {word} is assumed not to change the operation (DR-810)"),
                );
            }
            if stored.trailing_identity.as_str() != NULL_GUID {
                source.assume(
                    F3dLossCode::ReplaceFaceIdentityAssumed,
                    "the trailing identity is assumed not to change the operation (DR-810)",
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
        faces,
        replacement,
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

#[cfg(test)]
mod tests;
