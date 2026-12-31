// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh};

#[test]
fn tessellation_body_is_checked_in_its_named_state() {
    use cadmpeg_ir::design::evaluation::{
        Evaluation, EvaluationStatus, StateBase, StateContent, StateDelta,
    };
    use cadmpeg_ir::design::refs::{Evaluated, StateRef};
    use cadmpeg_ir::index::ModelIndex;

    let mut ir = unit_cube().unwrap();
    let geometry = ir.geometry.clone();
    let body = geometry.bodies[0].id.clone();
    let face = geometry.faces[0].id.clone();
    let of = Evaluated::Tool("test:state:feature#1".try_into().unwrap());
    ir.design.evaluations.push(Evaluation {
        content: Some(StateContent {
            base: StateBase::Empty,
            delta: StateDelta {
                records: geometry.clone(),
                ..StateDelta::default()
            },
        }),
        ..Evaluation::new(
            "test:state:evaluation#1".try_into().unwrap(),
            "test:state:product#1".try_into().unwrap(),
            of.clone(),
            EvaluationStatus::Current,
        )
    });
    let mut mesh = Tessellation::new(
        "test:state:tessellation#1".try_into().unwrap(),
        TessellationMesh::List {
            vertices: Vec::new(),
            triangles: Vec::new(),
        },
        Vec::new(),
    )
    .unwrap()
    .with_of(Meshed::Body {
        body,
        faces: vec![face],
    });
    mesh.state = Some(StateRef::new(of));
    ir.model.tessellations.push(mesh);
    ir.geometry = cadmpeg_ir::brep::Topology::default();
    let mut findings = Vec::new();
    super::check_tessellations(&ModelIndex::new_model_only(&ir), &mut findings);
    assert!(findings.is_empty(), "{findings:?}");

    let state = &mut ir.design.evaluations[0]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records;
    let mut other = state.bodies[0].clone();
    other.id = "test:state:body#other".try_into().unwrap();
    state.regions[0].body = other.id.clone();
    state.bodies.push(other);
    findings.clear();
    super::check_tessellations(&ModelIndex::new_model_only(&ir), &mut findings);
    assert!(findings
        .iter()
        .any(|finding| finding.message == "covers a face outside the tessellation body"));

    ir.geometry = geometry;
    ir.design.evaluations[0]
        .content
        .as_mut()
        .unwrap()
        .delta
        .records = cadmpeg_ir::brep::Topology::default();
    findings.clear();
    super::check_tessellations(&ModelIndex::new_model_only(&ir), &mut findings);
    assert!(findings
        .iter()
        .any(|finding| finding.message == "references a missing tessellation body"));
}

