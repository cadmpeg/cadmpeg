// SPDX-License-Identifier: Apache-2.0
//! AP242 indexed tessellation tests.

#![allow(clippy::default_trait_access)]

use std::fmt::Write as _;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::StepLossCode;
use crate::parse::parse_inner;
use crate::test_support::assert_retains_source;
use crate::test_support::exchange::decode_source;
use crate::test_support::exchange::{decode_inline, decode_inline_result};
use crate::test_support::has_loss;
use crate::test_support::retains_record_number;
use crate::test_support::with_service_context;
use crate::test_support::{assert_valid, reports_loss, retains_record};

mod normals;
mod shared_walks;

const EPS_SAME_POINT: f64 = 1.0e-12;

fn assert_point3_close(actual: Point3, expected: Point3) {
    assert!((actual.x - expected.x).abs() < EPS_SAME_POINT);
    assert!((actual.y - expected.y).abs() < EPS_SAME_POINT);
    assert!((actual.z - expected.z).abs() < EPS_SAME_POINT);
}

fn assert_vector3_close(actual: Vector3, expected: Vector3) {
    assert!((actual.x - expected.x).abs() < EPS_SAME_POINT);
    assert!((actual.y - expected.y).abs() < EPS_SAME_POINT);
    assert!((actual.z - expected.z).abs() < EPS_SAME_POINT);
}

fn decode_tessellation_under_policy(
    records: &str,
    policy: DecodePolicy,
) -> Result<CadIr, CodecError> {
    decode_tessellation_stage(records, policy).map(|(ir, _)| ir)
}

fn decode_tessellation_stage(
    records: &str,
    policy: DecodePolicy,
) -> Result<(CadIr, Vec<LossNote>), CodecError> {
    let source = format!(
        "ISO-10303-21;HEADER;FILE_DESCRIPTION(('test'),'2;1');FILE_NAME('test','2026-07-14T00:00:00',('cadmpeg'),('cadmpeg'),'cadmpeg-step','','');FILE_SCHEMA(('AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF'));ENDSEC;DATA;{records}ENDSEC;END-ISO-10303-21;"
    );
    let (exchange, _) =
        with_service_context(source.as_bytes(), parse_inner).expect("test exchange parses");
    let mut ir = CadIr::empty();
    let topology_arena = DecodeArena::new();
    let (topology_ctx, _) = DecodeContext::from_root_bytes(
        source.as_bytes(),
        &topology_arena,
        &DecodePolicy::service(),
    )?;
    let geometry = super::super::geometry::decode(&exchange, &mut ir, &topology_ctx)
        .expect("decode the geometry")
        .0
        .value;
    let index = super::super::index::CarrierIndex::from_ir(&ir);
    let topology = super::super::topology::decode(&exchange, &mut ir, &index, &topology_ctx)
        .expect("test topology decodes")
        .value;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(source.as_bytes(), &arena, &policy)?;
    let outcome = super::decode(
        &exchange,
        &geometry,
        &topology,
        &std::collections::BTreeMap::new(),
        &mut ir,
        &ctx,
    )?;
    Ok((ir, outcome.losses))
}

/// Fail unless the decode of `records` is refused as malformed input, with a
/// message that contains `fragment`.
#[track_caller]
fn assert_refused_as_malformed(records: &str, fragment: &str) {
    let error = decode_inline_result(records).expect_err(fragment);
    assert!(
        matches!(&error, cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(message))
            if message.contains(fragment)),
        "expected {fragment:?}, got {error:?}"
    );
}

#[test]
fn tessellation_invalid_normal_rows_are_reported_and_omitted() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21").replace(
        "((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.))",
        "((0.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.))",
    );
    let decoded = decode_source(source);
    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("invalid-normal tessellation");
    assert!(mesh.vertex_normals().is_empty());
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["COMPLEX_TRIANGULATED_FACE #7 has invalid normal rows; normals omitted"]
    ));
}

