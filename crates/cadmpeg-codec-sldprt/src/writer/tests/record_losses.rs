// SPDX-License-Identifier: Apache-2.0
//! Individual records in written arenas must appear, charge loss, or refuse.

use crate::{loss::SldprtLossCode, SldprtCodec};
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::{
    appearance::{Appearance, AppearanceBinding, AppearanceTarget},
    codec::write::{target::TargetRequest, EncodeInput, Encoder},
    design::refs::{Evaluated, Position, StateRef},
    geometry::{CurveGeometry, SolvedCurveGeometry},
    math::Point3,
    references::InstanceTarget,
    topology::Color,
    CadIr,
};
use cadmpeg_test_support::ids::mint;

fn cube() -> CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    ir.geometry.bodies[0].name = None;
    for face in &mut ir.geometry.faces {
        face.name = None;
    }
    for edge in &mut ir.geometry.edges {
        edge.set_param_range(None);
    }
    ir
}

fn appearance(schema: Option<&str>) -> Appearance {
    Appearance {
        id: "test:model:appearance#asset".try_into().unwrap(),
        name: Some("test".into()),
        asset_guid: None,
        visual_guid: None,
        physical_token: None,
        library_id: None,
        schema: schema.map(str::to_owned),
        category: None,
        base_color: Some(Color::new(0.2, 0.3, 0.4, 1.0).unwrap()),
        properties: std::collections::BTreeMap::default(),
        textures: Vec::new(),
    }
}

fn assert_loss(ir: &CadIr, code: SldprtLossCode, prefix: &str) {
    let plan = crate::test_support::plan_fixture_with_native_envelope(
        EncodeInput::new(ir, None),
        TargetRequest::Unnamed,
    )
    .unwrap();
    let loss = plan
        .report()
        .losses
        .iter()
        .find(|loss| loss.code == code.kind())
        .unwrap();
    assert!(loss.message.starts_with(prefix), "{}", loss.message);
}

#[test]
fn attributes_outside_sldprt_namespace_have_counted_export_loss() {
    let mut ir = cube();
    ir.model
        .attributes
        .push(cadmpeg_ir::attributes::SourceAttribute {
            id: "test:model:attribute#other".try_into().unwrap(),
            target: cadmpeg_ir::attributes::AttributeTarget::Document {}.into(),
            name: "other".into(),
            values: vec![Some(cadmpeg_ir::attributes::AttributeValue::String(
                "value".into(),
            ))],
        });
    assert_loss(
        &ir,
        SldprtLossCode::WriterAttributesOmitted,
        "1 attribute outside the sldprt namespace record(s)",
    );
}

#[test]
fn edge_and_vertex_appearance_bindings_have_counted_export_loss() {
    for target in [
        AppearanceTarget::Edge(cube().geometry.edges[0].id.clone()),
        AppearanceTarget::Vertex(cube().geometry.vertices[0].id.clone()),
    ] {
        let mut ir = cube();
        let appearance = appearance(Some("moVisualProperties_c"));
        ir.model.appearance_bindings.push(AppearanceBinding {
            id: "test:model:appearance-binding#other".try_into().unwrap(),
            target: target.into(),
            appearance: appearance.id.clone(),
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: std::collections::BTreeMap::default(),
            native_ref: None,
        });
        ir.model.appearances.push(appearance);
        assert_loss(
            &ir,
            SldprtLossCode::WriterAppearanceBindingsOmitted,
            "1 appearance binding to a target other than a face or body record(s)",
        );
    }
}

