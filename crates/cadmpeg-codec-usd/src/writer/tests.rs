// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_test_support::appearance::{bind_color, in_one_instance};

use super::merged_api_schemas;
use crate::loss::UsdLossCode;
use crate::test_support::{decode, encode};

const MESH: &str = "int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n        uniform token subdivisionScheme = \"none\"";

/// Relative error of one binary32 rounding.
const EPS_BINARY32: f64 = 1e-7;

fn has_loss(report: &cadmpeg_ir::report::export::ExportReport, code: UsdLossCode) -> bool {
    report.losses.iter().any(|loss| loss.code == code.kind())
}

fn nested_override(id: cadmpeg_ir::ids::OccurrenceId) -> cadmpeg_ir::products::NestedOverride {
    use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
    let path = OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(id),
        configuration: None,
    }]);
    cadmpeg_core::serde_erase::json::from_value(cadmpeg_core::json!({"path": path})).unwrap()
}

/// Two root meshes, `A` and `B`.
fn decode_two_meshes() -> cadmpeg_ir::codec::DecodeResult {
    decode(&format!(
        "#usda 1.0\ndef Mesh \"A\"\n{{\n        {MESH}\n}}\ndef Mesh \"B\"\n{{\n        {MESH}\n}}\n"
    ))
}

#[test]
fn the_layer_states_metres_and_one_root() {
    let source = decode(&format!(
        "#usda 1.0\n(\n    upAxis = \"Y\"\n)\ndef Xform \"Robot\"\n{{\n    def Mesh \"Arm\"\n    {{\n        {MESH}\n    }}\n}}\n"
    ));
    let (text, _) = encode(source.ir());
    assert!(text.starts_with(
        "#usda 1.0\n(\n    defaultPrim = \"Robot\"\n    metersPerUnit = 1\n    upAxis = \"Y\"\n)\n"
    ));
    assert!(text.contains("def Xform \"Robot\""));
    assert!(text.contains("    def Mesh \"Arm\""));
}

#[test]
fn each_root_occurrence_is_a_root_prim() {
    let source = decode_two_meshes();
    let (text, _) = encode(source.ir());
    assert!(text.contains("defaultPrim = \"A\""), "{text}");
    assert!(text.contains("\ndef Mesh \"A\"\n"), "{text}");
    assert!(text.contains("\ndef Mesh \"B\"\n"), "{text}");
    let round = decode(&text);
    assert_eq!(round.ir().model.tessellations.len(), 2);
    assert_eq!(round.ir().model.occurrences.len(), 2);
}

#[test]
fn suppressed_occurrence_is_an_inactive_prim() {
    let source = decode_two_meshes();
    let mut ir = source.ir().clone();
    ir.model.occurrences[0].suppressed = Some(true);
    ir.model.occurrences[1].suppressed = Some(false);
    let (text, report) = encode(&ir);
    assert!(
        text.contains("def Mesh \"A\" (\n    active = false\n)"),
        "{text}"
    );
    assert_eq!(text.matches("active = false").count(), 1, "{text}");
    assert!(text.contains("def Mesh \"B\""), "{text}");
    assert!(
        report
            .losses
            .iter()
            .all(|loss| !loss.message.contains("suppressed")),
        "{:?}",
        report.losses
    );
}

#[test]
fn an_occurrence_placed_after_the_rollback_is_an_inactive_prim() {
    for built in [false, true] {
        let mut ir = decode_two_meshes().ir().clone();
        let first = ir.model.occurrences[0].id.clone();
        cadmpeg_test_support::assembly::push_placing_timeline(&mut ir, &first, built);
        let (text, _) = encode(&ir);
        let inactive = text.contains("def Mesh \"A\" (\n    active = false\n)");
        assert_eq!(inactive, !built, "{text}");
        let count = text.matches("active = false").count();
        assert_eq!(count, usize::from(!built), "{text}");
    }
}

#[test]
fn an_instance_of_an_inactive_definition_is_an_inactive_prim() {
    let source = decode_two_meshes();
    let mut ir = source.ir().clone();
    let prototype = ir.model.occurrences[0].prototype.clone();
    ir.model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == prototype)
        .unwrap()
        .active = Some(false);
    let (text, report) = encode(&ir);
    assert!(
        text.contains("def Mesh \"A\" (\n    active = false\n)"),
        "{text}"
    );
    assert_eq!(text.matches("active = false").count(), 1, "{text}");
    assert!(
        report
            .losses
            .iter()
            .all(|loss| !loss.message.contains("deactivation")),
        "{:?}",
        report.losses
    );
}

#[test]
fn a_joint_does_not_target_a_suppressed_occurrence() {
    let source = decode("#usda 1.0\ndef Xform \"A\"\n{\n}\ndef Xform \"B\"\n{\n}\ndef PhysicsFixedJoint \"J\"\n{\n    rel physics:body0 = </A>\n    rel physics:body1 = </B>\n}\n");
    let mut ir = source.ir().clone();
    ir.model
        .occurrences
        .iter_mut()
        .find(|item| item.name.as_deref() == Some("A"))
        .unwrap()
        .suppressed = Some(true);
    let (text, report) = encode(&ir);
    assert!(text.contains("active = false"), "{text}");
    assert!(!text.contains("PhysicsFixedJoint"), "{text}");
    assert!(has_loss(&report, UsdLossCode::ExportJointNotWritten));
}