#[test]
fn tessellation_empty_normal_rows_mean_unshaded_without_a_warning() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21").replace(
        "#4=TRIANGULATED_FACE('triangle',#3,3,((0.,0.,1.)),$,(),((1,2,3)));",
        "#4=TRIANGULATED_FACE('triangle',#3,3,(),$,(),((1,2,3)));",
    );
    let decoded = decode_source(source);
    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#4")
        .expect("empty-normal tessellation");
    assert!(mesh.vertex_normals().is_empty());
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["TRIANGULATED_FACE #4 has invalid normal rows"]
    ));
}

#[test]
pub(crate) fn decode_transfers_ap242_one_based_tessellation_indices() {
    let bytes = include_bytes!("../../../tests/fixtures/ap242_tessellation.p21");
    let result = decode_source(bytes);

    assert_eq!(result.ir().model.tessellations.len(), 2);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    let mesh = &result.ir().model.tessellations[0];
    assert_eq!(mesh.vertices().len(), 3);
    assert!((mesh.vertices()[1].x - 10.0).abs() < EPS_SAME_POINT);
    assert_eq!(mesh.triangles(), [[0, 1, 2]]);
    assert_eq!(mesh.vertex_normals().len(), 3);
    assert_eq!(
        mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
        Some("step:data:body#38")
    );
    let complex = result
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str().ends_with("#7"))
        .unwrap();
    assert_eq!(complex.triangles(), [[0, 1, 2], [2, 1, 3], [0, 1, 3]]);
    assert_point3_close(complex.vertices()[0].get(), Point3::new(10.0, 10.0, 0.0));
    assert_eq!(complex.vertex_normals().len(), 4);
    assert!((complex.vertex_normals()[0].x - 1.0).abs() < EPS_SAME_POINT);
    assert!(result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Tessellation(_)
        )));
    assert_valid(result.ir());
}

#[test]
fn complex_tessellated_face_retains_its_surface_carrier() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "#7=COMPLEX_TRIANGULATED_FACE('strip and fan',#6,4,((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.)),$,(4,3,2,1),((1,2,3,4)),((1,2,4)));",
        "#7=COMPLEX_TRIANGULATED_FACE('strip and fan',#6,4,((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.)),#90,(4,3,2,1),((1,2,3,4)),((1,2,4)));",
    )
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#90=PLANE('',#34);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);

    let surface = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "step:data:surface#90")
        .expect("tessellated face surface");
    assert_eq!(
        surface
            .source_object
            .as_ref()
            .map(|source| source.object_id.as_str()),
        Some("#7")
    );
    assert_valid(decoded.ir());
}

#[test]
fn complex_tessellation_partials_transfer_coordinates_and_indices() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "#3=COORDINATES_LIST('triangle coordinates',3,((0.,0.,0.),(10.,0.,0.),(0.,10.,0.)));",
        "#3=(COORDINATES_LIST(3,((0.,0.,0.),(10.,0.,0.),(0.,10.,0.))) GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('triangle coordinates') TESSELLATED_ITEM());",
    )
    .replace(
        "#4=TRIANGULATED_FACE('triangle',#3,3,((0.,0.,1.)),$,(),((1,2,3)));",
        "#4=(GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('triangle') TESSELLATED_FACE(#3,3,((0.,0.,1.)),$) TESSELLATED_ITEM() TESSELLATED_STRUCTURED_ITEM() TRIANGULATED_FACE((),((1,2,3))));",
    );
    let decoded = decode_source(source);

    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str().ends_with("#4"))
        .expect("complex tessellated face");
    assert_eq!(mesh.vertices().len(), 3);
    assert_point3_close(mesh.vertices()[1].get(), Point3::new(10.0, 0.0, 0.0));
    assert_eq!(mesh.triangles(), [[0, 1, 2]]);
    assert_eq!(mesh.vertex_normals().len(), 3);
    assert_eq!(
        mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
        Some("step:data:body#38")
    );
    assert_valid(decoded.ir());
}

