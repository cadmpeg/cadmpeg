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
use crate::test_support::exchange::{
    decode_inline, decode_inline_result, decode_patched, decode_source,
};
use crate::test_support::has_loss;
use crate::test_support::retains_record_number;
use crate::test_support::with_service_context;
use crate::test_support::{assert_surface_source, assert_valid, reports_loss, retains_record};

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

#[track_caller]
fn assert_refused_as_malformed(records: &str, fragment: &str) {
    let error = decode_inline_result(records).expect_err(fragment);
    assert!(
        matches!(&error, cadmpeg_ir::DecodeFailure::Codec(cadmpeg_core::CodecError::Malformed(message))
            if message.contains(fragment)),
        "expected {fragment:?}, got {error:?}"
    );
}

const AP242_TESSELLATION: &str = include_str!("../../../tests/fixtures/ap242_tessellation.p21");

#[track_caller]
fn decode_tessellation(
    replacements: &[(&str, &str)],
    extra_records: &str,
) -> cadmpeg_ir::codec::DecodeResult {
    decode_patched(AP242_TESSELLATION, replacements, extra_records)
}

#[track_caller]
fn mesh_by_id<'a>(
    decoded: &'a cadmpeg_ir::codec::DecodeResult,
    id: &str,
) -> &'a cadmpeg_ir::tessellation::Tessellation {
    decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == id)
        .unwrap_or_else(|| panic!("missing tessellation {id}"))
}

#[track_caller]
fn mesh_by_id_for_case<'a>(
    case: &str,
    decoded: &'a cadmpeg_ir::codec::DecodeResult,
    id: &str,
) -> &'a cadmpeg_ir::tessellation::Tessellation {
    decoded
        .ir()
        .model
        .tessellations
        .iter()
        .find(|mesh| mesh.id.as_str() == id)
        .unwrap_or_else(|| panic!("{case}: missing tessellation {id}"))
}

#[test]
fn tessellation_normal_rows_are_validated_and_omitted_when_empty_or_invalid() {
    for (case, from, to, mesh_id, warning, expect_warning) in [
        (
            "tessellation_invalid_normal_rows_are_reported_and_omitted",
            "((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.))",
            "((0.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.))",
            "step:tessellation:mesh#7",
            "COMPLEX_TRIANGULATED_FACE #7 has invalid normal rows; normals omitted",
            true,
        ),
        (
            "tessellation_empty_normal_rows_mean_unshaded_without_a_warning",
            "#4=TRIANGULATED_FACE('triangle',#3,3,((0.,0.,1.)),$,(),((1,2,3)));",
            "#4=TRIANGULATED_FACE('triangle',#3,3,(),$,(),((1,2,3)));",
            "step:tessellation:mesh#4",
            "TRIANGULATED_FACE #4 has invalid normal rows",
            false,
        ),
    ] {
        let decoded = decode_tessellation(&[(from, to)], "");
        let mesh = mesh_by_id_for_case(case, &decoded, mesh_id);
        assert!(mesh.vertex_normals().is_empty(), "{case}");
        assert_eq!(
            has_loss(
                &decoded.report().losses,
                StepLossCode::DecodeWarning.kind(),
                &[warning],
            ),
            expect_warning,
            "{case}"
        );
    }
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
    let decoded = decode_tessellation(
        &[(
            "#7=COMPLEX_TRIANGULATED_FACE('strip and fan',#6,4,((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.)),$,(4,3,2,1),((1,2,3,4)),((1,2,4)));",
            "#7=COMPLEX_TRIANGULATED_FACE('strip and fan',#6,4,((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.)),#90,(4,3,2,1),((1,2,3,4)),((1,2,4)));",
        )],
        "#90=PLANE('',#34);",
    );

    assert_surface_source(decoded.ir(), "step:data:surface#90", "#7");
    assert_valid(decoded.ir());
}

