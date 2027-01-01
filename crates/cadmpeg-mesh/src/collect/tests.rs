// SPDX-License-Identifier: Apache-2.0
//! What the collection of the shown meshes reports.

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::ExternalDocument;

use crate::test_support::{boxed, document, faceted, within, SIDES};
use crate::MeshLossCode;
use cadmpeg_ir::index::ModelIndex;
use cadmpeg_tessellate::{Options, Tessellator};
use cadmpeg_test_support::solids::solid_cylinder;

use super::{body_faces, exact, Faults};

fn write_reports(ir: &CadIr, code: MeshLossCode) -> bool {
    let written = within(|ctx| crate::collect::collect(ctx, ir)).expect("collect the shown meshes");
    let losses = &written.losses;
    losses.iter().any(|loss| loss.code == code.note("").code)
}

#[test]
fn a_face_without_a_surface_leaves_a_reported_hole() {
    let mut solid = faceted(&document(boxed(&SIDES)));
    assert!(!write_reports(&solid, MeshLossCode::WriterFaceUnmeshed));
    assert!(!write_reports(&solid, MeshLossCode::WriterMeshOpen));
    solid.model.tessellations.clear();
    solid.geometry.surfaces[0].geometry =
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None });
    assert!(write_reports(&solid, MeshLossCode::WriterFaceUnmeshed));
    assert!(write_reports(&solid, MeshLossCode::WriterMeshOpen));
}

#[test]
fn an_assembly_that_contains_itself_is_written_without_placements() {
    let definition = |name: &str| {
        ProductDefinitionId::mint(format!("test:model:product-definition#{name}"))
            .expect("a definition id")
    };
    let occurrence = |name: &str| {
        OccurrenceId::mint(format!("test:model:occurrence#{name}")).expect("an occurrence id")
    };
    let mut ir = faceted(&document(boxed(&SIDES)));
    let mut root = ProductDefinition::root(definition("root"), ExternalDocument::default());
    root.occurrences = vec![occurrence("part")];
    let mut part = ProductDefinition::new(definition("part"), Storage::Embedded);
    part.occurrences = vec![occurrence("itself")];
    ir.model.product_definitions = vec![root, part];
    ir.model.occurrences = vec![
        Occurrence::new(occurrence("part"), definition("part"), None),
        Occurrence::new(occurrence("itself"), definition("part"), None),
    ];
    assert!(write_reports(&ir, MeshLossCode::WriterPlacementUnresolved));
}

#[test]
fn a_face_that_needs_more_vertices_is_coarse() {
    let ir = solid_cylinder();
    let coarse = |max_vertices| {
        within(|ctx| {
            let index = ModelIndex::new_model_only(&ir);
            let mut tessellator =
                Tessellator::new(&ir, Options::default()).within(EvaluationAdmission::Write(ctx));
            let body = &ir.geometry.bodies[0];
            let mut faults = Faults::default();
            let options = Options {
                chord: 1.0e-3,
                max_vertices,
                ..Options::default()
            };
            exact(
                options,
                &mut tessellator,
                body,
                &body_faces(&index, body),
                &mut faults,
            )
            .expect("mesh the cylinder");
            let code = MeshLossCode::WriterFaceCoarse.note("").code;
            faults.losses().iter().any(|loss| loss.code == code)
        })
    };
    assert!(!coarse(200_000));
    assert!(coarse(16));
}

#[test]
fn a_component_without_a_placement_is_written_at_the_origin_of_its_owner() {
    let definition = |name: &str| {
        ProductDefinitionId::mint(format!("test:model:product-definition#{name}"))
            .expect("a definition id")
    };
    let occurrence = OccurrenceId::mint("test:model:occurrence#part").expect("an occurrence id");
    let mut ir = faceted(&document(boxed(&SIDES)));
    let mut root = ProductDefinition::root(definition("root"), ExternalDocument::default());
    root.occurrences = vec![occurrence.clone()];
    let mut part = ProductDefinition::new(definition("part"), Storage::Embedded);
    part.bodies = (ir.geometry.bodies.iter())
        .map(|body| body.id.clone())
        .collect();
    ir.model.product_definitions = vec![root, part];
    let mut placed = Occurrence::new(occurrence, definition("part"), None);
    placed.transform = None;
    ir.model.occurrences = vec![placed];
    assert!(write_reports(&ir, MeshLossCode::WriterPlacementAssumed));
    assert!(!write_reports(&ir, MeshLossCode::WriterPlacementUnresolved));
    ir.model.occurrences[0].transform = Some(Transform::identity());
    assert!(!write_reports(&ir, MeshLossCode::WriterPlacementAssumed));
}