#[test]
fn appearance_bindings_in_a_stored_state_have_counted_export_loss() {
    let mut ir = cube();
    let appearance = appearance(None);
    let state = StateRef {
        configuration: Some("test:model:configuration#other".try_into().unwrap()),
        of: Evaluated::State(Position::Start(
            "test:model:container#timeline".try_into().unwrap(),
        )),
    };
    for (key, target) in [
        AppearanceTarget::Face(ir.geometry.faces[0].id.clone()),
        AppearanceTarget::Body(ir.geometry.bodies[0].id.clone()),
    ]
    .into_iter()
    .enumerate()
    {
        ir.model.appearance_bindings.push(AppearanceBinding {
            id: format!("test:model:appearance-binding#{key}")
                .try_into()
                .unwrap(),
            target: InstanceTarget {
                state: Some(state.clone()),
                ..InstanceTarget::new(target)
            },
            appearance: appearance.id.clone(),
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: std::collections::BTreeMap::default(),
            native_ref: None,
        });
    }
    ir.model.appearances.push(appearance);

    assert_loss(
        &ir,
        SldprtLossCode::WriterAppearanceBindingsOmitted,
        "1 face appearance binding(s)",
    );
    assert_loss(
        &ir,
        SldprtLossCode::WriterMaterialsOmitted,
        "1 appearance or body record(s) are bound to a body that shows another colour",
    );
}

#[test]
fn unbound_appearance_without_material_schema_has_counted_export_loss() {
    let mut ir = cube();
    ir.model.appearances.push(appearance(None));
    assert_loss(
        &ir,
        SldprtLossCode::WriterUnboundAppearancesOmitted,
        "1 unbound appearance outside moVisualProperties_c record(s)",
    );
    ir.model.appearances[0].schema = Some("moVisualProperties_c".into());
    let plan = crate::test_support::plan_fixture_with_native_envelope(
        EncodeInput::new(&ir, None),
        TargetRequest::Unnamed,
    )
    .unwrap();
    assert!(!plan
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == SldprtLossCode::WriterUnboundAppearancesOmitted.kind()));
}

#[test]
fn tessellation_body_faces_and_deflection_each_have_export_loss() {
    let mut ir = cube();
    let mut mesh = cadmpeg_ir::tessellation::Tessellation::new(
        "test:model:tessellation#mesh".try_into().unwrap(),
        cadmpeg_ir::tessellation::TessellationMesh::List {
            vertices: vec![
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
                Point3::new(0.0, 1.0, 0.0),
            ],
            triangles: vec![[0, 1, 2]],
        },
        Vec::new(),
    )
    .unwrap();
    mesh.of = cadmpeg_ir::tessellation::Meshed::Body {
        body: ir.geometry.bodies[0].id.clone(),
        faces: vec![ir.geometry.faces[0].id.clone()],
    };
    mesh.set_chordal_deflection(Some(0.001)).unwrap();
    ir.model.tessellations.push(mesh);
    let plan = crate::test_support::plan_fixture_with_native_envelope(
        EncodeInput::new(&ir, None),
        TargetRequest::Unnamed,
    )
    .unwrap();
    for field in ["body binding", "face binding", "chordal deflection"] {
        assert!(plan.report().losses.iter().any(|loss| loss.code
            == SldprtLossCode::WriterTessellationMetadataOmitted.kind()
            && loss
                .message
                .starts_with(&format!("1 tessellation {field} record(s)"))));
    }
}

#[test]
fn derived_degenerate_sphere_seam_curve_has_counted_export_loss() {
    let mut ir = cube();
    let mut curve = ir.geometry.curves[0].clone();
    curve.id = "sldprt:brep:curve#sphere-seam-face:synthetic"
        .try_into()
        .unwrap();
    curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
        cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(Point3::new(0.0, 0.0, 0.0))
            .unwrap(),
    ));
    curve.source_object = Some(cadmpeg_ir::SourceObjectAssociation {
        format: cadmpeg_ir::codec_id!("sldprt"),
        geometry_role: Some(cadmpeg_ir::SourceGeometryRole::Support),
        object_id: cadmpeg_core::nonblank_literal!("sphere-seam"),
        instance_path: Vec::new(),
    });
    ir.geometry.curves.push(curve);
    assert_loss(
        &ir,
        SldprtLossCode::WriterSphereSeamCurvesOmitted,
        "1 degenerate sphere-seam curve record(s)",
    );
}