#[test]
fn complex_tessellation_partials_transfer_coordinates_and_indices() {
    let decoded = decode_tessellation(
        &[
            (
                "#3=COORDINATES_LIST('triangle coordinates',3,((0.,0.,0.),(10.,0.,0.),(0.,10.,0.)));",
                "#3=(COORDINATES_LIST(3,((0.,0.,0.),(10.,0.,0.),(0.,10.,0.))) GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('triangle coordinates') TESSELLATED_ITEM());",
            ),
            (
                "#4=TRIANGULATED_FACE('triangle',#3,3,((0.,0.,1.)),$,(),((1,2,3)));",
                "#4=(GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('triangle') TESSELLATED_FACE(#3,3,((0.,0.,1.)),$) TESSELLATED_ITEM() TESSELLATED_STRUCTURED_ITEM() TRIANGULATED_FACE((),((1,2,3))));",
            ),
        ],
        "",
    );

    let mesh = mesh_by_id(&decoded, "step:tessellation:mesh#4");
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
fn product_tessellation_admission_follows_relationship_kind() {
    const PRODUCT_RECORDS: &str = "#80=PRODUCT_DEFINITION_SHAPE('', '', #81);\n#81=PRODUCT_DEFINITION('', '', '', #82);\n#82=PRODUCT_DEFINITION_FORMATION('', '', #83);\n#83=PRODUCT('', '', '', ());";
    let carrier_edit = (
        "#39=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#38),#2);",
        "#39=SHAPE_REPRESENTATION('carrier',(#10),#2);",
    );

    for (case, edits, link, expect_undeclared, expect_unresolved, check_source_object) in [
        (
            "product_linked_bodyless_tessellated_representation_declares_mesh",
            &[][..],
            "#84=SHAPE_DEFINITION_REPRESENTATION(#80,#8);",
            false,
            true,
            false,
        ),
        (
            "generic_representation_relationship_does_not_admit_product_tessellation",
            &[carrier_edit][..],
            "#84=SHAPE_DEFINITION_REPRESENTATION(#80,#39);\n#90=REPRESENTATION_RELATIONSHIP('generic bridge','',#39,#8);",
            true,
            false,
            true,
        ),
        (
            "shape_representation_relationship_admits_product_tessellation",
            &[carrier_edit][..],
            "#84=SHAPE_DEFINITION_REPRESENTATION(#80,#39);\n#90=(REPRESENTATION_RELATIONSHIP('typed shape bridge','',#39,#8) SHAPE_REPRESENTATION_RELATIONSHIP());",
            false,
            true,
            false,
        ),
    ] {
        let decoded = decode_tessellation(edits, &format!("{PRODUCT_RECORDS}\n{link}"));
        let mesh = mesh_by_id_for_case(case, &decoded, "step:tessellation:mesh#7");
        assert!(mesh.of.body().is_none(), "{case}");
        if check_source_object {
            assert_eq!(
                mesh.source_object
                    .as_ref()
                    .map(|source| source.object_id.as_str()),
                Some("#7"),
                "{case}"
            );
        }
        assert_eq!(
            has_loss(
                &decoded.report().losses,
                StepLossCode::TessellationItemUndeclared.kind(),
                &["tessellation item #7"],
            ),
            expect_undeclared,
            "{case}"
        );
        assert_eq!(
            has_loss(
                &decoded.report().losses,
                StepLossCode::TessellationItemBodyUnresolved.kind(),
                &["tessellation item #7"],
            ),
            expect_unresolved,
            "{case}"
        );
    }
}

#[test]
fn accuracy_parameter_representation_uses_inherited_items_and_context() {
    let decoded = decode_tessellation(
        &[(
            "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#7),#2);",
            "#8=TESSELLATED_SHAPE_REPRESENTATION_WITH_ACCURACY_PARAMETERS('complex mesh',(#7),#2,(CHORDAL_DEVIATION(0.1)));",
        )],
        "#90=SHAPE_REPRESENTATION_RELATIONSHIP('', '', #39, #8);",
    );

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
    let decoded = decode_tessellation(
        &[],
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n#81=DIRECTION('',(0.,0.,1.));\n#82=DIRECTION('',(1.,0.,0.));\n#83=AXIS2_PLACEMENT_3D('annotation placement',#80,#81,#82);\n#84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('repositioned mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#85=TESSELLATED_ANNOTATION_OCCURRENCE('repositioned mesh',(),#84);\n#86=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('repositioned exact mesh') TESSELLATED_GEOMETRIC_SET((#4)) TESSELLATED_ITEM());\n#87=TESSELLATED_ANNOTATION_OCCURRENCE('repositioned exact mesh',(),#86);",
    );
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
    assert!(!retains_record_number(decoded.ir(), 84));
}

#[test]
fn repositioned_annotation_mesh_preserves_extreme_source_normals() {
    let decoded = decode_tessellation(
        &[(
            "((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.))",
            "((1.E308,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.))",
        )],
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n#81=DIRECTION('',(0.,0.,1.));\n#82=DIRECTION('',(1.,0.,0.));\n#83=AXIS2_PLACEMENT_3D('annotation placement',#80,#81,#82);\n#84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('repositioned mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#85=TESSELLATED_ANNOTATION_OCCURRENCE('repositioned mesh',(),#84);",
    );
    let mesh = mesh_by_id(&decoded, "step:tessellation:mesh#7");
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
    let decoded = decode_tessellation(
        &[],
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n#81=DIRECTION('',(0.,0.,1.));\n#82=DIRECTION('',(1.,0.,0.));\n#83=AXIS2_PLACEMENT_3D('inner placement',#80,#81,#82);\n#84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('inner mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#85=TESSELLATED_ANNOTATION_OCCURRENCE('inner mesh',(),#84);\n#88=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#85) REPRESENTATION_ITEM('unresolved outer placement') TESSELLATED_GEOMETRIC_SET((#84)) TESSELLATED_ITEM());\n#89=TESSELLATED_ANNOTATION_OCCURRENCE('unresolved outer placement',(),#88);",
    );
    let mesh = mesh_by_id(&decoded, "step:tessellation:mesh#7");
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
    let decoded = decode_tessellation(
        &[],
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n#81=DIRECTION('',(0.,0.,1.));\n#82=DIRECTION('',(1.,0.,0.));\n#83=AXIS2_PLACEMENT_3D('first placement',#80,#81,#82);\n#84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('first repositioned mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#85=TESSELLATED_ANNOTATION_OCCURRENCE('first repositioned mesh',(),#84);\n#86=CARTESIAN_POINT('',(-100.,-200.,-300.));\n#87=AXIS2_PLACEMENT_3D('second placement',#86,#81,#82);\n#88=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#87) REPRESENTATION_ITEM('second repositioned mesh') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n#89=TESSELLATED_ANNOTATION_OCCURRENCE('second repositioned mesh',(),#88);",
    );
    let mesh = mesh_by_id(&decoded, "step:tessellation:mesh#7");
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
fn tessellated_exact_body_ownership_links_resolve() {
    type OwnershipCase<'a> = (
        &'a str,
        &'a [(&'a str, &'a str)],
        &'a str,
        &'a str,
        &'a [(StepLossCode, &'a str)],
    );
    let drop_shell_body = (
        "#40=TESSELLATED_SHELL('sheet mesh',(#4),#37);",
        "#40=TESSELLATED_SHELL('sheet mesh',(#4),$);",
    );
    let cases: &[OwnershipCase<'_>] = &[
        (
            "tessellated_shape_relationship_supplies_exact_body_owner",
            &[drop_shell_body],
            "#90=SHAPE_REPRESENTATION_RELATIONSHIP('','',#39,#5);",
            "step:tessellation:mesh#4",
            &[
                (
                    StepLossCode::TessellationItemBodyUnresolved,
                    "tessellation item #4",
                ),
                (StepLossCode::DecodeWarning, "TESSELLATED_SHELL #40"),
            ],
        ),
        (
            "nested_tessellated_body_container_uses_exact_body_link",
            &[(
                "#40=TESSELLATED_SHELL('sheet mesh',(#4),#37);",
                "#40=TESSELLATED_SHELL('sheet mesh',(#91),#37);",
            )],
            "#91=TESSELLATED_GEOMETRIC_SET('nested mesh',(#4));",
            "step:tessellation:mesh#4",
            &[
                (
                    StepLossCode::TessellationItemBodyUnresolved,
                    "tessellation item #4",
                ),
                (
                    StepLossCode::TessellationItemUndeclared,
                    "tessellation item #4",
                ),
            ],
        ),
        (
            "nested_tessellated_representation_item_uses_exact_body_relationship",
            &[(
                "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#7),#2);",
                "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#91),#2);",
            )],
            "#91=TESSELLATED_GEOMETRIC_SET('nested mesh',(#7));\n#90=SHAPE_REPRESENTATION_RELATIONSHIP('', '', #39, #8);",
            "step:tessellation:mesh#7",
            &[
                (
                    StepLossCode::TessellationItemUndeclared,
                    "tessellation item #7",
                ),
                (
                    StepLossCode::TessellationItemBodyUnresolved,
                    "tessellation item #7",
                ),
            ],
        ),
        (
            "complex_tessellated_shape_representation_inherits_items",
            &[
                (
                    "#5=TESSELLATED_SHAPE_REPRESENTATION('mesh',(#40),#2);",
                    "#5=(CHARACTERIZED_REPRESENTATION() REPRESENTATION('mesh',(#40),#2) TESSELLATED_SHAPE_REPRESENTATION());",
                ),
                drop_shell_body,
            ],
            "#90=SHAPE_REPRESENTATION_RELATIONSHIP('','',#39,#5);",
            "step:tessellation:mesh#4",
            &[(
                StepLossCode::TessellationItemBodyUnresolved,
                "tessellation item #4",
            )],
        ),
    ];

    for (case, edits, extra, mesh_id, forbidden_losses) in cases {
        let decoded = decode_tessellation(edits, extra);
        let mesh = mesh_by_id_for_case(case, &decoded, mesh_id);
        assert_eq!(
            mesh.of.body().map(cadmpeg_ir::ids::BodyId::as_str),
            Some("step:data:body#38"),
            "{case}"
        );
        for (code, fragment) in *forbidden_losses {
            assert!(
                !has_loss(&decoded.report().losses, code.kind(), &[fragment]),
                "{case}: unexpected loss {code:?} ({fragment})"
            );
        }
    }
}

