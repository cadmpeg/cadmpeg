// SPDX-License-Identifier: Apache-2.0
//! Focused validation checks for geometry payloads.

use crate::index::ModelIndex;
use crate::report::{
    check::{Check, Finding},
    Severity,
};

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
    let bodies = crate::index::identities::BorrowedIdentities::build(|add| {
        for body in &ir.geometry.bodies {
            add(body.id.as_str(), ());
        }
    });
    let faces = crate::index::identities::BorrowedIdentities::build(|add| {
        for face in &ir.geometry.faces {
            add(face.id.as_str(), ());
        }
    });
    let lists = index.child_lists();
    let mut face_bodies = std::collections::BTreeMap::new();
    for body in &ir.geometry.bodies {
        for face in lists
            .stated_body_regions(&body.id)
            .iter()
            .flat_map(|region| region.stated_shells())
            .flat_map(|shell| lists.stated_shell_faces(shell))
        {
            face_bodies.insert(face.id.as_str(), body.id.as_str());
        }
    }
    let assets = crate::index::identities::BorrowedIdentities::build(|add| {
        for asset in &ir.model.assets {
            add(asset.id.as_str(), ());
        }
    });
    let definitions: std::collections::BTreeMap<&str, &crate::products::ProductDefinition> = ir
        .model
        .product_definitions
        .iter()
        .map(|definition| (definition.id.as_str(), definition))
        .collect();
    let pmi: std::collections::BTreeMap<&str, &crate::pmi::PmiAnnotation> = ir
        .model
        .pmi
        .iter()
        .map(|annotation| (annotation.id.as_str(), annotation))
        .collect();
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
                .entry(crate::design::refs::StateRef {
                    configuration: evaluation.configuration.clone(),
                    of: evaluation.of.clone(),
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
            (crate::tessellation::Meshed::Body { .. }, Some(_), Some((states, evaluation))) => {
                meshed_state_error(mesh, states, evaluation)
            }
            (crate::tessellation::Meshed::Body { .. }, Some(_), None) => None,
            _ => meshed_error(mesh, &bodies, &faces, &face_bodies, &definitions, &pmi),
        };
        if let Some(message) = meshed {
            super::record_finding(
                findings,
                Check::Tessellation,
                Severity::Error,
                Some(mesh.id.as_str()),
                crate::rule!("geometry_payloads.tessellation-targets", "{message}"),
            );
        }
        let group = match (&mesh.state, state) {
            (Some(_), Some((states, evaluation))) => {
                triangle_group_state_error(mesh, states, evaluation)
            }
            (Some(_), None) => None,
            (None, _) => triangle_group_face_error(mesh, &face_bodies),
        };
        if let Some(message) = group {
            super::record_finding(
                findings,
                Check::Tessellation,
                Severity::Error,
                Some(mesh.id.as_str()),
                crate::rule!(
                    "geometry_payloads.tessellation-triangle-group-faces",
                    "{message}"
                ),
            );
        }
        for assignment in mesh.texture_assignments() {
            if !assets.contains(assignment.texture.as_str()) {
                super::record_finding(
                    findings,
                    Check::Tessellation,
                    Severity::Error,
                    Some(mesh.id.as_str()),
                    crate::rule!(
                        "geometry_payloads.references-missing-tessellation-texture-asset",
                        "references a missing tessellation texture asset"
                    ),
                );
                break;
            }
        }
    }
}

fn meshed_state_error(
    mesh: &crate::tessellation::Tessellation,
    states: &super::design::states::States<'_>,
    evaluation: &str,
) -> Option<&'static str> {
    let crate::tessellation::Meshed::Body { body, faces } = &mesh.of else {
        return None;
    };
    if states.holds_id(evaluation, "bodies", body.as_str()) == Some(false) {
        return Some("references a missing tessellation body");
    }
    if faces
        .iter()
        .any(|face| states.holds_id(evaluation, "faces", face.as_str()) == Some(false))
    {
        return Some("references a missing tessellation face");
    }
    faces
        .iter()
        .any(|face| {
            states.holds_id(evaluation, "faces", face.as_str()) == Some(true)
                && states.body_of_face(evaluation, face.as_str()) != Some(body.as_str())
        })
        .then_some("covers a face outside the tessellation body")
}

fn triangle_group_state_error(
    mesh: &crate::tessellation::Tessellation,
    states: &super::design::states::States<'_>,
    evaluation: &str,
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
        if states
            .holds_id(evaluation, "faces", face.as_str())
            .is_some_and(|held| {
                !held || states.body_of_face(evaluation, face.as_str()) != Some(body.as_str())
            })
        {
            return Some("has a triangle group face outside the tessellation body");
        }
        if !covered.is_empty() && !covered.contains(face) {
            return Some("has a triangle group face outside the tessellation faces");
        }
    }
    None
}

/// The first rule of part 10 that what a tessellation is breaks: a `Body`
/// mesh names a body and faces of it; a `Display` or `Definition` mesh names a
/// definition whose storage is not `External`; a `Presentation` mesh names a
/// presentation annotation; an `Unresolved` mesh states no `state`.
fn meshed_error(
    mesh: &crate::tessellation::Tessellation,
    bodies: &crate::index::identities::BorrowedIdentities<'_, ()>,
    faces: &crate::index::identities::BorrowedIdentities<'_, ()>,
    face_bodies: &std::collections::BTreeMap<&str, &str>,
    definitions: &std::collections::BTreeMap<&str, &crate::products::ProductDefinition>,
    pmi: &std::collections::BTreeMap<&str, &crate::pmi::PmiAnnotation>,
) -> Option<&'static str> {
    use crate::tessellation::Meshed;
    match &mesh.of {
        Meshed::Body {
            body,
            faces: covered,
        } => {
            if !bodies.contains(body.as_str()) {
                return Some("references a missing tessellation body");
            }
            if covered.iter().any(|face| !faces.contains(face.as_str())) {
                return Some("references a missing tessellation face");
            }
            covered
                .iter()
                .any(|face| face_bodies.get(face.as_str()) != Some(&body.as_str()))
                .then_some("covers a face outside the tessellation body")
        }
        Meshed::Display { definition } | Meshed::Definition { definition, .. } => {
            match definitions.get(definition.as_str()) {
                None => Some("references a missing tessellation product definition"),
                Some(found) if matches!(found.storage, crate::products::Storage::External(_)) => {
                    Some("references an external tessellation product definition")
                }
                Some(_) => None,
            }
        }
        Meshed::Presentation { presentation } => match pmi.get(presentation.as_str()) {
            None => Some("references a missing presentation"),
            Some(found)
                if !matches!(found.definition, crate::pmi::PmiDefinition::Presentation(_)) =>
            {
                Some("references a PMI annotation that is not a presentation")
            }
            Some(_) => None,
        },
        Meshed::Unresolved => mesh
            .state
            .is_some()
            .then_some("states a state on an unresolved tessellation"),
    }
}

/// The first rule that a triangle group's face breaks: a group names a face
/// of the tessellation's body, and one of its `faces` when it lists any.
fn triangle_group_face_error(
    mesh: &crate::tessellation::Tessellation,
    face_bodies: &std::collections::BTreeMap<&str, &str>,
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
        if face_bodies.get(face.as_str()) != Some(&body.as_str()) {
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