#[test]
fn an_edge_on_an_opaque_curve_without_a_retained_partition_is_written_without_it() {
    let mut ir = cube();
    ir.geometry.curves[0].geometry =
        CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None });
    let curve = ir.geometry.curves[0].id.as_str().to_owned();
    let edge = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.curve().is_some_and(|id| id.as_str() == curve))
        .unwrap()
        .id
        .as_str()
        .to_owned();
    let plan = SldprtCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    let losses = &plan.report().losses;
    assert!(losses.iter().any(|loss| {
        loss.code.local_code() == "writer.edge-curves-omitted" && loss.message.contains(&edge)
    }));
    assert!(
        losses
            .iter()
            .all(|loss| loss.code.local_code() != "writer.bodies-omitted"),
        "{losses:#?}"
    );
}

#[test]
fn native_skeleton_losses_describe_written_native_records() {
    let bare = crate::writer::native_skeleton_losses(false, &[], false);
    assert_eq!(bare.len(), 2);
    let full = crate::writer::native_skeleton_losses(true, &["Disc".to_owned()], true);
    assert_eq!(full.len(), 4);
    assert_eq!(
        full[2].code,
        SldprtLossCode::WriterNativeSketchOriginRelationAdded.kind()
    );
    assert_eq!(
        full[3].code,
        SldprtLossCode::WriterNativeBodyIdentityOmitted.kind()
    );
    assert!(full[3].message.contains("FACE_ID_2001"));
    assert!(full[0].message.contains("each native sketch's 76-byte"));
    assert!(!bare[0].message.contains("each native sketch's 76-byte"));
}

/// A parameter of no feature is left out with a loss that names it, and the
/// part is written (§3.4, Content the target cannot hold).
#[test]
fn a_parameter_without_a_feature_is_dropped_with_a_loss() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    let mut ir = cadmpeg_test_support::design::cube();
    let _: cadmpeg_ir::design::dimension::Dimension<cadmpeg_ir::scalar::Length> =
        cadmpeg_test_support::design::push_length(&mut ir, "None", "Global", 1.0);
    ir.design.parameters[0].owner = None;
    let mut output = Vec::new();
    let report = SldprtCodec
        .plan(EncodeInput::new(&ir, None))
        .unwrap()
        .write_to(&mut output)
        .unwrap();

    assert!(
        report
            .losses
            .iter()
            .any(|loss| loss.message.contains(ir.design.parameters[0].id.as_str())),
        "{:#?}",
        report.losses
    );
    let decoded = SldprtCodec
        .decode(&mut std::io::Cursor::new(output), &DecodeOptions::default())
        .unwrap();
    assert!(decoded.ir().design.parameters.is_empty());
}

#[test]
fn pmi_mesh_is_not_written_to_display_lists() {
    let mut ir = cube();
    let pmi = mint::<cadmpeg_ir::ids::PmiId>("test:model:pmi#note");
    ir.model.pmi.push(cadmpeg_ir::PmiAnnotation::new(
        pmi.clone(),
        Vec::new(),
        cadmpeg_ir::PmiDefinition::Presentation(cadmpeg_ir::pmi::Presentation {
            form: None,
            text: None,
            placement: None,
            anchor: None,
            text_style: None,
            semantics: Vec::new(),
            curves: Vec::new(),
            assets: Vec::new(),
        }),
    ));
    let mesh = cadmpeg_ir::tessellation::Tessellation::new(
        "test:model:tessellation#note".try_into().unwrap(),
        cadmpeg_ir::tessellation::TessellationMesh::List {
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
    .with_of(cadmpeg_ir::tessellation::Meshed::Presentation { presentation: pmi });
    ir.model.tessellations.push(mesh);
    let plan = crate::test_support::plan_fixture_with_native_envelope(
        EncodeInput::new(&ir, None),
        TargetRequest::Unnamed,
    )
    .unwrap();
    assert!(plan.report().losses.iter().any(|loss| loss.code
        == SldprtLossCode::WriterPmiMeshOmitted.kind()
        && loss.message.contains("test:model:tessellation#note")));
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).unwrap();
    let decoded = SldprtCodec
        .decode(
            &mut std::io::Cursor::new(bytes),
            &cadmpeg_ir::codec::DecodeOptions::default(),
        )
        .unwrap();
    assert!(decoded.ir().model.tessellations.is_empty());
}