#[test]
fn every_tessellated_representation_linked_to_an_exact_one_has_its_body() {
    let decoded = decode_tessellation(
        &[(
            "#40=TESSELLATED_SHELL('sheet mesh',(#4),#37);",
            "#40=TESSELLATED_SHELL('sheet mesh',(#4),$);",
        )],
        "#90=SHAPE_REPRESENTATION_RELATIONSHIP('','',#5,#39);\n#91=SHAPE_REPRESENTATION_RELATIONSHIP('','',#39,#8);",
    );

    for mesh in ["step:tessellation:mesh#4", "step:tessellation:mesh#7"] {
        assert_eq!(
            mesh_by_id(&decoded, mesh)
                .of
                .body()
                .map(cadmpeg_ir::ids::BodyId::as_str),
            Some("step:data:body#38"),
            "{mesh}"
        );
    }
}

#[test]
fn shared_tessellation_item_is_not_assigned_to_an_arbitrary_body() {
    let decoded = decode_tessellation(
        &[],
        "#80=WIRE_SHELL('',(#32));\n#81=SHELL_BASED_WIREFRAME_MODEL('',(#80));\n#82=TESSELLATED_SHELL('shared mesh',(#4),#80);",
    );
    let mesh = mesh_by_id(&decoded, "step:tessellation:mesh#4");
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

#[test]
fn nested_repositioned_tessellation_overflow_drops_item_not_file() {
    let extra = format!(
        "#80=CARTESIAN_POINT('',(1.0E308,0.,0.));\n\
         #81=DIRECTION('',(0.,0.,1.));\n\
         #82=DIRECTION('',(1.,0.,0.));\n\
         #83=AXIS2_PLACEMENT_3D('',#80,#81,#82);\n\
         #90=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('outer') TESSELLATED_GEOMETRIC_SET((#91)) TESSELLATED_ITEM());\n\
         #91=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('inner') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n{}",
        crate::test_support::exchange::product_chain(95, "nested", 8),
    );
    let result = decode_tessellation(
        &[(
            "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#7),#2);",
            "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#90),#2);",
        )],
        &extra,
    );
    assert!(!result.ir().geometry.bodies.is_empty());
    assert!(
        has_loss(
            &result.report().losses,
            StepLossCode::TessellationPlacementUnresolved.kind(),
            &["#91"],
        ),
        "losses={:#?}",
        result.report().losses
    );
}

#[test]
fn tessellated_geometric_set_mesh_is_owned_by_product_definition() {
    let owner = crate::test_support::exchange::product_chain(80, "Part", 8);
    let direct = decode_tessellation(&[], &owner);
    let wrapped = decode_tessellation(
        &[(
            "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#7),#2);",
            "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#90),#2);\n\
             #90=TESSELLATED_GEOMETRIC_SET('set',(#7));",
        )],
        &owner,
    );
    let direct_mesh = mesh_by_id(&direct, "step:tessellation:mesh#7");
    let wrapped_mesh = mesh_by_id(&wrapped, "step:tessellation:mesh#7");
    assert_eq!(wrapped_mesh.of, direct_mesh.of);
    assert!(matches!(
        wrapped_mesh.of,
        cadmpeg_ir::tessellation::Meshed::Definition { .. }
    ));
}

#[test]
fn transformed_shape_relationship_does_not_link_product_tessellation() {
    let extra = "#90=(REPRESENTATION_RELATIONSHIP('transformed','',#39,#8) REPRESENTATION_RELATIONSHIP_WITH_TRANSFORMATION(#91) SHAPE_REPRESENTATION_RELATIONSHIP());\n\
         #91=ITEM_DEFINED_TRANSFORMATION('','',#92,#92);\n\
         #92=AXIS2_PLACEMENT_3D('',#93,#94,#95);\n\
         #93=CARTESIAN_POINT('',(0.,0.,0.));\n\
         #94=DIRECTION('',(0.,0.,1.));\n\
         #95=DIRECTION('',(1.,0.,0.));\n\
         #80=PRODUCT('part','part','',(#81));\n\
         #81=PRODUCT_CONTEXT('',#82,'mechanical');\n\
         #82=APPLICATION_CONTEXT('');\n\
         #83=PRODUCT_DEFINITION_FORMATION('','',#80);\n\
         #84=PRODUCT_DEFINITION('','',#83,#85);\n\
         #85=PRODUCT_DEFINITION_CONTEXT('',#82,'design');\n\
         #86=PRODUCT_DEFINITION_SHAPE('','',#84);\n\
         #87=SHAPE_DEFINITION_REPRESENTATION(#86,#39);"
        .to_string();
    let decoded = decode_tessellation(
        &[(
            "#39=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#38),#2);",
            "#39=SHAPE_REPRESENTATION('carrier',(#92),#2);",
        )],
        &extra,
    );
    let mesh = mesh_by_id(&decoded, "step:tessellation:mesh#7");
    assert_eq!(mesh.of, cadmpeg_ir::tessellation::Meshed::Unresolved);
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemUndeclared.kind(),
        &["tessellation item #7"],
    ));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationItemBodyUnresolved.kind(),
        &["tessellation item #7"],
    ));
}