#[test]
fn tessellation_geometry_sets_transfer_flag_and_invalid_pnindex_is_rejected() {
    let result = decode_source(include_bytes!(
        "../../../tests/fixtures/ap242_tessellation.p21"
    ));
    assert!(result.report().geometry_transferred());
    assert!(result
        .ir()
        .model
        .tessellations
        .iter()
        .any(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7" && mesh.of.body().is_none()));
    assert!(has_loss(
        &result.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["mesh retained as detached"]
    ));

    let malformed = decode_inline(
        "#1=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));
#2=TRIANGULATED_SURFACE_SET('',#1,3,$,('bad'),((1,2,3)));",
    );
    assert!(malformed.ir().model.tessellations.is_empty());
    assert!(reports_loss(malformed.report(), "invalid pnindex"));
}

#[test]
fn product_linked_bodyless_tessellated_representation_declares_mesh() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#80=PRODUCT_DEFINITION_SHAPE('', '', #81);\n#81=PRODUCT_DEFINITION('', '', '', #82);\n#82=PRODUCT_DEFINITION_FORMATION('', '', #83);\n#83=PRODUCT('', '', '', ());\n#84=SHAPE_DEFINITION_REPRESENTATION(#80,#8);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);
    assert!(decoded
        .ir()
        .model
        .tessellations
        .iter()
        .any(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7" && mesh.of.body().is_none()));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["tessellation item #7"]
    ));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #7"]
    ));
}

#[test]
fn generic_representation_relationship_does_not_admit_product_tessellation() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "#39=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#38),#2);",
        "#39=SHAPE_REPRESENTATION('carrier',(#10),#2);",
    )
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#80=PRODUCT_DEFINITION_SHAPE('', '', #81);\n#81=PRODUCT_DEFINITION('', '', '', #82);\n#82=PRODUCT_DEFINITION_FORMATION('', '', #83);\n#83=PRODUCT('', '', '', ());\n#84=SHAPE_DEFINITION_REPRESENTATION(#80,#39);\n#90=REPRESENTATION_RELATIONSHIP('generic bridge','',#39,#8);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);
    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("generic bridge tessellation");
    assert!(mesh.of.body().is_none());
    assert_eq!(
        mesh.source_object
            .as_ref()
            .map(|source| source.object_id.as_str()),
        Some("#7")
    );
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["tessellation item #7"]
    ));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #7"]
    ));
}

#[test]
fn shape_representation_relationship_admits_product_tessellation() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "#39=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#38),#2);",
        "#39=SHAPE_REPRESENTATION('carrier',(#10),#2);",
    )
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#80=PRODUCT_DEFINITION_SHAPE('', '', #81);\n#81=PRODUCT_DEFINITION('', '', '', #82);\n#82=PRODUCT_DEFINITION_FORMATION('', '', #83);\n#83=PRODUCT('', '', '', ());\n#84=SHAPE_DEFINITION_REPRESENTATION(#80,#39);\n#90=(REPRESENTATION_RELATIONSHIP('typed shape bridge','',#39,#8) SHAPE_REPRESENTATION_RELATIONSHIP());\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);
    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("typed bridge tessellation");
    assert!(mesh.of.body().is_none());
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #7"]
    ));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["tessellation item #7"]
    ));
}

#[test]
fn accuracy_parameter_representation_uses_inherited_items_and_context() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#7),#2);",
        "#8=TESSELLATED_SHAPE_REPRESENTATION_WITH_ACCURACY_PARAMETERS('complex mesh',(#7),#2,(CHORDAL_DEVIATION(0.1)));",
    )
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#90=SHAPE_REPRESENTATION_RELATIONSHIP('', '', #39, #8);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);

    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("accuracy-parameter tessellation");
    assert_eq!(
        mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
        Some("step:data:body#38")
    );
    assert!(!decoded.report().losses.iter().any(|loss| {
        (loss.code == StepLossCode::TessellationItemUndeclared.kind()
            || loss.code == StepLossCode::TessellationItemBodyUnresolved.kind())
            && loss.message.contains("tessellation item #7")
    }));
    assert!(retains_record(
        decoded.ir(),
        "step:data:tessellated_shape_representation_with_accuracy_parameters#8"
    ));
}

