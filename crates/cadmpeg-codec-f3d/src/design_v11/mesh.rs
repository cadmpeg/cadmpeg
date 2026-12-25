// SPDX-License-Identifier: Apache-2.0
//! Mesh operations in the v11 design layer (§6.6).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::ops::surface::{
    MeshConversion, MeshCut, MeshFeature, MeshFill, MeshKind, ReduceTarget,
};
use cadmpeg_ir::design::options::{BooleanOp, NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::selection::{MemberOrder, PickTarget, Selection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::{FiniteReal, Fraction, PositiveLength};

use super::body::Source;
use super::{pattern, read};
use crate::loss::F3dLossCode;
use crate::records::feature::mesh_face_groups::DesignMeshFaceGroups;
use crate::records::feature::mesh_operation::{DesignMeshOperation, DesignMeshSettings};
use crate::records::feature::mesh_sources::DesignMeshSource;

/// A mesh operation on the mesh bodies of its source group. `None` where a
/// source member selects its body in another form than a whole body.
pub(super) fn mesh(
    stored: &DesignMeshOperation,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let scope = source.scope;
    let groups = scope.mesh_sources.as_slice();
    // The later groups of a combine hold its tools. A conversion takes the
    // bodies of all its groups.
    let (targets, tools) = match stored.settings {
        DesignMeshSettings::Combine { .. } => groups.split_at(groups.len().min(1)),
        _ => (groups, &[][..]),
    };
    if !takes_whole_bodies(source, groups) {
        return None;
    }
    let bodies = bodies(source, targets, "the source mesh bodies");
    let mut native_options = NativeOptions::new();
    let mut source_settings = NativeOptions::new();
    if let Some(word) = stored.prefix_word {
        native_options.insert(
            cadmpeg_ir::codec_name!("f3d:mesh_prefix_word"),
            selector(word),
        );
    }
    if !stored.deviations.is_empty() {
        source.unstated("the nonstandard scope fields");
    }
    let states_output = !matches!(
        stored.settings,
        DesignMeshSettings::Remove
            | DesignMeshSettings::Separate { .. }
            | DesignMeshSettings::Convert { .. }
    );
    if states_output && stored.output_geometry.is_none() {
        source.unstated("the mesh that the operation makes");
    }
    let kind = match stored.settings {
        DesignMeshSettings::Combine {
            operation,
            algorithm,
            keep_tools,
        } => {
            if stored.output_geometry.is_some() && stored.output_geometry == stored.input_geometry {
                source.unstated("the component that receives the result");
            }
            let op = match operation {
                0 => Some(BooleanOp::Join),
                1 => Some(BooleanOp::Cut),
                2 => Some(BooleanOp::Intersect),
                _ => {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("f3d:mesh_combine_operation"),
                        selector(operation),
                    );
                    native_setting(source, "the combine operation", operation);
                    None
                }
            };
            match algorithm {
                Some(algorithm) => {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("f3d:mesh_combine_algorithm"),
                        selector(algorithm),
                    );
                }
                None => source.assume(
                    F3dLossCode::MeshCombineVersionAssumed,
                    "the operation selector and the control byte of a version-1 combine read as those of version 2 (MC-06)",
                ),
            }
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:mesh_combine_keep_tools"),
                flag(keep_tools),
            );
            MeshKind::Combine {
                tools: self::bodies(source, tools, "the tool mesh bodies"),
                op,
            }
        }
        DesignMeshSettings::PlaneCut {
            cut,
            matrix,
            fill,
            side,
            plane_group,
            output_group: _,
        } => {
            let group = plane_group.and_then(|record| source.read.group_at(scope, record));
            let (cut, flip_is_stated) = match cut {
                0 => {
                    let flip = match side {
                        0 => Some(false),
                        1 => Some(true),
                        _ => None,
                    };
                    (Some(MeshCut::Trim { flip }), flip.is_some())
                }
                1 => (Some(MeshCut::SplitBodies), false),
                _ => {
                    native_options
                        .insert(cadmpeg_ir::codec_name!("f3d:mesh_cut_type"), selector(cut));
                    native_setting(source, "the cut", cut);
                    (None, false)
                }
            };
            if side != 0 && !flip_is_stated {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:plane_cut_side"),
                    selector(u32::from(side)),
                );
            }
            if matches!(cut, Some(MeshCut::Trim { flip: None })) {
                native_setting(source, "the kept side", u32::from(side));
            }
            let picks_datum = group.is_some_and(|group| {
                matches!(
                    source.read.members(scope, group).as_slice(),
                    [pick] if matches!(pick.target, PickTarget::Datum { .. })
                )
            });
            if flip_is_stated && !picks_datum {
                source.assume(
                    F3dLossCode::MeshCutSideAssumed,
                    "the kept side follows the normal of a cutting plane that is no work plane (MC-10)",
                );
            }
            // An identity matrix moves no plane, whichever its convention.
            let plane = if matrix.map(FiniteReal::get) == IDENTITY {
                Some(super::draft::plane(group, "the cutting plane", source))
            } else {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:plane_cut_matrix"),
                    NativeOption::List(
                        matrix
                            .iter()
                            .map(|value| NativeOption::Real(Dimension::Literal(*value)))
                            .collect(),
                    ),
                );
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:plane_cut_plane"),
                    NativeOption::OrderedSelection(
                        source.members(group, "the plane that the matrix moves"),
                    ),
                );
                source.unstated("the cutting plane, which the stored matrix moves (MC-07)");
                None
            };
            let fill = match (&cut, fill) {
                (Some(_), 0) => Some(MeshFill::Open),
                (Some(_), 1) => Some(MeshFill::Minimal),
                // A cut that keeps the mesh whole leaves nothing to close.
                (held, _) => {
                    let options = if held.is_some() {
                        native_setting(source, "the fill", fill);
                        &mut native_options
                    } else {
                        &mut source_settings
                    };
                    options.insert(
                        cadmpeg_ir::codec_name!("f3d:mesh_fill_type"),
                        selector(fill),
                    );
                    None
                }
            };
            MeshKind::PlaneCut { plane, cut, fill }
        }
        DesignMeshSettings::Repair {
            density_owner,
            offset_owner,
            rebuild_mode,
            method,
        } => {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:mesh_repair_method"),
                selector(method),
            );
            // The rebuild settings act only where the method rebuilds.
            let rebuilds = method == REBUILD;
            let options = if rebuilds {
                &mut native_options
            } else {
                &mut source_settings
            };
            options.insert(
                cadmpeg_ir::codec_name!("f3d:mesh_rebuild_mode"),
                selector(rebuild_mode),
            );
            for (record, key, kind, operand) in [
                (
                    density_owner,
                    cadmpeg_ir::codec_name!("f3d:mesh_rebuild_density"),
                    REAL,
                    "the rebuild density",
                ),
                (
                    offset_owner,
                    cadmpeg_ir::codec_name!("f3d:mesh_rebuild_offset"),
                    LENGTH,
                    "the rebuild offset",
                ),
            ] {
                if !keep(source, record, &kind, key, options) && (rebuilds || record.is_some()) {
                    source.unstated(operand);
                }
            }
            MeshKind::Repair
        }
        DesignMeshSettings::Remesh {
            density_owner,
            preserve_sharp_edges,
            distribution,
            shape_preservation_owner,
            preserve_boundaries,
            edge_length_owner,
            target,
        } => {
            for (key, option) in [
                (
                    cadmpeg_ir::codec_name!("f3d:mesh_distribution"),
                    selector(distribution),
                ),
                (
                    cadmpeg_ir::codec_name!("f3d:mesh_remesh_target"),
                    selector(target),
                ),
                (
                    cadmpeg_ir::codec_name!("f3d:mesh_preserve_sharp_edges"),
                    flag(u8::from(preserve_sharp_edges)),
                ),
                (
                    cadmpeg_ir::codec_name!("f3d:mesh_preserve_boundaries"),
                    flag(u8::from(preserve_boundaries)),
                ),
            ] {
                native_options.insert(key, option);
            }
            if target > BY_EDGE_LENGTH {
                source.unstated("the remesh target");
            }
            // The scope stores the owner of the target that it selects.
            let options = if target == BY_EDGE_LENGTH {
                &mut source_settings
            } else {
                &mut native_options
            };
            let key = cadmpeg_ir::codec_name!("f3d:mesh_density");
            if !keep(source, density_owner, &REAL, key, options)
                && (target == BY_DENSITY || density_owner.is_some())
            {
                source.unstated("the density");
            }
            let edge_length = edge_length_owner
                .and_then(|record| source.owner(record, &LENGTH))
                .filter(|held| target == BY_EDGE_LENGTH && holds_positive_length(held));
            if edge_length.is_none() {
                let options = if target == BY_DENSITY {
                    &mut source_settings
                } else {
                    &mut native_options
                };
                let key = cadmpeg_ir::codec_name!("f3d:mesh_edge_length");
                let kept = keep(source, edge_length_owner, &LENGTH, key, options);
                if target == BY_EDGE_LENGTH || edge_length_owner.is_some() && !kept {
                    source.unstated("the edge length");
                }
            }
            let shape = shape_preservation_owner
                .and_then(|record| source.owner(record, &REAL))
                .filter(|held| holds_fraction(held));
            if shape.is_none() && shape_preservation_owner.is_some() {
                source.unstated("the shape preservation");
                keep(
                    source,
                    shape_preservation_owner,
                    &REAL,
                    cadmpeg_ir::codec_name!("f3d:shape_preservation"),
                    &mut native_options,
                );
            }
            MeshKind::Remesh {
                edge_length: edge_length.map(parameter),
                shape: shape.map(parameter),
            }
        }
        DesignMeshSettings::Shell { thickness_owner } => {
            let key = cadmpeg_ir::codec_name!("f3d:mesh_shell_thickness");
            if !keep(source, thickness_owner, &LENGTH, key, &mut native_options) {
                source.unstated("the thickness");
            }
            MeshKind::Native(cadmpeg_core::nonblank_literal!("f3d:MeshShell"))
        }
        DesignMeshSettings::Separate {
            multiple_bodies,
            keep_body,
            separation,
        } => {
            for (key, option) in [
                (
                    cadmpeg_ir::codec_name!("f3d:mesh_separate_type"),
                    selector(separation),
                ),
                (
                    cadmpeg_ir::codec_name!("f3d:mesh_separate_multiple_bodies"),
                    flag(multiple_bodies),
                ),
                (
                    cadmpeg_ir::codec_name!("f3d:mesh_separate_keep_body"),
                    flag(keep_body),
                ),
            ] {
                native_options.insert(key, option);
            }
            MeshKind::Native(cadmpeg_core::nonblank_literal!("f3d:MeshSeparate"))
        }
        DesignMeshSettings::Convert { method } => MeshKind::Convert {
            method: Some(if method == FACETED {
                MeshConversion::Faceted
            } else {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:mesh_convert_method"),
                    selector(method),
                );
                MeshConversion::Native(cadmpeg_core::nonblank_literal!("f3d:mesh_convert_method"))
            }),
        },
        DesignMeshSettings::Reduce {
            tolerance_owner,
            distribution,
            proportion_owner,
            target,
            face_count_owner,
        } => {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:mesh_distribution"),
                selector(distribution),
            );
            let tolerance = owned(source, tolerance_owner, "Tolerance", &LENGTH);
            let proportion = owned(source, proportion_owner, "Proportion", &REAL);
            let face_count = owned(source, face_count_owner, "Face Count", &ValueKind::Integer);
            let read = match target {
                0 => tolerance.map(|held| ReduceTarget::Deviation(parameter(held))),
                1 => proportion
                    .and_then(percentage)
                    .map(|share| ReduceTarget::Proportion(Dimension::Literal(share))),
                2 => face_count.map(|held| ReduceTarget::FaceCount(parameter(held))),
                _ => {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("f3d:mesh_reduce_target"),
                        selector(target),
                    );
                    None
                }
            };
            if read.is_none() {
                source.unstated("the reduction target");
            }
            for (selected, record, held, operand) in [
                (0, tolerance_owner, tolerance, "the tolerance"),
                (1, proportion_owner, proportion, "the proportion"),
                (2, face_count_owner, face_count, "the face count"),
            ] {
                if target != selected && record.is_some() && held.is_none() {
                    source.unstated(operand);
                }
            }
            // The scope keeps the values of the two targets that it does not
            // select.
            if let Some(held) = tolerance.filter(|_| target != 0) {
                source_settings.insert(
                    cadmpeg_ir::codec_name!("f3d:tolerance"),
                    NativeOption::Length(parameter(held)),
                );
            }
            // The parameter is a percentage, so the fraction of the target does
            // not bind it.
            if let Some(held) = proportion {
                let options = if target == 1 {
                    &mut native_options
                } else {
                    &mut source_settings
                };
                options.insert(
                    cadmpeg_ir::codec_name!("f3d:mesh_reduce_percentage"),
                    NativeOption::Real(parameter(held)),
                );
            }
            if let Some(held) = face_count.filter(|_| target != 2) {
                source_settings.insert(
                    cadmpeg_ir::codec_name!("f3d:face_count"),
                    NativeOption::Integer(parameter(held)),
                );
            }
            MeshKind::Reduce { target: read }
        }
        DesignMeshSettings::Smooth { smoothness_owner } => {
            let held = owned(source, smoothness_owner, "Smoothness", &REAL);
            let smoothness = held.filter(|held| holds_fraction(held));
            if smoothness.is_none() {
                source.unstated("the smoothness");
                if let Some(held) = held {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("f3d:smoothness"),
                        NativeOption::Real(parameter(held)),
                    );
                }
            }
            MeshKind::Smooth {
                smoothness: smoothness.map(parameter),
            }
        }
        DesignMeshSettings::ReverseNormals => MeshKind::ReverseNormals,
        DesignMeshSettings::Remove => MeshKind::Remove,
    };
    Some(FeatureOperation::Mesh(Box::new(MeshFeature {
        source: bodies,
        kind,
        native_options,
        source_settings,
    })))
}