#[test]
fn tessellation_triangle_groups_and_texture_assignments_validate() {
    use cadmpeg_ir::assets::{Asset, AssetContent, AssetId};
    use cadmpeg_ir::math::Point3;
    use cadmpeg_ir::report::check::Check;
    use cadmpeg_ir::report::Severity;
    use cadmpeg_ir::tessellation::{
        Tessellation, TessellationTextureAssignment, TessellationTriangleGroup,
    };

    let texture = AssetId::mint("synthetic:test:asset#mesh-texture").expect("identity grammar");
    let valid = Tessellation::new(
        cadmpeg_ir::ids::TessellationId::mint("synthetic:test:tessellation#valid-groups")
            .expect("valid identity"),
        TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2], [1, 3, 2]],
        },
        Vec::new(),
    )
    .expect("valid tessellation")
    .with_triangle_groups(vec![
        TessellationTriangleGroup::new(Some("group-a".into()), vec![0]),
        TessellationTriangleGroup::new(Some("group-b".into()), vec![1]),
    ])
    .expect("valid triangle group partition")
    .with_texture_assignments(vec![
        TessellationTextureAssignment {
            source_id: Some("texture-resource-a".into()),
            triangles: vec![0],
            ..TessellationTextureAssignment::new(texture.clone())
        },
        TessellationTextureAssignment {
            source_id: Some("texture-resource-b".into()),
            triangles: vec![1],
            ..TessellationTextureAssignment::new(texture.clone())
        },
    ])
    .expect("valid texture assignments");
    let mut invalid_texture = valid
        .clone()
        .with_texture_assignments(vec![TessellationTextureAssignment {
            source_id: Some("texture-resource-a".into()),
            triangles: vec![0],
            ..TessellationTextureAssignment::new(
                AssetId::mint("synthetic:test:asset#missing").expect("identity grammar"),
            )
        }])
        .expect("valid local texture assignment");
    invalid_texture.id = "synthetic:test:tessellation#missing-texture"
        .try_into()
        .unwrap();

    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.model.assets.push(
        Asset::try_new(
            texture,
            None,
            None,
            AssetContent::Embedded {
                data: cadmpeg_ir::assets::AssetData::new(vec![0]).expect("nonempty asset data"),
            },
            None,
        )
        .expect("valid asset"),
    );
    ir.model.tessellations.extend([valid, invalid_texture]);
    ir.finalize();
    let report = validate_neutral(&ir).expect("validate the neutral model");
    let errors_for = |entity: &str| {
        report
            .findings
            .iter()
            .filter(|finding| {
                finding.check == Check::Tessellation
                    && finding.severity == Severity::Error
                    && finding.entity.as_deref() == Some(entity)
            })
            .count()
    };
    assert_eq!(errors_for("synthetic:test:tessellation#valid-groups"), 0);
    assert_eq!(errors_for("synthetic:test:tessellation#missing-texture"), 0);
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|finding| {
                finding.entity.as_deref() == Some("synthetic:test:tessellation#missing-texture")
                    && finding.rule.as_str() == "referential_integrity.unresolved-typed-reference"
            })
            .count(),
        1
    );
}

#[test]
fn finite_nonzero_signed_sphere_radius_is_valid_without_a_size_floor() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.geometry.surfaces[0].geometry = SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
        cadmpeg_ir::geometry::analytic::SphereSurface::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            -1e-200,
        )
        .unwrap(),
    ));
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(report.is_ok(), "findings: {:?}", report.findings);
}

fn face_grouped(
    ir: &cadmpeg_ir::document::CadIr,
    face: cadmpeg_ir::ids::FaceId,
    body: bool,
) -> Tessellation {
    use cadmpeg_ir::tessellation::TessellationTriangleGroup;
    let mesh = Tessellation::new(
        cadmpeg_ir::ids::TessellationId::mint("synthetic:test:tessellation#face-groups")
            .expect("valid identity"),
        TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
                Point3::new(1.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2], [1, 3, 2]],
        },
        Vec::new(),
    )
    .expect("valid tessellation")
    .with_triangle_groups(vec![
        TessellationTriangleGroup::new(None, vec![0]).with_face(face),
        TessellationTriangleGroup::new(None, vec![1]),
    ])
    .expect("valid triangle group partition");
    if body {
        mesh.with_of(Meshed::Body {
            body: ir.geometry.bodies[0].id.clone(),
            faces: Vec::new(),
        })
    } else {
        mesh
    }
}

fn listing(mesh: Tessellation, faces: Vec<cadmpeg_ir::ids::FaceId>) -> Tessellation {
    let Meshed::Body { body, .. } = mesh.of.clone() else {
        panic!("a face-grouped mesh displays a body");
    };
    mesh.with_of(Meshed::Body { body, faces })
}

fn tessellation_errors(ir: &mut cadmpeg_ir::document::CadIr) -> Vec<String> {
    use cadmpeg_ir::report::check::Check;
    use cadmpeg_ir::report::Severity;
    ir.finalize();
    validate_neutral(ir)
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::Tessellation && finding.severity == Severity::Error
        })
        .map(|finding| finding.message)
        .collect()
}

#[track_caller]
fn assert_tessellation_error(ir: &mut cadmpeg_ir::document::CadIr, rule: &str, fragment: &str) {
    use cadmpeg_ir::report::check::Check;
    use cadmpeg_ir::report::Severity;
    ir.finalize();
    let errors: Vec<_> = validate_neutral(ir)
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| {
            finding.check == Check::Tessellation && finding.severity == Severity::Error
        })
        .collect();
    assert!(
        errors
            .iter()
            .any(|finding| finding.rule.as_str() == rule && finding.message.contains(fragment)),
        "{errors:?}"
    );
}