#[test]
fn repositioned_annotation_mesh_transfers_one_placement() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n#81=DIRECTION('',(0.,0.,1.));\n#82=DIRECTION('',(1.,0.,0.));\n#83=AXIS2_PLACEMENT_3D('annotation placement',#80,#81,#82);\n#84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('repositioned mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#85=TESSELLATED_ANNOTATION_OCCURRENCE('repositioned mesh',(),#84);\n#86=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('repositioned exact mesh') TESSELLATED_GEOMETRIC_SET((#4)) TESSELLATED_ITEM());\n#87=TESSELLATED_ANNOTATION_OCCURRENCE('repositioned exact mesh',(),#86);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);
    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("repositioned annotation mesh");
    assert_point3_close(mesh.vertices()[0].get(), Point3::new(110.0, 210.0, 300.0));
    assert_vector3_close(mesh.vertex_normals()[0].get(), Vector3::new(1.0, 0.0, 0.0));
    assert!(mesh.of.body().is_none());
    let exact_mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#4")
        .expect("exact body mesh");
    assert_point3_close(exact_mesh.vertices()[0].get(), Point3::new(0.0, 0.0, 0.0));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["tessellation item #7"]
    ));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #7"]
    ));
    // The mesh and its placement are all that the set states.
    assert!(!retains_record_number(decoded.ir(), 84));
}

#[test]
fn repositioned_annotation_mesh_preserves_extreme_source_normals() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.))",
        "((1.E308,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.))",
    )
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n#81=DIRECTION('',(0.,0.,1.));\n#82=DIRECTION('',(1.,0.,0.));\n#83=AXIS2_PLACEMENT_3D('annotation placement',#80,#81,#82);\n#84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('repositioned mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#85=TESSELLATED_ANNOTATION_OCCURRENCE('repositioned mesh',(),#84);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);
    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("repositioned extreme-normal mesh");
    assert_point3_close(mesh.vertices()[0].get(), Point3::new(110.0, 210.0, 300.0));
    assert_vector3_close(mesh.vertex_normals()[0].get(), Vector3::new(1.0, 0.0, 0.0));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["normal placement could not produce finite unit normals"]
    ));
}

#[test]
fn repositioned_annotation_mesh_with_invalid_or_missing_placement_keeps_source_coordinates() {
    for (source, unresolved_placement) in [
        (
            include_bytes!("tests/data/ts01_repositioned_missing_placement.p21").as_slice(),
            false,
        ),
        (
            include_bytes!("tests/data/ts01_repositioned_missing_placement_slot.p21").as_slice(),
            false,
        ),
        (
            include_bytes!("tests/data/ts01_repositioned_unresolved_placement.p21").as_slice(),
            true,
        ),
    ] {
        let decoded = decode_source(source);
        let mesh = decoded
            .ir()
            .model
            .tessellations
            .iter()
            .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#4")
            .expect("invalid-placement tessellation");
        assert_point3_close(mesh.vertices()[1].get(), Point3::new(10.0, 0.0, 0.0));
        assert!(has_loss(
            &decoded.report().losses,
            StepLossCode::TessellationPlacementUnresolved.kind(),
            &[
                "repositioned tessellated item #5",
                "unresolved placement is not applied"
            ]
        ));
        assert!(retains_record_number(decoded.ir(), 5));
        if unresolved_placement {
            assert!(retains_record(
                decoded.ir(),
                "step:data:axis2_placement_3d#99"
            ));
        }
        assert_valid(decoded.ir());
    }
}

#[test]
fn unresolved_outer_repositioning_preserves_inner_valid_placement() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n#81=DIRECTION('',(0.,0.,1.));\n#82=DIRECTION('',(1.,0.,0.));\n#83=AXIS2_PLACEMENT_3D('inner placement',#80,#81,#82);\n#84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('inner mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#85=TESSELLATED_ANNOTATION_OCCURRENCE('inner mesh',(),#84);\n#88=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#85) REPRESENTATION_ITEM('unresolved outer placement') TESSELLATED_GEOMETRIC_SET((#84)) TESSELLATED_ITEM());\n#89=TESSELLATED_ANNOTATION_OCCURRENCE('unresolved outer placement',(),#88);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);
    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("nested repositioned annotation mesh");
    assert_point3_close(mesh.vertices()[0].get(), Point3::new(110.0, 210.0, 300.0));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationPlacementUnresolved.kind(),
        &[
            "repositioned tessellated item #88",
            "unresolved placement is not applied"
        ]
    ));
    assert!(retains_record_number(decoded.ir(), 88));
}

