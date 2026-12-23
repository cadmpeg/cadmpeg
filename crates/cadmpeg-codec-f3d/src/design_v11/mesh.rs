// SPDX-License-Identifier: Apache-2.0
//! Mesh operations in the v11 design layer (§6.6).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::surface::{MeshFeature, MeshKind, ReduceTarget};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterValue};
use cadmpeg_ir::design::selection::{PickTarget, SetSelection};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::scalar::Fraction;

use super::body::Source;
use super::{pattern, read};
use crate::loss::F3dLossCode;
use crate::records::feature::mesh_operation::{DesignMeshOperation, DesignMeshSettings};

/// A mesh operation on the mesh bodies of its source group. `None` where a
/// source member selects its body in another form than a whole body.
pub(super) fn mesh(
    stored: &DesignMeshOperation,
    source: &mut Source<'_>,
) -> Option<FeatureOperation> {
    let bodies = bodies(source)?;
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
    if stored.output_geometry.is_none() && !matches!(stored.settings, DesignMeshSettings::Remove) {
        source.unstated("the mesh that the operation makes");
    }
    let kind = match stored.settings {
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

/// The selection words of a source member that takes its whole body.
const WHOLE_BODY: [u32; 2] = [1, 2];
const PERCENT: f64 = 100.0;
const LENGTH: ValueKind = ValueKind::Quantity(Quantity::LENGTH);
const REAL: ValueKind = ValueKind::Quantity(Quantity::REAL);

/// The mesh bodies of the source group. A pick names a body by its record
/// index, because no pick target names a mesh body (cadir-v11.md §6.6).
fn bodies(source: &mut Source<'_>) -> Option<SetSelection> {
    let groups = &source.scope.mesh_sources;
    if groups
        .iter()
        .flat_map(|group| group.bodies.iter().zip(&group.selections))
        .any(|(body, selection)| *body != 0 && *selection != Some(WHOLE_BODY))
    {
        source.unstated("the part of a mesh body that a source member selects");
        return None;
    }
    let picks = groups
        .iter()
        .flat_map(|group| &group.bodies)
        .filter(|body| **body != 0)
        .map(|body| read::named(PickTarget::Native { within: None }, *body))
        .collect::<Vec<_>>();
    if !picks.is_empty() && groups.iter().any(|group| !group.complete) {
        source.unstated("every source mesh body");
    }
    if !picks.is_empty() {
        source.assume(
            F3dLossCode::MeshSourceWholeBodyAssumed,
            "each source member reads as its whole mesh body",
        );
    }
    Some(source.selection(picks, "the source mesh bodies"))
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

fn parameter<T>(parameter: &DesignParameter) -> Dimension<T> {
    Dimension::Parameter(parameter.id.clone())
}

fn selector(value: u32) -> NativeOption {
    NativeOption::Integer(Dimension::Literal(i64::from(value)))
}

#[cfg(test)]
mod tests;