/// The generation of the face groups of a mesh body, with its stored bounds and
/// method. `None` where the scope names no mesh operation group, or where a
/// source member selects its body in another form than a whole body.
pub(super) fn face_groups(
    stored: &DesignMeshFaceGroups,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let groups = source.scope.mesh_sources.as_slice();
    if groups.is_empty() || !takes_whole_bodies(source, groups) {
        return None;
    }
    let bodies = bodies(source, groups, "the source mesh bodies");
    let mut native_options = NativeOptions::new();
    match &stored.method_code {
        Some(method) => {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:mesh_face_group_method"),
                selector(method.value),
            );
        }
        None => source.unstated("the method"),
    }
    if stored.related_mesh.is_none() {
        source.unstated("the mesh that the operation makes");
    }
    if stored.group_count.as_ref().map(|count| count.value) != Some(0) {
        source.unstated("the face groups that the scope lists");
    }
    let bounds = source.own_parameters().collect::<Vec<_>>();
    let mut holds_bounds = stored.bound_owners.iter().all(|owner| {
        owner.is_some_and(|record| bounds.iter().any(|held| source.is_owned_by(held, record)))
    });
    for held in bounds {
        let key = [
            (
                "Angle Threshold",
                cadmpeg_ir::codec_name!("f3d:mesh_face_group_angle"),
            ),
            (
                "Boundary Tolerance",
                cadmpeg_ir::codec_name!("f3d:mesh_face_group_boundary_tolerance"),
            ),
            (
                "Minimum Face Group Size",
                cadmpeg_ir::codec_name!("f3d:mesh_face_group_minimum_size"),
            ),
        ]
        .into_iter()
        .find_map(|(role, key)| pattern::has_role(held, role).then_some(key));
        holds_bounds &= hold(held, key, &mut native_options);
    }
    if !holds_bounds {
        source.unstated("a bound of the face groups");
    }
    Some(FeatureOperation::Mesh(Box::new(MeshFeature {
        source: bodies,
        kind: MeshKind::Native(cadmpeg_core::nonblank_literal!("f3d:GenerateFaceGroups")),
        native_options,
        source_settings: NativeOptions::new(),
    })))
}