#[test]
fn nested_override_changes_only_one_use_of_a_shared_definition() {
    let source = decode(&format!(
        "#usda 1.0\nclass \"Proto\"\n{{\n    def Mesh \"Part\"\n    {{\n        {MESH}\n    }}\n}}\ndef Xform \"Asm\"\n{{\n    def \"I1\" (\n        instanceable = true\n        references = </Proto>\n    )\n    {{\n    }}\n    def \"I2\" (\n        instanceable = true\n        references = </Proto>\n    )\n    {{\n    }}\n}}\n"
    ));
    let mut ir = source.ir().clone();
    let child = ir
        .model
        .occurrences
        .iter()
        .find(|item| item.name.as_deref() == Some("Part"))
        .unwrap()
        .id
        .clone();
    let first = ir
        .model
        .occurrences
        .iter_mut()
        .find(|item| item.name.as_deref() == Some("I1"))
        .unwrap();
    let mut nested = nested_override(child);
    nested.suppressed = Some(true);
    nested.visible = Some(false);
    first.overrides.push(nested);
    let (text, report) = encode(&ir);
    let first = text
        .split("\"I1\"")
        .nth(1)
        .unwrap()
        .split("\"I2\"")
        .next()
        .unwrap();
    assert!(first.contains("active = false"), "{text}");
    assert!(first.contains("visibility = \"invisible\""), "{text}");
    assert_eq!(text.matches("active = false").count(), 1, "{text}");
    assert!(!has_loss(
        &report,
        UsdLossCode::ExportOccurrenceStateNotWritten
    ));

    ir.model
        .occurrences
        .iter_mut()
        .find(|item| item.name.as_deref() == Some("Part"))
        .unwrap()
        .suppressed = Some(true);
    let first = ir
        .model
        .occurrences
        .iter_mut()
        .find(|item| item.name.as_deref() == Some("I1"))
        .unwrap();
    first.overrides[0].suppressed = Some(false);
    first.overrides[0].visible = Some(true);
    let (text, report) = encode(&ir);
    let first = text
        .split("\"I1\"")
        .nth(1)
        .unwrap()
        .split("\"I2\"")
        .next()
        .unwrap();
    assert!(!first.contains("active = false"), "{text}");
    assert!(!first.contains("visibility = \"invisible\""), "{text}");
    assert!(text.contains("active = false"), "{text}");
    assert!(!has_loss(
        &report,
        UsdLossCode::ExportOccurrenceStateNotWritten
    ));

    let child = ir
        .model
        .occurrences
        .iter()
        .find(|item| item.name.as_deref() == Some("Part"))
        .unwrap()
        .id
        .clone();
    ir.design.features.push(grounded_joint(child));
    let (text, report) = encode(&ir);
    assert!(!text.contains("PhysicsFixedJoint"), "{text}");
    assert!(has_loss(&report, UsdLossCode::ExportJointNotWritten));
}

fn grounded_joint(id: cadmpeg_ir::ids::OccurrenceId) -> cadmpeg_ir::design::feature::Feature {
    use cadmpeg_ir::design::construction::InputReference;
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::shared::JointConnector;
    use cadmpeg_ir::design::selection::{PickContext, Picks, StepRef};
    let source = decode("#usda 1.0\ndef Xform \"Body\" {}\ndef PhysicsFixedJoint \"Ground\" {\n    rel physics:body1 = </Body>\n}\n");
    let mut feature = source
        .ir()
        .design
        .features
        .iter()
        .find(|feature| matches!(feature.definition.operation, FeatureOperation::Joint(_)))
        .unwrap()
        .clone();
    let FeatureOperation::Joint(joint) = &mut feature.definition.operation else {
        panic!("unexpected branch")
    };
    let JointConnector::Frame(frame) = &mut joint.connectors[1] else {
        panic!("unexpected branch")
    };
    let Some(InputReference::Picks(selection)) = &mut frame.inputs[0].reference else {
        panic!("unexpected branch")
    };
    let Picks::Named(members) = &mut selection.picks else {
        panic!("unexpected branch")
    };
    let mut picks = members.as_slice().to_vec();
    let Some(PickContext::Occurrence(path)) = &mut picks[0].context else {
        panic!("unexpected branch")
    };
    path.0.last_mut().unwrap().occurrence = StepRef::Occurrence(id);
    *members = cadmpeg_ir::design::selection::Members::new(picks).unwrap();
    feature
}

#[test]
fn the_usd_demand_keeps_joint_output_without_history_or_native_records() {
    use cadmpeg_core::decode::{DecodeDepth, NativeDemand, Product};
    use cadmpeg_ir::codec::write::EncoderBackend;

    let demand = crate::UsdCodec::DEMAND;
    assert_eq!(demand.depth(), DecodeDepth::Design);
    assert_eq!(demand.native(), NativeDemand::None);
    assert!(!demand.wants(Product::ModelingHistory));
    assert!(!demand.wants(Product::StoredStates));

    let source = decode(include_str!("../../tests/golden/fixtures/physics_arm.usda"));
    let (full, _) = encode(source.ir());
    assert!(full.contains("PhysicsRevoluteJoint"));
    let mut partial = source.ir().clone();
    partial.native = cadmpeg_ir::native::Native::default();
    partial.omitted_mut().insert(Product::ModelingHistory);
    partial.omitted_mut().insert(Product::StoredStates);
    let (written, report) = encode(&partial);
    assert_eq!(written, full);
    assert_eq!(
        report
            .losses
            .iter()
            .filter(|loss| loss.code.local_code() == "product.omitted"
                && loss.severity == cadmpeg_ir::report::Severity::Warning)
            .count(),
        2
    );
}

#[test]
fn an_unnamed_joint_takes_no_name_from_its_native_record() {
    let source = decode("#usda 1.0\ndef Xform \"Body\" {}\ndef PhysicsFixedJoint \"Ground\" {\n    rel physics:body1 = </Body>\n}\n");
    let mut ir = source.ir().clone();
    let [feature] = ir.design.features.as_mut_slice() else {
        panic!("one joint feature");
    };
    feature.name = None;
    feature.native_ref = cadmpeg_ir::native::native_record_id("other:stream/part.dat:scope#12");
    let (text, _) = encode(&ir);
    assert!(text.contains("def PhysicsFixedJoint \"Joint\""), "{text}");
}