#[test]
fn body_owned_repositioned_mesh_reports_unapplied_placement_and_stays_opaque() {
    let decoded = decode_tessellation(
        &[(
            "#4=TRIANGULATED_FACE('triangle',#3,3,((0.,0.,1.)),$,(),((1,2,3)));",
            "#4=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('triangle') TESSELLATED_FACE(#3,3,((0.,0.,1.)),$) TESSELLATED_ITEM() TRIANGULATED_FACE((),((1,2,3))));",
        )],
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n\
         #81=DIRECTION('',(0.,0.,1.));\n\
         #82=DIRECTION('',(1.,0.,0.));\n\
         #83=AXIS2_PLACEMENT_3D('body placement',#80,#81,#82);",
    );
    let exact_mesh = mesh_by_id(&decoded, "step:tessellation:mesh#4");
    assert_point3_close(exact_mesh.vertices()[0].get(), Point3::new(0.0, 0.0, 0.0));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationPlacementUnresolved.kind(),
        &["#4", "exact body"],
    ));
    assert!(retains_record_number(decoded.ir(), 4));
}

#[test]
fn malformed_tessellated_solid_item_keeps_valid_file_geometry() {
    let decoded = decode_tessellation(&[], "#100=TESSELLATED_SOLID('',($),$);");
    assert!(!decoded.ir().geometry.bodies.is_empty());
    assert_eq!(decoded.ir().model.tessellations.len(), 2);
    assert!(retains_record_number(decoded.ir(), 100));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["TESSELLATED_SOLID #100", "container skipped"],
    ));
}