const IDENTITY: [f64; 16] = [
    1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
];
/// The repair method that rebuilds the mesh.
const REBUILD: u32 = 3;
/// The remesh targets.
const BY_DENSITY: u32 = 0;
const BY_EDGE_LENGTH: u32 = 1;
/// The conversion method that makes a planar face of each facet.
const FACETED: u32 = 3;
/// The selection words of a source member that takes its whole body.
const WHOLE_BODY: [u32; 2] = [1, 2];
const PERCENT: f64 = 100.0;
const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);
const REAL: ValueKind = ValueKind::Quantity(Quantity::REAL);

/// Whether each read member of `groups` selects a whole mesh body. Another form
/// is reported.
fn takes_whole_bodies(source: &mut Source<'_>, groups: &[DesignMeshSource]) -> bool {
    let whole = groups
        .iter()
        .flat_map(|group| group.bodies.iter().zip(&group.selections))
        .all(|(body, selection)| *body == 0 || *selection == Some(WHOLE_BODY));
    if !whole {
        source.unstated("the part of a mesh body that a source member selects");
    }
    whole
}

/// The mesh bodies of `groups`. A pick names a body by its record index,
/// because no pick target names a mesh body (cadir-v11.md §6.6).
fn bodies<O: MemberOrder>(
    source: &mut Source<'_>,
    groups: &[DesignMeshSource],
    operand: &'static str,
) -> Selection<O> {
    let picks = groups
        .iter()
        .flat_map(|group| &group.bodies)
        .filter(|body| **body != 0)
        .map(|body| read::named(PickTarget::Native { within: None }, *body))
        .collect::<Vec<_>>();
    if !picks.is_empty() {
        if groups.iter().any(|group| !group.complete) {
            source.unstated(format!("every one of {operand}"));
        }
        source.assume(
            F3dLossCode::MeshSourceWholeBodyAssumed,
            format_args!("each member of {operand} reads as its whole mesh body"),
        );
    }
    source.selection(picks, operand)
}