#[test]
fn authored_world_frame_survives_a_nested_transform_override() {
    let source = decode(&format!("#usda 1.0\ndef Xform \"Parent\"\n{{\n    def Mesh \"Part\"\n    {{\n        {MESH}\n    }}\n}}\n"));
    let mut ir = source.ir().clone();
    let child = ir
        .model
        .occurrences
        .iter()
        .find(|item| item.name.as_deref() == Some("Part"))
        .unwrap()
        .id
        .clone();
    for occurrence in &mut ir.model.occurrences {
        occurrence.transform = Some(cadmpeg_ir::transform::Transform::identity());
    }
    ir.design.features.push(grounded_joint(child.clone()));
    let (before, report) = encode(&ir);
    assert!(before.contains("PhysicsFixedJoint"), "{before}");
    assert!(!has_loss(&report, UsdLossCode::ExportJointNotWritten));
    let mut nested = nested_override(child.clone());
    nested.transform = cadmpeg_ir::transform::Transform::affine([
        [1.0, 0.0, 0.0, 5.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
    ]);
    ir.model
        .occurrences
        .iter_mut()
        .find(|item| item.name.as_deref() == Some("Parent"))
        .unwrap()
        .overrides
        .push(nested);
    let (text, report) = encode(&ir);
    assert!(text.contains("PhysicsFixedJoint"), "{text}");
    assert!(!has_loss(&report, UsdLossCode::ExportJointNotWritten));
    assert!(text.contains("physics:localPos0 = (0, 0, 0)"), "{text}");
}

#[test]
fn every_arc_of_a_prim_is_one_reference_list() {
    let source = decode("#usda 1.0\ndef Xform \"A\" (\n    references = @a.usd@\n    payload = @b.usd@</B>\n)\n{\n}\n");
    let (text, _) = encode(source.ir());
    assert!(
        text.contains("prepend references = [@a.usd@, @b.usd@</B>]"),
        "{text}"
    );
    let round = decode(&text);
    assert_eq!(
        round.ir().model.occurrences.len(),
        source.ir().model.occurrences.len()
    );
}

#[test]
fn a_definition_no_occurrence_places_is_a_prototype_with_no_reference() {
    let source = decode(&format!(
        "#usda 1.0\ndef Mesh \"A\"\n{{\n        {MESH}\n}}\n"
    ));
    let mut ir = source.ir().clone();
    let mut spare = cadmpeg_ir::products::ProductDefinition::new(
        cadmpeg_ir::ids::ProductDefinitionId::try_from("test:model:definition#spare".to_owned())
            .unwrap(),
        cadmpeg_ir::products::Storage::Embedded,
    );
    spare.source_name = Some("Spare".into());
    let mut mesh = ir.model.tessellations[0].clone();
    mesh.id = cadmpeg_ir::tessellation::TessellationId::try_from(
        "test:model:tessellation#spare".to_owned(),
    )
    .unwrap();
    mesh.of = cadmpeg_ir::tessellation::Meshed::definition(spare.id.clone());
    ir.model.tessellations.push(mesh);
    ir.model.product_definitions.push(spare);
    let (text, report) = encode(&ir);
    let prototypes = text
        .split("class \"Prototypes\"")
        .nth(1)
        .unwrap_or_else(|| panic!("a Prototypes prim: {text}"));
    assert!(prototypes.contains("\"Spare\""), "{text}");
    assert!(!text.contains("references = </Prototypes/"), "{text}");
    // The layer holds the definition, so nothing is placed for it.
    assert!(
        report
            .losses
            .iter()
            .all(|loss| loss.code.local_code() != "definition.placed"),
        "{:?}",
        report.losses
    );
}

#[test]
fn a_shared_definition_is_one_prototype_with_references() {
    let source = decode(&format!(
        "#usda 1.0\nclass \"Proto\"\n{{\n    def Mesh \"Part\"\n    {{\n        {MESH}\n    }}\n}}\ndef Xform \"Asm\"\n{{\n    def \"I1\" (\n        instanceable = true\n        references = </Proto>\n    )\n    {{\n    }}\n    def \"I2\" (\n        instanceable = true\n        references = </Proto>\n    )\n    {{\n    }}\n}}\n"
    ));
    let (text, _) = encode(source.ir());
    assert_eq!(text.matches("def Mesh").count(), 1, "{text}");
    assert_eq!(
        text.matches("prepend references = </Prototypes/").count(),
        2,
        "{text}"
    );
    assert!(text.contains("class \"Prototypes\""));
    let round = decode(&text);
    assert_eq!(
        round.ir().model.occurrences.len(),
        source.ir().model.occurrences.len()
    );
    let vertices = |result: &cadmpeg_ir::codec::DecodeResult| -> usize {
        result
            .ir()
            .model
            .tessellations
            .iter()
            .map(cadmpeg_ir::tessellation::Tessellation::vertex_count)
            .sum()
    };
    assert_eq!(vertices(&round), vertices(&source));
}

#[test]
fn transforms_are_written_as_row_vector_matrices() {
    let source = decode(&format!(
        "#usda 1.0\n(\n    metersPerUnit = 0.001\n)\ndef Xform \"A\"\n{{\n    double3 xformOp:translate = (1, 2, 3)\n    float xformOp:rotateZ = 90\n    uniform token[] xformOpOrder = [\"xformOp:translate\", \"xformOp:rotateZ\"]\n    def Mesh \"M\"\n    {{\n        {MESH}\n    }}\n}}\n"
    ));
    let (text, _) = encode(source.ir());
    let round = decode(&text);
    let original = &source.ir().model.occurrences[0]
        .transform
        .unwrap()
        .affine_rows();
    let written = &round.ir().model.occurrences[0]
        .transform
        .unwrap()
        .affine_rows();
    assert_eq!(original, written);
    assert!(text.contains("(0.001, 0.002, 0.003, 1))"), "{text}");
}

#[test]
fn constant_display_color_round_trips_as_linear_rgb() {
    let source = decode(&format!("#usda 1.0\ndef Mesh \"Part\"\n{{\n{MESH}\ncolor3f[] primvars:displayColor = [(0.5, 0.25, 1)]\nfloat[] primvars:displayOpacity = [0.5]\n}}\n"));
    let cadmpeg_ir::tessellation::Meshed::Definition {
        color: Some(color), ..
    } = &source.ir().model.tessellations[0].of
    else {
        panic!("mesh color")
    };
    assert!((color.r() - 0.735_356_983_052_449_5).abs() < 1e-14);
    assert_eq!(color.a(), 0.5);
    let (text, _) = encode(source.ir());
    assert!(
        text.contains("primvars:displayColor = [(0.5, 0.25, 1)]"),
        "{text}"
    );
    assert!(text.contains("primvars:displayOpacity = [0.5]"), "{text}");
}

#[test]
fn materials_bind_with_the_binding_schema() {
    let source = decode(&format!(
        "#usda 1.0\ndef Material \"M\"\n{{\n    token outputs:surface.connect = </M/S.outputs:surface>\n    def Shader \"S\"\n    {{\n        uniform token info:id = \"UsdPreviewSurface\"\n        color3f inputs:diffuseColor = (0.5, 0.25, 1)\n        float inputs:roughness = 0.5\n        token outputs:surface\n    }}\n}}\ndef Mesh \"Part\"\n{{\n        {MESH}\n    rel material:binding = </M>\n}}\n"
    ));
    let (text, report) = encode(source.ir());
    assert!(text.contains("prepend apiSchemas = [\"MaterialBindingAPI\"]"));
    assert!(text.contains("rel material:binding = </Looks/M>"), "{text}");
    assert!(text.contains("float inputs:roughness = 0.5"));
    assert!(!has_loss(&report, UsdLossCode::ExportAppearanceReduced));
    let round = decode(&text);
    assert_eq!(round.ir().model.appearances.len(), 1);
    assert_eq!(round.ir().model.appearance_bindings.len(), 1);
}

#[test]
fn patch_points_are_written_with_the_u_index_fastest() {
    let source = decode(
        "#usda 1.0\ndef NurbsPatch \"P\"\n{\n    int uVertexCount = 2\n    int vVertexCount = 3\n    int uOrder = 2\n    int vOrder = 2\n    double[] uKnots = [0, 0, 1, 1]\n    double[] vKnots = [0, 0, 1, 2, 2]\n    uniform token orientation = \"leftHanded\"\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0), (1, 1, 0), (0, 2, 0), (1, 2, 0)]\n}\n",
    );
    let (text, _) = encode(source.ir());
    assert!(text.contains("point3f[] points = [(0, 0, 0), (0.01, 0, 0), (0, 0.01, 0), (0.01, 0.01, 0), (0, 0.02, 0), (0.01, 0.02, 0)]"), "{text}");
    assert!(
        text.contains("uniform token orientation = \"leftHanded\""),
        "{text}"
    );
    let round = decode(&text);
    let poles = |result: &cadmpeg_ir::codec::DecodeResult| -> Vec<f64> {
        let Some(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Nurbs(nurbs)) =
            result.ir().geometry.surfaces[0].geometry.solved()
        else {
            panic!("a NURBS surface");
        };
        nurbs
            .control_grid()
            .iter()
            .flatten()
            .flat_map(|pole| {
                let point = pole.get();
                [point.x, point.y, point.z]
            })
            .collect()
    };
    for (left, right) in poles(&round).iter().zip(poles(&source)) {
        assert!(
            (left - right).abs() <= EPS_BINARY32 * right.abs().max(1.0),
            "{left} != {right}"
        );
    }
    let senses = |result: &cadmpeg_ir::codec::DecodeResult| -> Vec<_> {
        result
            .ir()
            .geometry
            .faces
            .iter()
            .map(|face| face.sense)
            .collect()
    };
    assert_eq!(senses(&round), senses(&source));
}

#[test]
fn rounded_coordinates_are_reported() {
    let source = decode(&format!(
        "#usda 1.0\n(\n    metersPerUnit = 0.0001\n)\ndef Mesh \"M\"\n{{\n        {MESH}\n}}\n"
    ));
    let (_, report) = encode(source.ir());
    assert!(has_loss(&report, UsdLossCode::ExportVertexPrecision));
}

#[test]
fn a_solid_with_no_tessellation_is_written_as_a_brep_array_and_a_mesh() {
    let ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let (text, report) = encode(&ir);
    assert!(text.contains("def BrepArray \"Brep\""), "{text}");
    assert!(text.contains("def Mesh"), "{text}");
    assert!(
        text.contains("customData = { string brepArray = \"Brep\" }"),
        "{text}"
    );
    assert!(!has_loss(&report, UsdLossCode::ExportTopologyTessellated));
    assert!(!has_loss(&report, UsdLossCode::ExportBrepNotWritten));
    let round = decode(&text);
    let model = &round.ir().model;
    let geometry = &round.ir().geometry;
    assert_eq!(geometry.faces.len(), 6);
    assert_eq!(geometry.bodies.len(), 1);
    let [mesh] = model.tessellations.as_slice() else {
        panic!("one mesh\n{text}");
    };
    assert_eq!(mesh.triangles().len(), 12);
    assert_eq!(mesh.of.body(), Some(&geometry.bodies[0].id));
}

/// Appends the free curve `key` of `shape` over the unit interval.
fn push_curve(
    ir: &mut cadmpeg_ir::CadIr,
    key: &str,
    shape: cadmpeg_ir::geometry::SolvedCurveGeometry,
) -> cadmpeg_ir::ids::CurveId {
    let id: cadmpeg_ir::ids::CurveId = format!("test:model:curve#{key}").try_into().unwrap();
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve {
        id: id.clone(),
        geometry: cadmpeg_ir::geometry::CurveGeometry::Solved(shape),
        parameter_range: cadmpeg_ir::topology::IncreasingParameterInterval::new([0.0, 1.0]),
        source_object: None,
    });
    id
}