#[test]
fn a_triangle_group_names_a_face_of_the_tessellation_body() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let face = ir.geometry.faces[0].id.clone();
    let mesh = listing(face_grouped(&ir, face.clone(), true), vec![face]);
    ir.model.tessellations.push(mesh);
    assert_eq!(tessellation_errors(&mut ir), Vec::<String>::new());
}

#[test]
fn a_triangle_group_face_needs_a_tessellation_body() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let face = ir.geometry.faces[0].id.clone();
    ir.model.tessellations.push(face_grouped(&ir, face, false));
    assert_tessellation_error(
        &mut ir,
        "geometry_payloads.tessellation-triangle-group-faces",
        "triangle group face and no tessellation body",
    );
}

#[test]
fn a_triangle_group_face_is_a_face_of_the_tessellation_body() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let face =
        cadmpeg_ir::ids::FaceId::mint("synthetic:test:face#elsewhere").expect("valid identity");
    ir.model.tessellations.push(face_grouped(&ir, face, true));
    assert_tessellation_error(
        &mut ir,
        "geometry_payloads.tessellation-triangle-group-faces",
        "triangle group face outside the tessellation body",
    );
}

#[test]
fn a_triangle_group_face_is_one_of_the_tessellation_faces() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let grouped = ir.geometry.faces[0].id.clone();
    let listed = ir.geometry.faces[1].id.clone();
    let mesh = listing(face_grouped(&ir, grouped, true), vec![listed]);
    ir.model.tessellations.push(mesh);
    assert_tessellation_error(
        &mut ir,
        "geometry_payloads.tessellation-triangle-group-faces",
        "triangle group face outside the tessellation faces",
    );
}

fn meshed(id: &str, of: Meshed) -> Tessellation {
    Tessellation::new(
        id.try_into().unwrap(),
        TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        },
        Vec::new(),
    )
    .unwrap()
    .with_of(of)
}

#[test]
fn a_definition_mesh_names_a_stored_definition() {
    use cadmpeg_ir::products::{ProductDefinition, Storage};
    use cadmpeg_ir::ExternalDocument;
    let part: cadmpeg_ir::ids::ProductDefinitionId = "test:model:product#part".try_into().unwrap();
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.model.tessellations.push(meshed(
        "test:model:tessellation#mesh",
        Meshed::definition(part.clone()),
    ));
    assert_eq!(
        tessellation_errors(&mut ir),
        ["references a missing tessellation product definition"]
    );

    ir.model.product_definitions.push(ProductDefinition::new(
        part.clone(),
        Storage::External(ExternalDocument::default()),
    ));
    assert_eq!(
        tessellation_errors(&mut ir),
        ["references an external tessellation product definition"]
    );

    ir.model.product_definitions[0].storage = Storage::Embedded;
    assert_eq!(tessellation_errors(&mut ir), Vec::<String>::new());
    ir.model.tessellations[0].of = Meshed::Display { definition: part };
    assert_eq!(tessellation_errors(&mut ir), Vec::<String>::new());
}

#[test]
fn a_pmi_mesh_names_an_annotation_and_an_unresolved_one_states_no_state() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.model.tessellations.push(meshed(
        "test:model:tessellation#pmi",
        Meshed::Presentation {
            presentation: "test:model:pmi#missing".try_into().unwrap(),
        },
    ));
    assert_eq!(
        tessellation_errors(&mut ir),
        ["references a missing presentation"]
    );

    ir.model.tessellations[0].of = Meshed::Unresolved;
    assert_eq!(tessellation_errors(&mut ir), Vec::<String>::new());
    ir.model.tessellations[0].state = Some(cadmpeg_ir::design::refs::StateRef::new(
        cadmpeg_ir::design::refs::Evaluated::Tool(
            cadmpeg_ir::design::ids::FeatureId::mint("test:design:feature#3").unwrap(),
        ),
    ));
    assert_eq!(
        tessellation_errors(&mut ir),
        ["states a state on an unresolved tessellation"]
    );
}
