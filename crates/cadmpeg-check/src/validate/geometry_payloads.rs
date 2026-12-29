// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for geometry payloads.

use cadmpeg_ir::index::{ModelIndex, StandardIndex};
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;

#[cfg(test)]
fn check_tessellations(index: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    check_tessellations_with(
        index,
        &super::design::states::States::new(index.ir()),
        findings,
    );
}

pub(super) fn check_tessellations_with(
    index: &ModelIndex<'_>,
    states: &super::design::states::States<'_>,
    findings: &mut Vec<Finding>,
) {
    let ir = index.ir();
    if ir.model.tessellations.is_empty() {
        return;
    }
    let face_bodies = ir.geometry.body_owners().of_faces(&ir.geometry.faces);
    let mut evaluations = std::collections::HashMap::new();
    if ir
        .model
        .tessellations
        .iter()
        .any(|mesh| mesh.state.is_some())
    {
        for evaluation in ir
            .design
            .evaluations
            .iter()
            .filter(|evaluation| evaluation.content.is_some())
        {
            evaluations
                .entry(cadmpeg_ir::design::refs::StateRef {
                    configuration: evaluation.configuration.clone(),
                    ..cadmpeg_ir::design::refs::StateRef::new(evaluation.of.clone())
                })
                .or_insert(evaluation.id.as_str());
        }
    }
    for mesh in &ir.model.tessellations {
        let state = mesh.state.as_ref().and_then(|state| {
            evaluations
                .get(state)
                .map(|evaluation| (states, *evaluation))
        });
        let meshed = match (&mesh.of, &mesh.state, state) {
            (
                cadmpeg_ir::tessellation::Meshed::Body { body, faces },
                Some(_),
                Some((states, evaluation)),
            ) => meshed_body_error(
                faces,
                states.holds_id(evaluation, "bodies", body.as_str()) != Some(false),
                |face| states.holds_id(evaluation, "faces", face.as_str()) != Some(false),
                |face| {
                    states.holds_id(evaluation, "faces", face.as_str()) == Some(true)
                        && states.body_of_face(evaluation, face.as_str()) != Some(body.as_str())
                },
            ),
            (cadmpeg_ir::tessellation::Meshed::Body { .. }, Some(_), None) => None,
            _ => meshed_error(mesh, index, &face_bodies),
        };
        if let Some(message) = meshed {
            super::record_finding(
                findings,
                Check::Tessellation,
                Severity::Error,
                Some(mesh.id.as_str()),
                cadmpeg_ir::rule!("geometry_payloads.tessellation-targets", "{message}"),
            );
        }
        let group = match (&mesh.state, state) {
            (Some(_), Some((states, evaluation))) => {
                triangle_group_face_error(mesh, |face, body| {
                    states
                        .holds_id(evaluation, "faces", face.as_str())
                        .is_some_and(|held| {
                            !held || states.body_of_face(evaluation, face.as_str()) != Some(body)
                        })
                })
            }
            (Some(_), None) => None,
            (None, _) => triangle_group_face_error(mesh, |face, body| {
                face_bodies.get(face).map(|id| id.as_str()) != Some(body)
            }),
        };
        if let Some(message) = group {
            super::record_finding(
                findings,
                Check::Tessellation,
                Severity::Error,
                Some(mesh.id.as_str()),
                cadmpeg_ir::rule!(
                    "geometry_payloads.tessellation-triangle-group-faces",
                    "{message}"
                ),
            );
        }
        for assignment in mesh.texture_assignments() {
            if index
                .assets(assignment.texture.as_str(), StandardIndex)
                .is_none()
            {
                super::record_finding(
                    findings,
                    Check::Tessellation,
                    Severity::Error,
                    Some(mesh.id.as_str()),
                    cadmpeg_ir::rule!(
                        "geometry_payloads.references-missing-tessellation-texture-asset",
                        "references a missing tessellation texture asset"
                    ),
                );
                break;
            }
        }
    }
}

fn meshed_body_error(
    faces: &[cadmpeg_ir::ids::FaceId],
    body_present: bool,
    face_present: impl Fn(&cadmpeg_ir::ids::FaceId) -> bool,
    face_outside: impl Fn(&cadmpeg_ir::ids::FaceId) -> bool,
) -> Option<&'static str> {
    if !body_present {
        return Some("references a missing tessellation body");
    }
    if faces.iter().any(|face| !face_present(face)) {
        return Some("references a missing tessellation face");
    }
    faces
        .iter()
        .any(face_outside)
        .then_some("covers a face outside the tessellation body")
}

fn meshed_error(
    mesh: &cadmpeg_ir::tessellation::Tessellation,
    index: &ModelIndex<'_>,
    face_bodies: &std::collections::HashMap<
        &cadmpeg_ir::ids::FaceId,
        &cadmpeg_ir::ids::BodyId,
        cadmpeg_ir::identity_hash::FastBuildHasher,
    >,
) -> Option<&'static str> {
    use cadmpeg_ir::tessellation::Meshed;
    match &mesh.of {
        Meshed::Body {
            body,
            faces: covered,
        } => meshed_body_error(
            covered,
            index.bodies(body.as_str(), StandardIndex).is_some(),
            |face| index.faces(face.as_str(), StandardIndex).is_some(),
            |face| face_bodies.get(face) != Some(&body),
        ),
        Meshed::Display { definition } | Meshed::Definition { definition, .. } => {
            match index.product_definitions(definition.as_str(), StandardIndex) {
                None => Some("references a missing tessellation product definition"),
                Some(found)
                    if matches!(found.storage, cadmpeg_ir::products::Storage::External(_)) =>
                {
                    Some("references an external tessellation product definition")
                }
                Some(_) => None,
            }
        }
        Meshed::Presentation { presentation } => {
            match index.pmi(presentation.as_str(), StandardIndex) {
                None => Some("references a missing presentation"),
                Some(found)
                    if !matches!(
                        found.definition,
                        cadmpeg_ir::pmi::PmiDefinition::Presentation(_)
                    ) =>
                {
                    Some("references a PMI annotation that is not a presentation")
                }
                Some(_) => None,
            }
        }
        Meshed::Unresolved => mesh
            .state
            .is_some()
            .then_some("states a state on an unresolved tessellation"),
    }
}

fn triangle_group_face_error(
    mesh: &cadmpeg_ir::tessellation::Tessellation,
    outside: impl Fn(&cadmpeg_ir::ids::FaceId, &str) -> bool,
) -> Option<&'static str> {
    let covered = mesh
        .of
        .faces()
        .iter()
        .collect::<std::collections::HashSet<_>>();
    for face in mesh
        .triangle_groups()
        .iter()
        .filter_map(|group| group.face.as_ref())
    {
        let Some(body) = mesh.of.body() else {
            return Some("has a triangle group face and no tessellation body");
        };
        if outside(face, body.as_str()) {
            return Some("has a triangle group face outside the tessellation body");
        }
        if !covered.is_empty() && !covered.contains(face) {
            return Some("has a triangle group face outside the tessellation faces");
        }
    }
    None
}

#[cfg(test)]
mod tests;