#[test]
fn repositioned_annotation_mesh_rejects_conflicting_placements() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n#81=DIRECTION('',(0.,0.,1.));\n#82=DIRECTION('',(1.,0.,0.));\n#83=AXIS2_PLACEMENT_3D('first placement',#80,#81,#82);\n#84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('first repositioned mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#85=TESSELLATED_ANNOTATION_OCCURRENCE('first repositioned mesh',(),#84);\n#86=CARTESIAN_POINT('',(-100.,-200.,-300.));\n#87=AXIS2_PLACEMENT_3D('second placement',#86,#81,#82);\n#88=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#87) REPRESENTATION_ITEM('second repositioned mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#89=TESSELLATED_ANNOTATION_OCCURRENCE('second repositioned mesh',(),#88);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);
    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("conflicting repositioned annotation mesh");
    assert_point3_close(mesh.vertices()[0].get(), Point3::new(10.0, 10.0, 0.0));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationPlacementAmbiguous.kind(),
        &["tessellation item #7"]
    ));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["tessellation item #7"]
    ));
}

#[test]
fn tessellated_shape_relationship_supplies_exact_body_owner() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
        .replace(
            "#40=TESSELLATED_SHELL('sheet mesh',(#4),#37);",
            "#40=TESSELLATED_SHELL('sheet mesh',(#4),$);",
        )
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#90=SHAPE_REPRESENTATION_RELATIONSHIP('','',#39,#5);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);

    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#4")
        .expect("related mesh");
    assert_eq!(
        mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
        Some("step:data:body#38")
    );
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #4"]
    ));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["TESSELLATED_SHELL #40"]
    ));
}

/// Relationships join both tessellated representations to the one that holds
/// the body, so each of them stands for that body.
#[test]
fn every_tessellated_representation_linked_to_an_exact_one_has_its_body() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
        .replace(
            "#40=TESSELLATED_SHELL('sheet mesh',(#4),#37);",
            "#40=TESSELLATED_SHELL('sheet mesh',(#4),$);",
        )
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#90=SHAPE_REPRESENTATION_RELATIONSHIP('','',#5,#39);\n#91=SHAPE_REPRESENTATION_RELATIONSHIP('','',#39,#8);\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);

    for mesh in ["step:tessellation:mesh#4", "step:tessellation:mesh#7"] {
        let body = decoded
            .ir()
            .model
            .tessellations
            .iter()
            .find(|candidate| candidate.id.as_str() == mesh)
            .expect("linked mesh")
            .of
            .body();
        assert_eq!(
            body.map(cadmpeg_ir::ids::BodyId::as_str),
            Some("step:data:body#38"),
            "{mesh}"
        );
    }
}

#[test]
fn direct_tessellated_representation_item_uses_exact_body_relationship() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21").replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#90=SHAPE_REPRESENTATION_RELATIONSHIP('', '', #39, #8);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);

    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("directly represented mesh");
    assert_eq!(
        mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
        Some("step:data:body#38")
    );
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["tessellation item #7"]
    ));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #7"]
    ));
}

#[test]
fn nested_tessellated_body_container_uses_exact_body_link() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
        .replace(
            "#40=TESSELLATED_SHELL('sheet mesh',(#4),#37);",
            "#40=TESSELLATED_SHELL('sheet mesh',(#91),#37);",
        )
        .replace(
            "ENDSEC;\nEND-ISO-10303-21;",
            "#91=TESSELLATED_GEOMETRIC_SET('nested mesh',(#4));\nENDSEC;\nEND-ISO-10303-21;",
        );
    let decoded = decode_source(source);

    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#4")
        .expect("nested body-container mesh");
    assert_eq!(
        mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
        Some("step:data:body#38")
    );
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #4"]
    ));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["tessellation item #4"]
    ));
}