/// Report that the operation keeps the selector `value` of `setting` as a native
/// option.
fn native_setting(source: &mut Source<'_>, setting: &str, value: u32) {
    source.assume(
        F3dLossCode::FeatureDesignOperandNative,
        format_args!(
            "{setting} has the stored selector {value}, which has no neutral value; the operation keeps it as a native option"
        ),
    );
}

/// Keep the parameter of owner record `record` in `options`: under `key` where
/// it has `kind`, else under its own name. Returns whether `key` holds it.
fn keep(
    source: &Source<'_>,
    record: Option<u32>,
    kind: &ValueKind,
    key: CodecName,
    options: &mut NativeOptions,
) -> bool {
    let Some(record) = record else {
        return false;
    };
    if let Some(held) = source.owner(record, kind) {
        return hold(held, Some(key), options);
    }
    if let Some(held) = source
        .own_parameters()
        .find(|parameter| source.is_owned_by(parameter, record))
    {
        hold(held, None, options);
    }
    false
}

/// State `held` in `options` under `key`, or without one under its own name.
fn hold(held: &DesignParameter, key: Option<CodecName>, options: &mut NativeOptions) -> bool {
    let key = key.or_else(|| {
        let name = held.name.as_ref()?;
        CodecName::new(&cadmpeg_ir::codec_id!("f3d"), name.as_str())
    });
    let (Some(key), Some(option)) = (key, NativeOption::of_parameter(held)) else {
        return false;
    };
    options.insert(key, option);
    true
}