fn unit_line(start: f64) -> cadmpeg_ir::geometry::SolvedCurveGeometry {
    use cadmpeg_ir::math::{Point3, Vector3};
    cadmpeg_ir::geometry::SolvedCurveGeometry::Line(
        cadmpeg_ir::geometry::analytic::LineCurve::try_new(
            Point3::new(start, 0.0, 0.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
    )
}

#[test]
fn the_curve_of_a_coedge_is_a_loss_and_no_free_curve() {
    let cube = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut ir = cube.clone();
    let curve = push_curve(&mut ir, "beside", unit_line(0.0));
    ir.geometry.coedges[0].use_curve = Some(cadmpeg_ir::topology::CoedgeUseCurve {
        curve,
        parameter_range: cadmpeg_ir::topology::ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    let (plain, _) = encode(&cube);
    let (text, report) = encode(&ir);
    assert_eq!(text, plain);
    assert!(has_loss(&report, UsdLossCode::ExportCarrierNotWritten));
}

#[test]
fn a_free_composite_curve_is_written_as_its_pieces() {
    use cadmpeg_ir::geometry::{CompositeCurveSegment, CompositeCurveTransition};
    let mut ir = cadmpeg_ir::CadIr::empty();
    let pieces = [0.0, 1.0].map(|start| CompositeCurveSegment {
        curve: push_curve(&mut ir, &format!("piece-{start}"), unit_line(start)),
        same_sense: true,
        transition: CompositeCurveTransition::Continuous,
    });
    push_curve(
        &mut ir,
        "whole",
        cadmpeg_ir::geometry::SolvedCurveGeometry::Composite {
            segments: Vec::from(pieces).try_into().unwrap(),
            self_intersect: None,
        },
    );
    let mut over = |end: f64| {
        let whole = ir.geometry.curves.last_mut().unwrap();
        whole.parameter_range = cadmpeg_ir::topology::IncreasingParameterInterval::new([0.0, end]);
        encode(&ir)
    };
    let (text, report) = over(2.0);
    assert!(text.contains("int[] curveVertexCounts = [2, 2]"), "{text}");
    assert!(!has_loss(&report, UsdLossCode::ExportCarrierNotWritten));

    // A range that ends within a piece cuts it.
    let (text, report) = over(1.5);
    assert!(!text.contains("curveVertexCounts"), "{text}");
    assert!(has_loss(&report, UsdLossCode::ExportCarrierNotWritten));
}

/// The two curves of the sum surface have no use of their own.
#[test]
fn a_curve_that_only_supports_another_carrier_is_a_loss_and_no_free_curve() {
    let mut ir = cadmpeg_ir::examples::directed_subd_sum().unwrap();
    let count = |ir: &cadmpeg_ir::CadIr| {
        let (text, report) = encode(ir);
        assert!(!text.contains("curveVertexCounts"), "{text}");
        (report.losses.iter())
            .find_map(|loss| {
                loss.message
                    .split_once(" curves, surfaces and points only support")
            })
            .map(|(count, _)| count.to_owned())
    };
    assert_eq!(count(&ir).as_deref(), Some("2"));

    push_curve(&mut ir, "support", unit_line(0.0));
    ir.geometry.curves.last_mut().unwrap().source_object =
        Some(cadmpeg_ir::SourceObjectAssociation {
            geometry_role: Some(cadmpeg_ir::SourceGeometryRole::Support),
            format: cadmpeg_ir::codec_id!("step"),
            object_id: cadmpeg_core::text::NonBlankString::new("#1").unwrap(),
            instance_path: Vec::new(),
        });
    assert_eq!(count(&ir).as_deref(), Some("3"));
}

/// A cube whose body a red appearance is bound to, by a binding that `state`
/// changes.
fn bound_cube(
    state: impl FnOnce(&mut cadmpeg_ir::appearance::AppearanceBinding),
) -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let body = AppearanceTarget::Body(ir.geometry.bodies[0].id.clone());
    let red = cadmpeg_ir::topology::Color::new(1.0, 0.0, 0.0, 1.0);
    state(bind_color(&mut ir, body, "red", red));
    ir
}

/// The faces that show another colour than their body colour their triangles.
#[test]
fn a_face_colour_colours_the_triangles_of_the_face() {
    use cadmpeg_ir::topology::Color;
    let mut ir = bound_cube(|_| {});
    ir.geometry.faces[0].color = Color::new(0.0, 1.0, 0.0, 0.5);
    let (text, report) = encode(&ir);
    assert!(
        text.contains("color3f[] primvars:displayColor = [(1, 0, 0), (0, 1, 0)] ("),
        "{text}"
    );
    assert!(
        text.contains("float[] primvars:displayOpacity = [1, 0.5] ("),
        "{text}"
    );
    assert!(!has_loss(&report, UsdLossCode::ExportAppearanceReduced));
    let round = decode(&text);
    let [mesh] = round.ir().model.tessellations.as_slice() else {
        panic!("one mesh\n{text}");
    };
    let colors = mesh.colors().expect("one colour per triangle");
    let of = |shown: Option<Color>| {
        colors
            .values
            .iter()
            .filter(|color| Some(**color) == shown)
            .count()
    };
    assert_eq!(colors.values.len(), 12);
    assert_eq!(of(Color::new(0.0, 1.0, 0.0, 0.5)), 2);
    assert_eq!(of(Color::new(1.0, 0.0, 0.0, 1.0)), 10);
}

#[test]
fn a_binding_that_hides_its_body_hides_the_prim() {
    let shown = encode(&bound_cube(|_| {})).0;
    assert!(
        !shown.contains("token visibility = \"invisible\""),
        "{shown}"
    );
    let hidden = encode(&bound_cube(|binding| binding.visible = Some(false))).0;
    assert!(
        hidden.contains("token visibility = \"invisible\""),
        "{hidden}"
    );
}

/// A mesh that the layer itself holds, of the root definition or of none, is
/// hidden by its layer as a mesh in the prim of a definition is.
#[test]
fn a_hidden_layer_hides_the_meshes_at_the_top_of_the_file() {
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
    use cadmpeg_ir::tessellation::Meshed;
    let root: ProductDefinitionId = "test:model:product-definition#root".try_into().unwrap();
    let read = decode_two_meshes();
    let [first, second] = read.ir().model.tessellations.as_slice() else {
        panic!("two meshes");
    };
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.state_root_definition(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        root.clone(),
        cadmpeg_ir::products::ExternalDocument::default(),
    )
    .unwrap();
    ir.model.tessellations = vec![
        first.clone().with_of(Meshed::Definition {
            definition: root,
            name: None,
            color: None,
            visible: None,
        }),
        second.clone().with_of(Meshed::Unresolved),
    ];
    let hidden_prims = |ir: &cadmpeg_ir::CadIr| {
        encode(ir)
            .0
            .matches("token visibility = \"invisible\"")
            .count()
    };
    assert_eq!(hidden_prims(&ir), 0);
    ir.model.presentation_layers = vec![PresentationLayer {
        id: "test:model:layer#off".try_into().unwrap(),
        name: "off".to_owned(),
        parent: None,
        description: None,
        visible: Some(false),
        items: ir
            .model
            .tessellations
            .iter()
            .map(|mesh| {
                PresentationItem::Tessellation {
                    tessellation: mesh.id.clone(),
                }
                .into()
            })
            .collect(),
        native_ref: None,
    }];
    assert_eq!(hidden_prims(&ir), 2);
}

/// An appearance of one placed instance is no appearance of the body.
#[test]
fn a_binding_on_one_instance_is_a_loss_and_not_the_material_of_the_body() {
    let (text, report) = encode(&bound_cube(|binding| {
        binding.target = in_one_instance(binding.target.entity.clone());
    }));
    assert!(!text.contains("rel material:binding"), "{text}");
    assert!(!text.contains("primvars:displayColor"), "{text}");
    assert!(has_loss(&report, UsdLossCode::ExportAppearanceReduced));
}

#[test]
fn a_document_root_is_the_layer_and_no_prim() {
    let bare = cadmpeg_ir::examples::unit_cube().unwrap();
    let mut rooted = bare.clone();
    rooted
        .state_root_definition(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "test:model:product-definition#root".try_into().unwrap(),
            cadmpeg_ir::products::ExternalDocument::default(),
        )
        .unwrap();
    assert_eq!(rooted.model.product_definitions[0].bodies.len(), 1);
    let (text, report) = encode(&rooted);
    let (bare_text, bare_report) = encode(&bare);
    assert_eq!(text, bare_text);
    assert_eq!(report.losses, bare_report.losses);
    let round = decode(&text);
    let roots = round
        .ir()
        .model
        .product_definitions
        .iter()
        .filter(|definition| definition.is_root())
        .count();
    assert_eq!((roots, round.ir().geometry.bodies.len()), (1, 1));
}

#[test]
fn an_external_prototype_is_a_reference() {
    let source =
        decode("#usda 1.0\ndef Xform \"A\" (\n    references = @parts/bolt.usd@</Bolt>\n)\n{\n}\n");
    let (text, _) = encode(source.ir());
    assert!(
        text.contains("prepend references = @parts/bolt.usd@</Bolt>"),
        "{text}"
    );
}

#[test]
fn a_bill_of_materials_exclusion_is_reported_as_not_written() {
    let source =
        decode("#usda 1.0\ndef Xform \"A\" (\n    references = @parts/bolt.usd@</Bolt>\n)\n{\n}\n");
    let mut ir = source.ir().clone();
    for (state, reported) in [(Some(true), true), (Some(false), false), (None, false)] {
        ir.model.occurrences[0].excluded_from_bom = state;
        let (_, report) = encode(&ir);
        assert_eq!(
            has_loss(&report, UsdLossCode::ExportBomExclusionNotWritten),
            reported,
            "{state:?}"
        );
    }
}

#[test]
fn applied_schemas_are_one_list_in_first_mention_order() {
    let merged = merged_api_schemas(&[
        "prepend apiSchemas = [\"PhysicsRigidBodyAPI\"]".to_owned(),
        "displayName = \"A\"".to_owned(),
        "prepend apiSchemas = [\"MaterialBindingAPI\", \"PhysicsRigidBodyAPI\"]".to_owned(),
    ]);
    assert_eq!(
        merged,
        [
            "prepend apiSchemas = [\"PhysicsRigidBodyAPI\", \"MaterialBindingAPI\"]",
            "displayName = \"A\""
        ]
    );
}

#[test]
fn parts_and_their_ancestors_carry_model_kinds() {
    let source = decode(&format!(
        "#usda 1.0\ndef Xform \"A\" (\n    kind = \"assembly\"\n)\n{{\n    def Xform \"G\"\n    {{\n        def Xform \"C\" (\n            kind = \"component\"\n        )\n        {{\n            def Mesh \"M\"\n            {{\n        {MESH}\n            }}\n        }}\n    }}\n}}\n"
    ));
    let (text, _) = encode(source.ir());
    let kind_of = |name: &str| -> Option<String> {
        let head = text
            .split(&format!("def Xform \"{name}\""))
            .nth(1)?
            .split('{')
            .next()?;
        head.split("kind = \"")
            .nth(1)?
            .split('"')
            .next()
            .map(str::to_owned)
    };
    assert_eq!(kind_of("A").as_deref(), Some("assembly"), "{text}");
    assert_eq!(kind_of("G").as_deref(), Some("group"), "{text}");
    assert_eq!(kind_of("C").as_deref(), Some("component"), "{text}");
}

#[test]
fn an_extent_keeps_the_zero_bound_it_holds() {
    let first = super::grow(None, [0.0, -0.0, 1.0]);
    let (low, high) = super::grow(Some(first), [-0.0, 0.0, 1.0]);
    assert_eq!(
        low.map(f32::to_bits),
        [0.0_f32, -0.0, 1.0].map(f32::to_bits)
    );
    assert_eq!(
        high.map(f32::to_bits),
        [0.0_f32, -0.0, 1.0].map(f32::to_bits)
    );
}

#[test]
fn a_cage_body_is_left_out_with_its_cage() {
    let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
    let cage = cadmpeg_test_support::cages::push_cage_body(&mut ir, "usd");
    let (text, report) = encode(&ir);
    cadmpeg_test_support::cages::assert_cage_body_dropped(&report, &cage, "bodies", 1);
    assert_eq!(decode(&text).ir().geometry.bodies.len(), 1, "{text}");
}

fn written_empty(report: &cadmpeg_ir::report::export::ExportReport) -> bool {
    report
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "export/output.empty")
}

/// A document that states nothing USD holds is written as the layer metadata
/// alone, with `export:output.empty`.
#[test]
fn a_document_that_states_nothing_is_written_empty() {
    let (text, report) = encode(&cadmpeg_ir::CadIr::empty());
    assert!(text.starts_with("#usda 1.0\n("), "{text}");
    assert!(!text.contains("def "), "{text}");
    assert!(written_empty(&report), "{:#?}", report.losses);
}

#[test]
fn a_document_with_a_body_is_not_empty() {
    let (text, report) = encode(&cadmpeg_ir::examples::unit_cube().unwrap());
    assert!(text.contains("def "), "{text}");
    assert!(!written_empty(&report), "{:#?}", report.losses);
}

#[test]
fn native_records_are_charged_by_id_and_given_up_stubs_are_not() {
    let mut ir = decode(&format!(
        "#usda 1.0\ndef Mesh \"Arm\"\n{{\n    {MESH}\n}}\n"
    ))
    .into_parts()
    .0;
    let record = |id: &str| {
        cadmpeg_ir::NativeRecord::new(
            cadmpeg_ir::ids::Identity::new(id).expect("valid identity"),
            serde_json::Map::default(),
        )
        .expect("valid native identity")
    };
    let arenas = ir
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("sat"))
        .arenas_mut();
    arenas.insert(
        cadmpeg_core::nonblank_literal!("entities"),
        vec![record("sat:test:entity#1"), record("sat:test:entity#0")],
    );
    arenas.insert(
        cadmpeg_core::nonblank_literal!("unknowns"),
        vec![record("sat:test:unknown#0")],
    );
    ir.finalize();

    let (_, report) = encode(&ir);
    let omitted: Vec<&str> = report
        .losses
        .iter()
        .filter(|loss| loss.code.to_string() == "export/native.records-omitted")
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(
        omitted,
        [
            "the USD write omits 2 native record(s) of `sat` arena `entities` which the USD \
             writer does not write"
        ],
        "{:?}",
        report.losses
    );
}

#[test]
fn occurrence_material_and_strength_round_trip() {
    use cadmpeg_ir::appearance::AppearancePrecedence;
    let source = decode(&format!(
        r#"#usda 1.0
def Mesh "Part" {{
    {MESH}
    rel material:binding = </Red> (bindMaterialAs = "strongerThanDescendants")
}}
def Material "Red" {{
    token outputs:surface.connect = </Red/S.outputs:surface>
    def Shader "S" {{
        uniform token info:id = "UsdPreviewSurface"
    }}
}}
"#
    ));
    let (text, report) = encode(source.ir());
    assert!(
        text.contains("bindMaterialAs = \"strongerThanDescendants\""),
        "{text}"
    );
    assert!(!has_loss(&report, UsdLossCode::ExportAppearanceReduced));
    let round = decode(&text);
    let binding = round
        .ir()
        .model
        .appearance_bindings
        .iter()
        .find(|binding| matches!(binding.target.entity, AppearanceTarget::Occurrence(_)))
        .unwrap();
    assert_eq!(binding.precedence, Some(AppearancePrecedence::Outer));
    assert_eq!(
        round
            .ir()
            .model
            .appearances
            .iter()
            .find(|appearance| appearance.id == binding.appearance)
            .unwrap()
            .name
            .as_deref(),
        Some("Red")
    );
}

#[test]
fn a_binding_inside_an_instance_prototype_is_written_and_not_a_loss() {
    let source = decode(&format!(
        r#"#usda 1.0
class "Proto" {{
    def Mesh "Part" {{
        {MESH}
        rel material:binding = </Proto/Blue>
    }}
    def Material "Blue" {{
        token outputs:surface.connect = </Proto/Blue/S.outputs:surface>
        def Shader "S" {{
            uniform token info:id = "UsdPreviewSurface"
        }}
    }}
}}
def "I1" (instanceable = true; references = </Proto>) {{
}}
def "I2" (instanceable = true; references = </Proto>) {{
}}
"#
    ));
    let (text, report) = encode(source.ir());
    assert!(
        !has_loss(&report, UsdLossCode::ExportAppearanceReduced),
        "{text}"
    );
    assert!(
        text.contains("rel material:binding = </Looks/Blue>"),
        "{text}"
    );
}

#[test]
fn authored_srgb_material_writes_linear_values() {
    let source = decode(&format!("#usda 1.0\ndef Material \"M\" {{\n token outputs:surface.connect = </M/S.outputs:surface>\n def Shader \"S\" {{\n uniform token info:id = \"UsdPreviewSurface\"\n color3f inputs:diffuseColor = (0.5, 0.25, 1) ( colorSpace = \"srgb_texture\" )\n token outputs:surface\n }}\n}}\ndef Mesh \"Part\" {{\n {MESH}\n rel material:binding = </M>\n}}\n"));
    let (text, _) = encode(source.ir());
    assert!(!text.contains("colorSpace"), "{text}");
    let round = decode(&text);
    let color = round.ir().model.appearances[0].base_color.unwrap();
    assert!((color.r() - 0.5).abs() < 1e-6);
    assert!((color.g() - 0.25).abs() < 1e-6);
}

#[test]
fn alternate_shader_context_writes_encoded_input_as_linear() {
    let source = decode(&format!("#usda 1.0\ndef Material \"M\" {{\n token outputs:mtlx:surface.connect = </M/A.outputs:surface>\n token outputs:surface.connect = </M/B.outputs:surface>\n def Shader \"A\" {{\n uniform token info:id = \"ND_open_pbr_surface_surfaceshader\"\n color3f inputs:base_color = (0.2, 0.3, 0.4)\n token outputs:surface\n }}\n def Shader \"B\" {{\n uniform token info:id = \"UsdPreviewSurface\"\n color3f inputs:diffuseColor = (0.5, 0.25, 1) ( colorSpace = \"srgb_texture\" )\n token outputs:surface\n }}\n}}\ndef Mesh \"Part\" {{\n {MESH}\n rel material:binding = </M>\n}}\n"));
    let (text, _) = encode(source.ir());
    assert!(!text.contains("colorSpace"), "{text}");
    assert!(text.contains("inputs:diffuseColor = (0.214"), "{text}");
}

#[test]
fn an_external_definition_with_no_path_charges_its_unwritten_reference() {
    use cadmpeg_ir::products::{ExternalDocument, ProductDefinition, Storage};
    let source = decode(&format!(
        "#usda 1.0\ndef Mesh \"A\"\n{{\n        {MESH}\n}}\ndef Xform \"B\"\n{{\n}}\n"
    ));
    let mut ir = source.ir().clone();
    let id = cadmpeg_ir::ids::ProductDefinitionId::mint("usd:test:product#external").unwrap();
    for (document, charged) in [
        (
            ExternalDocument::document_id("document").with_object("BRACKET"),
            true,
        ),
        (ExternalDocument::path("bracket.usda"), false),
    ] {
        ir.model
            .product_definitions
            .retain(|definition| definition.id != id);
        ir.model.product_definitions.push(ProductDefinition::new(
            id.clone(),
            Storage::External(document),
        ));
        let occurrence = ir
            .model
            .occurrences
            .iter_mut()
            .find(|item| item.name.as_deref() == Some("B"))
            .unwrap();
        occurrence.prototype = id.clone();
        let (text, report) = encode(&ir);
        assert_eq!(
            has_loss(&report, UsdLossCode::ExportReferenceNotWritten),
            charged,
            "{text}"
        );
        assert_eq!(text.contains("prepend references = @"), !charged, "{text}");
    }
}

#[derive(Debug, Default)]
struct TestSpool {
    bytes: std::cell::RefCell<Vec<u8>>,
    restarts: std::cell::Cell<usize>,
}

impl cadmpeg_core::decode::Spool for TestSpool {
    fn restart(&self) {
        self.bytes.borrow_mut().clear();
        self.restarts.set(self.restarts.get() + 1);
    }

    fn append(&self, bytes: &[u8]) {
        self.bytes.borrow_mut().extend_from_slice(bytes);
    }
}

#[test]
fn spooled_plan_matches_in_memory_for_normal_past_range_and_physx_layers() {
    use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
    use cadmpeg_ir::hash::digest::Sha256Digest;

    let check = |ir: &cadmpeg_ir::CadIr, expect_restart: bool| {
        let mem_plan = crate::UsdCodec
            .plan(EncodeInput::new(ir, None).with_target(TargetRequest::Explicit("usda-1.0")))
            .expect("memory plan");
        let mut mem_bytes = Vec::new();
        let mem_report = mem_plan.write_to(&mut mem_bytes).expect("memory write");

        let spool = TestSpool::default();
        let spool_plan = crate::UsdCodec
            .plan(
                EncodeInput::new(ir, None)
                    .with_target(TargetRequest::Explicit("usda-1.0"))
                    .with_spool(&spool, None),
            )
            .expect("spool plan");
        let spooled_digest = spool_plan.spooled().expect("spooled digest").clone();
        let got = spool.bytes.borrow().clone();
        assert_eq!(got, mem_bytes);
        assert_eq!(spooled_digest, Sha256Digest::digest(&mem_bytes));
        assert_eq!(spool_plan.report().losses, mem_report.losses);
        if expect_restart {
            assert!(
                spool.restarts.get() >= 2,
                "expected fallback rewrite restart, got {}",
                spool.restarts.get()
            );
        }
    };

    // Normal scene streams in one pass.
    let normal = decode(&format!(
        "#usda 1.0\ndef Xform \"Root\"\n{{\n    def Mesh \"Part\"\n    {{\n        {MESH}\n    }}\n}}\n"
    ));
    check(normal.ir(), false);

    // A prim with a past-range point triggers the buffered rewrite fallback.
    let mut past_range = decode(
        "#usda 1.0\ndef Xform \"Root\"\n{\n    def Mesh \"Good\"\n    {\n        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n        uniform token subdivisionScheme = \"none\"\n    }\n    def Mesh \"Bad\"\n    {\n        int[] faceVertexCounts = [3]\n        int[] faceVertexIndices = [0, 1, 2]\n        point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n        uniform token subdivisionScheme = \"none\"\n    }\n}\n",
    )
    .ir()
    .clone();
    past_range.model.tessellations[1]
        .edit_vertices(|point| {
            point.x = 1e300;
            Ok(())
        })
        .expect("edit vertices");
    check(&past_range, true);

    // A document with a PhysX target placeholder skips live streaming and resolves identically.
    let mut physx_ir = normal.ir().clone();
    let occ = physx_ir.model.occurrences[0].id.clone();
    let settings = cadmpeg_ir::physics::solver::SolverSettings {
        id: cadmpeg_ir::ids::SolverSettingsId::mint("test:model:solver#0").unwrap(),
        solver: "physx".to_owned(),
        schema: "PhysxRigidBodyAPI".to_owned(),
        target: cadmpeg_ir::physics::solver::SolverTarget::Occurrence {
            occurrence: occ.clone(),
        }
        .into(),
        values: std::collections::BTreeMap::from([(
            "physxRigidBody:sleepThreshold".to_owned(),
            cadmpeg_ir::physics::solver::SolverValue::Real {
                value: cadmpeg_ir::scalar::FiniteReal::new(0.01).expect("finite"),
                dimension: cadmpeg_ir::design::units::Quantity::of(2, 0, 0, -2),
            },
        )]),
    };
    physx_ir.model.solver_settings.push(settings);
    check(&physx_ir, false);

    // A document with a relationship target placeholder verifies `has_placeholders()` path.
    let mut rel_ir = normal.ir().clone();
    let rel_occ = rel_ir.model.occurrences[0].id.clone();
    let target_occ = cadmpeg_ir::physics::solver::SolverTarget::Occurrence {
        occurrence: rel_occ.clone(),
    };
    let rel_settings = cadmpeg_ir::physics::solver::SolverSettings {
        id: cadmpeg_ir::ids::SolverSettingsId::mint("test:model:solver#1").unwrap(),
        solver: "newton".to_owned(),
        schema: "NewtonMimicAPI".to_owned(),
        target: target_occ.clone().into(),
        values: std::collections::BTreeMap::from([(
            "newton:mimicJoint".to_owned(),
            cadmpeg_ir::physics::solver::SolverValue::Targets {
                targets: vec![target_occ.into()],
            },
        )]),
    };
    rel_ir.model.solver_settings.push(rel_settings);
    check(&rel_ir, false);
}