#[test]
fn nested_tessellated_representation_item_uses_exact_body_relationship() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#7),#2);",
        "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#91),#2);",
    )
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#91=TESSELLATED_GEOMETRIC_SET('nested mesh',(#7));\n#90=SHAPE_REPRESENTATION_RELATIONSHIP('', '', #39, #8);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);

    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#7")
        .expect("nested represented mesh");
    assert_eq!(
        mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
        Some("step:data:body#38")
    );
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["tessellation item #7"]
    ));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #7"]
    ));
}

#[test]
fn complex_tessellated_shape_representation_inherits_items() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "#5=TESSELLATED_SHAPE_REPRESENTATION('mesh',(#40),#2);",
        "#5=(CHARACTERIZED_REPRESENTATION() REPRESENTATION('mesh',(#40),#2) TESSELLATED_SHAPE_REPRESENTATION());",
    )
    .replace(
        "#40=TESSELLATED_SHELL('sheet mesh',(#4),#37);",
        "#40=TESSELLATED_SHELL('sheet mesh',(#4),$);",
    )
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#90=SHAPE_REPRESENTATION_RELATIONSHIP('','',#39,#5);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);

    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#4")
        .expect("complex representation mesh");
    assert_eq!(
        mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
        Some("step:data:body#38")
    );
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #4"]
    ));
}

#[test]
fn shared_tessellation_item_is_not_assigned_to_an_arbitrary_body() {
    let source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "ENDSEC;\nEND-ISO-10303-21;",
        "#80=WIRE_SHELL('',(#32));\n#81=SHELL_BASED_WIREFRAME_MODEL('',(#80));\n#82=TESSELLATED_SHELL('shared mesh',(#4),#80);\nENDSEC;\nEND-ISO-10303-21;",
    );
    let decoded = decode_source(source);
    let mesh = decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == "step:tessellation:mesh#4")
        .expect("shared mesh");
    assert!(mesh.of.body().is_none());
    assert!(
        has_loss(
            &decoded.report().losses,
            StepLossCode::TessellationItemBodyUnresolved.kind(),
            &["multiple candidate bodies"]
        ),
        "{:#?}",
        decoded.report().losses
    );
}

#[test]
fn a_row_that_states_no_triangle_is_skipped() {
    let points = "#1=COORDINATES_LIST('',4,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(1.,1.,0.)));";
    let (strip, fan) = ([[0, 1, 2], [2, 1, 3]], [[0, 1, 2], [0, 2, 3]]);
    for (rows, triangles, counts) in [
        ("((1,2),(1,2,3,4)),()", strip, "1 of 2 strip rows"),
        ("(),((1,2),(1,2,3,4))", fan, "1 of 2 fan rows"),
        (
            "((1,2,$),(1,2,3,4),(1,2,-3)),()",
            strip,
            "2 of 3 strip rows",
        ),
    ] {
        let result = decode_inline(&format!(
            "{points}\n#2=COMPLEX_TRIANGULATED_SURFACE_SET('',#1,4,$,$,{rows});"
        ));
        let [mesh] = result.ir().model.tessellations.as_slice() else {
            panic!("one mesh for {rows}");
        };
        assert_eq!(mesh.triangles(), triangles);
        assert!(has_loss(
            &result.report().losses,
            StepLossCode::TessellationRowInvalid.kind(),
            &["COMPLEX_TRIANGULATED_SURFACE_SET #2", counts]
        ));
    }
}

#[test]
fn tri_ext1_2_nonreference_tessellation_item_refuses_the_aggregate() {
    assert_refused_as_malformed(
        "#1=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));
#2=TRIANGULATED_SURFACE_SET('',#1,3,$,$,((1,2,3)));
#3=TESSELLATED_SOLID('',(#2,$),$);",
        "TESSELLATED_SOLID #3 item 2",
    );
}

#[test]
fn nested_tessellation_container_nonreference_item_is_refused() {
    assert_refused_as_malformed(
        "#1=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));
#2=TRIANGULATED_SURFACE_SET('',#1,3,$,$,((1,2,3)));
#3=TESSELLATED_GEOMETRIC_SET('',(#2,$));
#4=TESSELLATED_SOLID('',(#3),$);",
        "TESSELLATED_GEOMETRIC_SET #3 item 2",
    );
}