#[test]
fn product_linked_bodyless_repositioned_mesh_applies_placement_and_is_claimed() {
    let extra = format!(
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n\
         #81=DIRECTION('',(0.,0.,1.));\n\
         #82=DIRECTION('',(1.,0.,0.));\n\
         #83=AXIS2_PLACEMENT_3D('placement',#80,#81,#82);\n\
         #84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('moved') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n{}",
        crate::test_support::exchange::product_chain(90, "part", 8),
    );
    let decoded = decode_tessellation(
        &[(
            "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#7),#2);",
            "#8=TESSELLATED_SHAPE_REPRESENTATION('complex mesh',(#84),#2);",
        )],
        &extra,
    );
    let mesh = mesh_by_id(&decoded, "step:tessellation:mesh#7");
    assert_point3_close(mesh.vertices()[0].get(), Point3::new(110.0, 210.0, 300.0));
    assert!(!retains_record_number(decoded.ir(), 84));
}

#[test]
fn valid_outer_with_broken_inner_repositioning_keeps_source_coordinates() {
    let decoded = decode_tessellation(
        &[],
        "#80=CARTESIAN_POINT('',(100.,200.,300.));\n\
         #81=DIRECTION('',(0.,0.,1.));\n\
         #82=DIRECTION('',(1.,0.,0.));\n\
         #83=AXIS2_PLACEMENT_3D('outer placement',#80,#81,#82);\n\
         #84=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM($) REPRESENTATION_ITEM('broken inner') TESSELLATED_GEOMETRIC_SET((#7)) TESSELLATED_ITEM());\n\
         #88=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#83) REPRESENTATION_ITEM('valid outer') TESSELLATED_GEOMETRIC_SET((#84)) TESSELLATED_ITEM());\n\
         #89=TESSELLATED_ANNOTATION_OCCURRENCE('outer',(),#88);",
    );
    let mesh = mesh_by_id(&decoded, "step:tessellation:mesh#7");
    assert_point3_close(mesh.vertices()[0].get(), Point3::new(10.0, 10.0, 0.0));
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::TessellationPlacementUnresolved.kind(),
        &["repositioned tessellated item #84"],
    ));
}