/// The parameter of owner record `record`, where it has `role` and `kind`.
fn owned<'a>(
    source: &Source<'a>,
    record: Option<u32>,
    role: &str,
    kind: &ValueKind,
) -> Option<&'a DesignParameter> {
    source
        .owner(record?, kind)
        .filter(|parameter| pattern::has_role(parameter, role))
}

/// The fraction that the percentage `parameter` states.
fn percentage(parameter: &DesignParameter) -> Option<Fraction> {
    match &parameter.value {
        Some(ParameterValue::Number(value)) => Fraction::new(value.get() / PERCENT),
        _ => None,
    }
}

/// Whether the evaluated value of `parameter` is a fraction from 0 to 1.
fn holds_fraction(parameter: &DesignParameter) -> bool {
    matches!(&parameter.value, Some(ParameterValue::Number(value)) if Fraction::new(value.get()).is_some())
}

/// Whether the evaluated value of `parameter` is a length above zero.
fn holds_positive_length(parameter: &DesignParameter) -> bool {
    matches!(&parameter.value, Some(ParameterValue::Number(value)) if PositiveLength::new(value.get()).is_some())
}

fn parameter<T>(parameter: &DesignParameter) -> Dimension<T> {
    Dimension::Parameter(parameter.id.clone())
}

fn selector(value: u32) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(i64::from(value)))
}

/// A flag byte, as a number where it is neither `0` nor `1`.
fn flag(value: u8) -> NativeOption {
    match value {
        0 | 1 => NativeOption::Bool(Dimension::Literal(value == 1)),
        _ => selector(u32::from(value)),
    }
}

#[cfg(test)]
mod tests;