#[test]
fn tessellation_association_depth_uses_the_session_limit() {
    let mut records = String::from(
        "#1=COORDINATES_LIST('',3,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.)));\n#2=TRIANGULATED_SURFACE_SET('',#1,3,$,$,((1,2,3)));\n",
    );
    for id in 3..=15 {
        writeln!(
            records,
            "#{id}=TESSELLATED_GEOMETRIC_SET('',(#{}));",
            id - 1
        )
        .expect("write nested set");
    }
    records.push_str("#16=TESSELLATED_SOLID('',(#15),$);");
    let service = DecodePolicy::service();
    let accepted =
        decode_tessellation_under_policy(&records, service).expect("decode the tessellation");
    assert_eq!(accepted.model.tessellations.len(), 1);
    let mut limited = service;
    limited.limits.max_recursion_depth = 13;
    let error = decode_tessellation_under_policy(&records, limited)
        .expect_err("association chain exceeds the selected depth");
    assert!(
        matches!(error, CodecError::ResourceLimit(limit) if limit.dimension == ResourceDimension::RecursionDepth && limit.operation == "step_tessellation_association")
    );
}

#[test]
fn a_long_chain_of_representation_links_uses_no_nesting() {
    let mut records = String::from("#1=TESSELLATED_SHAPE_REPRESENTATION('mesh',(),$);\n");
    for id in 2..=15 {
        writeln!(records, "#{id}=SHAPE_REPRESENTATION('',(),$);").expect("write representation");
        writeln!(
            records,
            "#{}=SHAPE_REPRESENTATION_RELATIONSHIP('','',#{},#{id});",
            id + 100,
            id - 1
        )
        .expect("write relationship");
    }
    let mut limited = DecodePolicy::service();
    limited.limits.max_recursion_depth = 13;
    decode_tessellation_under_policy(&records, limited).expect("decode the tessellation");
}

#[test]
fn complex_triangle_strip_alternates_winding() {
    let result = decode_inline(
        "#1=COORDINATES_LIST('',4,((0.,0.,0.),(1.,0.,0.),(0.,1.,0.),(1.,1.,0.)));
#2=COMPLEX_TRIANGULATED_SURFACE_SET('',#1,4,$,$,((1,2,3,4)),());",
    );

    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(
        result.ir().model.tessellations[0].triangles(),
        [[0, 1, 2], [2, 1, 3]]
    );
}

#[test]
fn complex_strip_and_malformed_strip_witnesses_preserve_winding() {
    let valid = include_bytes!("tests/data/ap07_complex_strip_and_fan.p21").as_slice();
    let result = decode_source(valid);
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(
        result.ir().model.tessellations[0].triangles(),
        [[0, 1, 2], [2, 1, 3], [0, 3, 4]]
    );
    let malformed = include_bytes!("tests/data/ap07_malformed_short_strip.p21").as_slice();
    let result = decode_source(malformed);
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(
        result.ir().model.tessellations[0].triangles(),
        [[0, 1, 2], [2, 1, 3]]
    );
}

#[test]
fn non_finite_tessellation_coordinates_omit_dependents_and_retain_source() {
    let result = decode_inline_result(
        "#1=COORDINATES_LIST('',1,((1E400,0.,0.)));
#2=TRIANGULATED_SURFACE_SET('',#1,1,$,$,((1,1,1)));",
    )
    .expect("bounded nonfinite coordinate and its dependent are omitted");
    let result = cadmpeg_test_support::EditableDecodeResult::from(result);
    assert!(result.ir().model.tessellations.is_empty());
    assert!(has_loss(
        &result.report().losses,
        cadmpeg_ir::unknown::part::record_undecoded_kind(),
        &["finite binary64 range"]
    ));
    assert_retains_source(
        &result,
        &[
            b"#1=COORDINATES_LIST('',1,((1E400,0.,0.)));".as_slice(),
            b"#2=TRIANGULATED_SURFACE_SET('',#1,1,$,$,((1,1,1)));",
        ],
    );
}