#[test]
fn overflowing_repositioned_mesh_keeps_the_rest_of_the_file_and_reports_a_loss() {
    let decoded = decode_tessellation(
        &[],
        "#170=COORDINATES_LIST('far coordinates',3,((1.E308,0.,0.),(10.,0.,0.),(0.,10.,0.)));\n\
         #171=TRIANGULATED_FACE('far face',#170,3,((0.,0.,1.)),$,(),((1,2,3)));\n\
         #180=CARTESIAN_POINT('',(1.E308,0.,0.));\n\
         #181=DIRECTION('',(0.,0.,1.));\n\
         #182=DIRECTION('',(1.,0.,0.));\n\
         #183=AXIS2_PLACEMENT_3D('far',#180,#181,#182);\n\
         #184=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#183) REPRESENTATION_ITEM('moved') TESSELLATED_GEOMETRIC_SET((#171)) TESSELLATED_ITEM());\n\
         #185=TESSELLATED_SHAPE_REPRESENTATION('unowned',(#184),#2);\n\
         #186=TESSELLATED_ANNOTATION_OCCURRENCE('moved',(),#184);",
    );
    assert_eq!(decoded.ir().geometry.bodies.len(), 1);
    assert!(decoded
        .ir()
        .model
        .tessellations
        .iter()
        .all(|mesh| mesh.id.as_str() != "step:tessellation:mesh#171"));
    assert!(has_loss(
        &decoded.report().losses,
        cadmpeg_ir::unknown::part::Cause::Unreadable.kind(),
        &["#171", "non-finite"],
    ));
}

#[test]
fn overflowing_repositioned_curve_set_omits_the_strip_and_reports_a_loss() {
    let decoded = crate::test_support::exchange::decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));\n\
         #2=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));\n\
         #3=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#2)) REPRESENTATION_CONTEXT('model','3D'));\n\
         #4=COORDINATES_LIST('pts',2,((0.,0.,0.),(1.E308,0.,0.)));\n\
         #5=TESSELLATED_CURVE_SET('wire',#4,((1,2)));\n\
         #6=CARTESIAN_POINT('',(1.E308,100.,0.));\n\
         #7=DIRECTION('',(0.,0.,1.));\n\
         #8=DIRECTION('',(1.,0.,0.));\n\
         #9=AXIS2_PLACEMENT_3D('far',#6,#7,#8);\n\
         #10=(GEOMETRIC_REPRESENTATION_ITEM() REPOSITIONED_TESSELLATED_ITEM(#9) REPRESENTATION_ITEM('moved') TESSELLATED_GEOMETRIC_SET((#5)) TESSELLATED_ITEM());\n\
         #11=TESSELLATED_SHAPE_REPRESENTATION('tsr',(#10),#3);",
    );
    assert!(decoded.ir().geometry.curves.is_empty());
    assert!(has_loss(
        &decoded.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["#5", "non-finite"],
    ));
}
